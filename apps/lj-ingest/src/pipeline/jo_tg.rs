//! Togo's Journal officiel from jo.gouv.tg: each issue's file kept in the bucket, its text the
//! site's OCR or, for an issue the site has not read, ours, cut into the acts its index names.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_parse::{JoTgAct, JoTgIssue, JorsNature};
use lj_sources::jo_tg::JoTgClient;
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationRow,
};
use regex::Regex;
use serde_json::{json, Value};

use super::jo_sgg::{articles, day, Base, Cuts, Held, Write};
use super::legal_corpus::{load_doc, CorpusDoc};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const COUNTRY: &str = "TG";
const JOURNAL: &str = "JO-TG";
const SOURCE: &str = "jo-tg";
const API: &str = "https://odoo.jo.gouv.tg/api/journal-officiel";
/// Issues failing in a row, the site's refusals aside, that stop a run: the site is down.
const FAILING: usize = 10;

/// The site still refuses after its pauses: the next issue would be refused too.
fn refused(e: &anyhow::Error) -> bool {
    matches!(
        e.downcast_ref(),
        Some(lj_sources::error::SourceError::Refused { .. })
    )
}

/// Issues read at once: the site's requests go one at a time through its pace, and the OCR shares
/// the pages of the issues the site has not read among the pool's accounts.
const IN_FLIGHT: usize = 8;
const EDITION: Edition = Edition {
    language: "fr",
    status: "authentic",
};

pub struct JoTgArgs {
    pub years: RangeInclusive<i32>,
    /// The site's issue ids to read alone.
    pub only: Vec<u64>,
    /// Cuts again the issues the base holds.
    pub recut: bool,
    /// Pages our OCR reads at most, for the issues the site has not read.
    pub pages: usize,
    pub ocr_tenant: String,
    pub dry_run: bool,
    pub report: Option<PathBuf>,
}

/// What an act writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plan {
    Text,
    Held(Held),
    /// An order a court's president signs: a session's day, a candidate's withdrawal.
    CourtOrder,
    /// Named by the index, its heading not found in the text: its publication alone.
    Unread,
    /// Printed without a number: its publication, keyed by its place in the issue.
    Unnumbered,
}

#[derive(Debug, Clone, Copy)]
enum Read {
    Site,
    Kept,
    Ocr,
}

fn law(n: JorsNature) -> bool {
    matches!(
        n,
        JorsNature::Loi
            | JorsNature::LoiOrganique
            | JorsNature::LoiConstitutionnelle
            | JorsNature::Ordonnance
    )
}

static COURT_ISSUER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:cour|tribunal)\b").expect("regex"));
static COURT_ORDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)session\s+d.assises|\bjur[ée]s\b|d[ée]sistement|cautionnement|date\s+d.audience",
    )
    .expect("regex")
});

fn court_order(a: &JoTgAct) -> bool {
    a.act.nature == JorsNature::Ordonnance
        && (a
            .listed
            .as_ref()
            .is_some_and(|l| COURT_ISSUER.is_match(&l.issuer))
            || COURT_ORDER.is_match(&a.act.title))
}

/// What the act writes, and under which uid; an act without a number or a court's order is
/// keyed by its place, the issue's uid and its rank.
fn plan(
    base: &mut Base,
    cuts: &mut Cuts,
    a: &JoTgAct,
    (issue_year, issue_day): (i32, &str),
    place: &str,
) -> (String, Plan) {
    let act = &a.act;
    let placed = || format!("{COUNTRY}/{}", place.replace('/', "-"));
    if !act.number.chars().any(|c| c.is_ascii_digit()) {
        return (placed(), Plan::Unnumbered);
    }
    if court_order(a) {
        return (placed(), Plan::CourtOrder);
    }
    match base.plan(act, issue_year) {
        (uid, Write::Publication(held)) => (uid, Plan::Held(held)),
        (uid, Write::Text) if !a.cut => (uid, Plan::Unread),
        (uid, Write::Text) => match cuts.write(&uid, articles(act).len(), issue_day) {
            Write::Text => (uid, Plan::Text),
            Write::Publication(held) => (uid, Plan::Held(held)),
        },
    }
}

/// Each issue's uid, `JO-TG/1979-7`, a supplement's `-SUP` after it, and the site's id after a
/// uid two issues share.
fn issue_uids(issues: &[JoTgIssue]) -> HashMap<u64, String> {
    let mut sorted: Vec<&JoTgIssue> = issues.iter().collect();
    sorted.sort_by(|x, y| (&x.day, x.id).cmp(&(&y.day, y.id)));
    let mut taken = HashSet::new();
    let mut out = HashMap::new();
    for issue in sorted {
        let sup = match issue.kind.as_str() {
            "supplement" => "-SUP",
            _ => "",
        };
        let number = match lj_parse::journal_number_key(&issue.number) {
            n if n.is_empty() => issue.id.to_string(),
            n => n,
        };
        let mut k = format!("{JOURNAL}/{}-{number}{sup}", issue.year());
        if !taken.insert(k.clone()) {
            k = format!("{k}-{}", issue.id);
            taken.insert(k.clone());
        }
        out.insert(issue.id, k);
    }
    out
}

fn pdf_url(id: u64) -> String {
    format!("{API}/journals/{id}/pdf/download")
}

/// The issue's text, the site's or, when the site has not read it, the answer our OCR keeps or
/// gives; its file put in the bucket at its first read.
async fn text(
    client: &JoTgClient,
    ocr: Option<&Ocr>,
    bucket: &Bucket,
    issue: &JoTgIssue,
) -> Result<Option<(String, Read, usize)>> {
    let file = key::jo_tg(issue.id);
    let pdf = match bucket.get(&file).await? {
        Some(bytes) => Some(bytes.to_vec()),
        None => match client.pdf(issue.id).await? {
            Some(pdf) => {
                bucket.put(&file, pdf.clone()).await?;
                Some(pdf)
            }
            None => {
                tracing::warn!(
                    id = issue.id,
                    "jo-tg: the site serves no PDF for a listed issue"
                );
                None
            }
        },
    };
    if let Some(text) = &issue.text {
        return Ok(Some((text.clone(), Read::Site, 0)));
    }
    let answer = key::ocr(&file);
    if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
        return Ok(Some((scanned(&pages), Read::Kept, 0)));
    }
    let (Some(ocr), Some(pdf)) = (ocr, pdf) else {
        return Ok(None);
    };
    let reading = match ocr
        .document_kept(bucket, &answer, &pdf, &format!("{SOURCE}-{}", issue.id))
        .await
    {
        Ok(reading) => reading,
        Err(e) if !ocr.spent() => {
            tracing::warn!(id = issue.id, error = %e, "jo-tg: the OCR failed, the issue left for a later run");
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    Ok(Some((
        scanned(&reading.pages),
        Read::Ocr,
        reading.pages.len(),
    )))
}

/// The OCR's text, opened by the cover's header, where the OCR leaves the issue's day.
fn scanned(pages: &[Value]) -> String {
    let header = pages.first().and_then(|p| p["header"].as_str());
    format!("{}\n{}", header.unwrap_or_default(), ocr::text(pages))
}

pub async fn sync_jo_tg(a: JoTgArgs) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let ocr = match a.pages {
        0 => None,
        _ => Ocr::tenants_or_warn(&repo, &a.ocr_tenant).await?,
    };
    let bucket = settings.bucket()?;
    let client = JoTgClient::new(&settings.egress_proxy)?;
    let listed = client.issues().await?;
    let uids = issue_uids(&listed);
    let held_issues = repo.journal_issue_uids(JOURNAL, EDITION.language).await?;
    let only: HashSet<u64> = a.only.iter().copied().collect();
    let (private, mut issues): (Vec<&JoTgIssue>, Vec<&JoTgIssue>) = listed
        .iter()
        .filter(|i| a.years.contains(&i.year()))
        .filter(|i| only.is_empty() || only.contains(&i.id))
        .filter(|i| a.recut || !only.is_empty() || !held_issues.contains(&uids[&i.id]))
        .partition(|i| i.private);
    issues.sort_by(|x, y| (&x.day, x.id).cmp(&(&y.day, y.id)));
    let mut base = Base::of(&repo, COUNTRY, SOURCE).await?;
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let (mut ocr_pages, mut cut, mut unread, mut acts_kept, mut unlisted_left) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut tally: HashMap<String, usize> = HashMap::new();
    let mut reads: HashMap<String, usize> = HashMap::new();
    let mut cuts = Cuts::default();
    let launched = AtomicUsize::new(0);
    let mut texts = futures::stream::iter(issues.iter().copied())
        .map(|listed_issue| {
            let within = ocr
                .as_ref()
                .filter(|o| launched.load(Ordering::Relaxed) < a.pages && !o.spent());
            let (client, bucket, launched) = (&client, &bucket, &launched);
            async move {
                let got = async {
                    let issue = match listed_issue.acts_complete() {
                        true => listed_issue.clone(),
                        false => client.issue(listed_issue.id).await?,
                    };
                    let read = text(client, within, bucket, &issue).await?;
                    Ok::<_, anyhow::Error>(read.map(|r| (issue, r)))
                }
                .await;
                if let Ok(Some((_, (_, _, pages)))) = &got {
                    launched.fetch_add(*pages, Ordering::Relaxed);
                }
                (listed_issue, got)
            }
        })
        .buffer_unordered(IN_FLIGHT);
    let mut failing = 0usize;
    while let Some((listed_issue, got)) = texts.next().await {
        let (issue, (md, read, pages)) = match got {
            Ok(Some(got)) => {
                failing = 0;
                got
            }
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::spent) => {
                tracing::warn!(id = listed_issue.id, error = %e, "jo-tg: every Vibe key refused, stopping");
                break;
            }
            Err(e) if refused(&e) || failing + 1 >= FAILING => return Err(e),
            Err(e) => {
                failing += 1;
                unread += 1;
                tracing::warn!(id = listed_issue.id, error = %e, "jo-tg: the issue failed, left for a later run");
                continue;
            }
        };
        let issue = &issue;
        if let (Some(ocr), true) = (&ocr, pages > 0) {
            ocr.park_spent(&repo).await?;
        }
        ocr_pages += pages;
        cut += 1;
        *reads.entry(format!("{read:?}")).or_default() += 1;
        let issue_uid = &uids[&issue.id];
        let issue_day = match read {
            Read::Site => issue.day.clone(),
            Read::Kept | Read::Ocr => {
                lj_parse::jo_tg_masthead_day(&md, issue.year()).unwrap_or_else(|| issue.day.clone())
            }
        };
        let all = lj_parse::jo_tg_acts(Some(&md), issue.year(), &issue.acts);
        let (acts, left): (Vec<JoTgAct>, Vec<JoTgAct>) = all
            .into_iter()
            .partition(|x| x.listed.is_some() || law(x.act.nature) || issue.acts.is_empty());
        unlisted_left += left.len();
        acts_kept += acts.len();
        let planned: Vec<(String, Plan, &JoTgAct)> = acts
            .iter()
            .enumerate()
            .map(|(rank, x)| {
                let place = format!("{issue_uid}-{}", rank + 1);
                let (uid, plan) = plan(&mut base, &mut cuts, x, (issue.year(), &issue_day), &place);
                (uid, plan, x)
            })
            .collect();
        for (uid, plan, x) in &planned {
            *tally.entry(format!("{plan:?}")).or_default() += 1;
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{issue_uid}\t{}\t{issue_day}\t{read:?}\t{}\t{}\t{}\t{uid}\t{plan:?}\t{}\t{}\t{}\t{}",
                    issue.id,
                    x.act.nature.nature(),
                    x.act.number,
                    x.act.day.as_deref().unwrap_or(""),
                    x.cut,
                    x.listed.is_some(),
                    match plan {
                        Plan::Text => articles(&x.act).len(),
                        _ => 0,
                    },
                    x.act.title.replace(['\t', '\n'], " ")
                )?;
            }
        }
        if !a.dry_run {
            write_issue(
                &repo,
                issue,
                &issue_day,
                issue_uid,
                &planned,
                read_on,
                &mut publie_targets,
            )
            .await?;
        }
        tracing::info!(
            issue = issue_uid,
            id = issue.id,
            day = issue_day,
            read = ?read,
            pages,
            acts = acts.len(),
            unlisted_left = left.len(),
            "jo-tg: issue cut"
        );
    }
    if let Some(ocr) = &ocr {
        ocr.park_spent(&repo).await?;
    }
    if let Some(mut r) = report {
        r.flush()?;
    }
    tracing::info!(
        listed = listed.len(),
        queued = issues.len(),
        private = private.len(),
        cut,
        unread,
        ocr_pages,
        acts = acts_kept,
        unlisted_left,
        reads = ?reads,
        plans = ?tally,
        dry_run = a.dry_run,
        "jo-tg: run done"
    );
    Ok(())
}

fn issue_title(issue: &JoTgIssue, issue_day: &str) -> String {
    let kind = match issue.kind.as_str() {
        "special" => " spécial",
        "supplement" => ", supplément",
        _ => "",
    };
    let on =
        day(Some(issue_day)).map_or(String::new(), |d| format!(" du {}", d.format("%d/%m/%Y")));
    format!(
        "Journal officiel de la République togolaise n° {}{kind}{on}",
        issue.number
    )
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    issue: &JoTgIssue,
    issue_day: &str,
    issue_uid: &str,
    planned: &[(String, Plan, &JoTgAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, x)| json!({"text_uid": uid, "title": x.act.title}))
        .collect();
    let number = issue_uid.trim_start_matches(&format!("{JOURNAL}/"));
    let url = pdf_url(issue.id);
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: JOURNAL.to_string(),
        num: Some(number.to_string()),
        date_publi: day(Some(issue_day)),
        eli: Some(url.clone()),
        title: issue_title(issue, issue_day),
        toc: json!(toc),
    };
    repo.upsert_journal_issues(EDITION, std::slice::from_ref(&row))
        .await
        .map_err(|e| anyhow!("upsert_journal_issues {issue_uid}: {e}"))?;
    let mut placed = HashSet::new();
    for (rank, (uid, plan, x)) in planned.iter().enumerate() {
        let act = &x.act;
        let title = act
            .title
            .replace('*', "")
            .trim_end_matches(['.', ' '])
            .to_string();
        let at = match x.listed.as_ref().and_then(|l| l.page) {
            Some(page) => format!("{url}#page={page}"),
            None => url.clone(),
        };
        if *plan == Plan::Text {
            let doc = CorpusDoc {
                text_uid: uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: COUNTRY.to_string(),
                title: title.clone(),
                title_key: None,
                nature: act.nature.nature().to_string(),
                translation: "officiel".to_string(),
                source_url: Some(at.clone()),
                source_asof: None,
                source_upstream_url: Some(at.clone()),
                date_texte: act.day.clone(),
                effect_date: Some(issue_day.to_string()),
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles: articles(act),
                links: Vec::new(),
            };
            load_doc(repo, &doc, read_on, SOURCE, publie_targets).await?;
        }
        if !placed.insert(uid.clone()) {
            continue;
        }
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: JOURNAL.to_string(),
            nature: Some(act.nature.nature().to_string()),
            nor: None,
            title: title.clone(),
            date_texte: day(act.day.as_deref()),
            date_publi: day(Some(issue_day)),
            url: at,
            body: None,
        };
        repo.upsert_publications(EDITION, std::slice::from_ref(&publication))
            .await
            .map_err(|e| anyhow!("upsert_publications {uid}: {e}"))?;
        let facts = json!({
            "text_uid": uid,
            "date_publi": issue_day,
            "num_parution": number,
            "title": title,
            "keywords": [],
            "blocks": {},
        });
        repo.upsert_publication_facts(EDITION, std::slice::from_ref(&facts))
            .await
            .map_err(|e| anyhow!("upsert_publication_facts {uid}: {e}"))?;
        repo.place_publications(
            EDITION,
            &[IssuePlacement {
                text_uid: uid.clone(),
                issue_uid: issue_uid.to_string(),
                issue_rank: rank as i32 + 1,
            }],
        )
        .await
        .map_err(|e| anyhow!("place_publications {uid}: {e}"))?;
    }
    Ok(())
}
