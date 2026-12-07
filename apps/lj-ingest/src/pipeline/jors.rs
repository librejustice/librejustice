//! Senegal's Journal officiel from Vie-Publique.sn: each issue read by the OCR, its answer kept in
//! the bucket, then cut into its acts. Every act is a publication of its issue; an act the base
//! lacks is also a text.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use lj_bucket::{key, Bucket};
use lj_parse::{JorsAct, JorsIssue, JorsNature};
use lj_sources::jors::JorsClient;
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationRow,
};
use serde_json::{json, Value};

use super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const SOURCE: &str = "jo-sn";
const JOURNAL: &str = "JORS";
const EDITION: Edition = Edition {
    language: "fr",
    status: "authentic",
};

pub struct JorsArgs {
    pub years: RangeInclusive<i32>,
    /// The site's document ids to read alone, every issue of the years when empty.
    pub only: Vec<u64>,
    /// Cuts again the issues the base holds.
    pub recut: bool,
    /// Pages the OCR reads at most; an issue it has not read is left for a later run.
    pub pages: usize,
    pub per_minute: u64,
    pub ocr_tenant: String,
    pub dry_run: bool,
    /// Where the run writes one line per act.
    pub report: Option<PathBuf>,
}

/// Why an act gets its publication and no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The base holds a text under its uid.
    InBase,
    /// A curated text carries its number.
    Twin,
    /// A nomination, a concession, an honour: no rule.
    Individual,
    /// A ruling, the journal's and not a norm.
    Ruling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Write {
    Text,
    Publication(Held),
}

/// An act's uid by the scheme SenegalLII keys the same act: `SN/LOI-2008-35`, `SN/DECRET-64-019`,
/// `SN/ARRETE-2022-021782` (an arrêté's number after its year).
pub(super) fn uid(act: &JorsAct, issue_year: &str) -> String {
    let code = match act.nature {
        JorsNature::Loi | JorsNature::LoiOrganique | JorsNature::LoiConstitutionnelle => "LOI",
        JorsNature::Ordonnance => "ORDONNANCE",
        JorsNature::Decret => "DECRET",
        JorsNature::Arrete => "ARRETE",
        JorsNature::Decision => "DECISION",
    };
    let number = match act.nature {
        JorsNature::Arrete if !act.number.contains('-') => {
            let year = act.day.as_deref().map_or(issue_year, |d| &d[..4]);
            format!("{year}-{}", act.number)
        }
        _ => act.number.clone(),
    };
    format!("SN/{code}-{}", lj_parse::journal_number_key(&number))
}

/// A uid's comparison key, each number without its leading zeros: SenegalLII writes `66-2` the
/// act the journal numbers `66-02`.
pub(super) fn bare_key(uid: &str) -> String {
    uid.split('-')
        .map(|t| match t.trim_start_matches('0') {
            "" if !t.is_empty() => "0",
            bare if t.bytes().all(|b| b.is_ascii_digit()) => bare,
            _ => t,
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Numbers the OCR misread in a heading: the issue's document id, the number read, the number
/// printed. Issue 14283 is JO 4506 of 28 July 1976, which a later issue cites for loi 76-66; its
/// summary and the acts around them give 76-67 to the next one.
const MISREAD: &[(u64, &str, &str)] = &[(14283, "73-73", "76-66"), (14283, "76-87", "76-67")];

/// What the act writes, and under which uid: a text this lane wrote is written again.
fn plan(
    act: &JorsAct,
    held: &HashMap<String, String>,
    ours: &HashSet<String>,
    issue_year: &str,
) -> (String, Write) {
    let law = matches!(
        act.nature,
        JorsNature::Loi | JorsNature::LoiOrganique | JorsNature::LoiConstitutionnelle
    );
    if act.nature == JorsNature::Decision {
        return (uid(act, issue_year), Write::Publication(Held::Ruling));
    }
    if law {
        if let Some(twin) = lj_norm::text_aliases::numbered("SN/", &act.number) {
            return (twin.to_string(), Write::Publication(Held::Twin));
        }
    }
    let uid = uid(act, issue_year);
    if let Some(existing) = held.get(&bare_key(&uid)) {
        return match ours.contains(existing) {
            true => (existing.clone(), Write::Text),
            false => (existing.clone(), Write::Publication(Held::InBase)),
        };
    }
    if lj_parse::ejo_individual(&act.title) {
        return (uid, Write::Publication(Held::Individual));
    }
    (uid, Write::Text)
}

pub(super) fn day(d: Option<&str>) -> Option<chrono::NaiveDate> {
    d.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

fn issue_title(number: &str, issue: &JorsIssue) -> String {
    match day(Some(&issue.day)) {
        Some(d) => format!(
            "Journal officiel de la République du Sénégal n° {number} du {}",
            d.format("%d/%m/%Y")
        ),
        None => format!("Journal officiel de la République du Sénégal n° {number}"),
    }
}

/// An act's articles from its OCR markdown, its whole body as one when it numbers none.
pub(super) fn articles(markdown: &str) -> Vec<CorpusArticle> {
    let text = lj_parse::clean_ocr_markdown(markdown);
    let article =
        |num: String, num_key: Option<String>, texte: &str, path: Option<String>| CorpusArticle {
            num,
            num_key,
            texte: Some(lj_core::normalizer::normalize_chars(texte)),
            texte_original: None,
            lang_original: None,
            translation: None,
            nota: None,
            versions: None,
            title_path: path,
        };
    let numbered: Vec<CorpusArticle> = lj_parse::journal_text_articles(&text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    match numbered.is_empty() {
        true => vec![article(
            String::new(),
            Some("body".to_string()),
            &lj_parse::journal_text_body(&text),
            None,
        )],
        false => numbered,
    }
}

/// An issue's text, from the answer the bucket keeps or read by the OCR when `ocr` is given, and
/// its PDF kept in the bucket beside the answer; `None` when no OCR reads it or the site has no file.
async fn markdown(
    client: &JorsClient,
    ocr: Option<&Ocr>,
    bucket: &Bucket,
    issue: &JorsIssue,
) -> Result<Option<(String, usize)>> {
    let stem = format!("jors/{}", issue.id);
    let answer = key::ocr(&stem);
    let file = format!("{stem}.pdf");
    let kept = ocr::kept::<Vec<Value>>(bucket, &answer).await?;
    if kept.is_none() && ocr.is_none() {
        return Ok(None);
    }
    let pdf = match bucket.get(&file).await? {
        Some(bytes) => bytes.to_vec(),
        None => {
            let Some(pdf) = client.pdf(issue).await? else {
                tracing::warn!(
                    id = issue.id,
                    url = issue.pdf_url(),
                    "jors: the site serves no PDF for a listed issue"
                );
                return Ok(None);
            };
            bucket.put(&file, pdf.clone()).await?;
            pdf
        }
    };
    match (kept, ocr) {
        (Some(pages), _) => Ok(Some((ocr::text(&pages), 0))),
        (None, Some(ocr)) => {
            let reading = ocr
                .document_kept(bucket, &answer, &pdf, &format!("jors-{}", issue.id))
                .await?;
            Ok(Some((reading.text(), reading.pages.len())))
        }
        (None, None) => Ok(None),
    }
}

pub async fn sync_jors(a: JorsArgs) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let ocr = match a.pages {
        0 => None,
        _ => Ocr::tenants_or_warn(&repo, &a.ocr_tenant).await?,
    };
    let bucket = settings.archive()?;
    let client = JorsClient::new(&settings.egress_proxy)?;
    let only: HashSet<u64> = a.only.iter().copied().collect();
    let held_issues = repo.journal_issue_elis(JOURNAL, EDITION.language).await?;
    let mut issues = Vec::new();
    for year in a.years.clone() {
        issues.extend(
            client
                .issues(year)
                .await?
                .into_iter()
                .filter(|i| only.is_empty() || only.contains(&i.id))
                .filter(|i| a.recut || !only.is_empty() || !held_issues.contains(&i.page_url())),
        );
    }
    issues.sort_by(|x, y| (&x.day, x.id).cmp(&(&y.day, y.id)));
    let held: HashMap<String, String> = repo
        .country_texts("SN")
        .await?
        .into_iter()
        .map(|t| (bare_key(&t.text_uid), t.text_uid))
        .collect();
    let ours = repo.texts_of_source("SN", SOURCE).await?;
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let started = Instant::now();
    let (mut read, mut cut, mut unread, mut acts_cut) = (0usize, 0usize, 0usize, 0usize);
    let mut tally: HashMap<String, usize> = HashMap::new();
    for issue in &issues {
        let within = ocr.as_ref().filter(|o| read < a.pages && !o.spent());
        let (md, pages) = match markdown(&client, within, &bucket, issue).await {
            Ok(Some(got)) => got,
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::spent) => {
                tracing::warn!(id = issue.id, error = %e, "jors: every OCR key refused, stopping");
                break;
            }
            Err(e) => return Err(e),
        };
        if let (Some(ocr), true) = (&ocr, pages > 0) {
            ocr.park_spent(&repo).await?;
        }
        read += pages;
        cut += 1;
        let number = lj_parse::jors_masthead_number(&md)
            .or_else(|| issue.number.clone())
            .unwrap_or_else(|| format!("WP{}", issue.id));
        let issue_uid = format!("{JOURNAL}/{number}");
        let mut acts = lj_parse::jors_acts(&md);
        for act in &mut acts {
            if let Some((.., printed)) = MISREAD
                .iter()
                .find(|(id, read, _)| *id == issue.id && *read == act.number)
            {
                act.title = act.title.replacen(&act.number, printed, 1);
                act.number = printed.to_string();
            }
        }
        acts_cut += acts.len();
        let planned: Vec<(String, Write, &JorsAct)> = acts
            .iter()
            .map(|act| {
                let (uid, write) = plan(act, &held, &ours, &issue.day[..4]);
                (uid, write, act)
            })
            .collect();
        for (uid, write, act) in &planned {
            *tally.entry(format!("{write:?}")).or_default() += 1;
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{}\t{number}\t{}\t{}\t{}\t{}\t{uid}\t{write:?}\t{}",
                    issue.id,
                    issue.day,
                    act.nature.nature(),
                    act.number,
                    act.day.as_deref().unwrap_or(""),
                    act.title.replace(['\t', '\n'], " ")
                )?;
            }
        }
        if !a.dry_run {
            write_issue(
                &repo,
                issue,
                &number,
                &issue_uid,
                &planned,
                read_on,
                &mut publie_targets,
            )
            .await?;
        }
        tracing::info!(
            id = issue.id,
            number,
            day = issue.day,
            pages,
            acts = acts.len(),
            "jors: issue cut"
        );
        if pages > 0 {
            let due = Duration::from_secs(read as u64 * 60 / a.per_minute);
            tokio::time::sleep(due.saturating_sub(started.elapsed())).await;
        }
    }
    if let Some(ocr) = &ocr {
        ocr.park_spent(&repo).await?;
    }
    if let Some(mut r) = report {
        r.flush()?;
    }
    tracing::info!(
        listed = issues.len(),
        cut,
        unread,
        pages = read,
        acts = acts_cut,
        plans = ?tally,
        dry_run = a.dry_run,
        "jors: run done"
    );
    Ok(())
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    issue: &JorsIssue,
    number: &str,
    issue_uid: &str,
    planned: &[(String, Write, &JorsAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, act)| json!({"text_uid": uid, "title": act.title}))
        .collect();
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: JOURNAL.to_string(),
        num: Some(number.to_string()),
        date_publi: day(Some(&issue.day)),
        eli: Some(issue.page_url()),
        title: issue_title(number, issue),
        toc: json!(toc),
    };
    repo.upsert_journal_issues(EDITION, std::slice::from_ref(&row))
        .await
        .map_err(|e| anyhow!("upsert_journal_issues {issue_uid}: {e}"))?;
    let mut placed = HashSet::new();
    for (rank, (uid, write, act)) in planned.iter().enumerate() {
        if !placed.insert(uid.clone()) {
            continue;
        }
        let title = act.title.trim_end_matches(['.', ' ']).to_string();
        if *write == Write::Text {
            let doc = CorpusDoc {
                text_uid: uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: "SN".to_string(),
                title: title.clone(),
                title_key: None,
                nature: act.nature.nature().to_string(),
                translation: "officiel".to_string(),
                source_url: Some(issue.page_url()),
                source_asof: None,
                source_upstream_url: issue.pdf_url(),
                date_texte: act.day.clone(),
                effect_date: Some(issue.day.clone()),
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles: articles(&act.text),
                links: Vec::new(),
            };
            load_doc(repo, &doc, read_on, SOURCE, publie_targets).await?;
        }
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: JOURNAL.to_string(),
            nature: Some(act.nature.nature().to_string()),
            nor: None,
            title: title.clone(),
            date_texte: day(act.day.as_deref()),
            date_publi: day(Some(&issue.day)),
            url: issue.page_url(),
            body: None,
        };
        repo.upsert_publications(EDITION, std::slice::from_ref(&publication))
            .await
            .map_err(|e| anyhow!("upsert_publications {uid}: {e}"))?;
        let facts = json!({
            "text_uid": uid,
            "date_publi": issue.day,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn act(nature: JorsNature, number: &str, day: &str, title: &str) -> JorsAct {
        JorsAct {
            nature,
            number: number.to_string(),
            day: Some(day.to_string()),
            title: title.to_string(),
            text: String::new(),
        }
    }

    #[test]
    fn an_act_the_base_holds_under_other_zeros_writes_its_publication_alone() {
        let held: HashMap<String, String> = [("SN/LOI-66-2", "SN/LOI-66-2")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let law = act(
            JorsNature::Loi,
            "66-02",
            "1966-01-18",
            "LOI n° 66-02 du 18 janvier 1966 relative aux loyers",
        );
        assert_eq!(
            plan(&law, &held, &HashSet::new(), "1966"),
            ("SN/LOI-66-2".to_string(), Write::Publication(Held::InBase))
        );
        let ours = HashSet::from(["SN/LOI-66-2".to_string()]);
        assert_eq!(
            plan(&law, &held, &ours, "1966"),
            ("SN/LOI-66-2".to_string(), Write::Text)
        );
    }

    #[test]
    fn an_arrete_is_keyed_after_its_year_and_a_nomination_writes_no_text() {
        let held = HashMap::new();
        let rule = act(
            JorsNature::Arrete,
            "021782",
            "2022-07-21",
            "Arrêté ministériel n° 021782 du 21 juillet 2022 fixant les tarifs",
        );
        assert_eq!(
            plan(&rule, &held, &HashSet::new(), "2022"),
            ("SN/ARRETE-2022-021782".to_string(), Write::Text)
        );
        let nomination = act(
            JorsNature::Decret,
            "64-024",
            "1964-01-15",
            "DECRET n° 64-024 du 15 janvier 1964 portant nomination de commandants de cercles",
        );
        assert_eq!(
            plan(&nomination, &held, &HashSet::new(), "2022"),
            (
                "SN/DECRET-64-024".to_string(),
                Write::Publication(Held::Individual)
            )
        );
    }
}
