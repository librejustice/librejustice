//! Morocco's Bulletin officiel, French edition: each issue's PDF kept in the bucket, read from its text layer or from the OCR's kept answer, cut into its acts.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;

use anyhow::{anyhow, Result};
use lj_bucket::{key, Bucket};
use lj_parse::{BoAct, BoIssue, BoNature};
use lj_sources::sgg::{BoEdition, SggClient};
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationRow,
};
use serde_json::{json, Value};

use super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use crate::config::Settings;
use crate::ocr;

const SOURCE: &str = "sgg";
const JOURNAL: &str = "JO-MA";
const LANGUAGE: &str = "fr";
const EDITION: Edition = Edition {
    language: LANGUAGE,
    status: "official",
};
/// Letters and digits a page of text carries at least; a scan's layer carries none or a few.
const TEXT_PER_PAGE: usize = 200;
const COMMON: [&str; 6] = ["de", "la", "le", "les", "et", "des"];
const LETTERS_PER_COMMON: usize = 500;

pub struct BoActsArgs {
    pub years: RangeInclusive<i32>,
    /// The issues to read alone, by their numbers, written or not; when empty, every issue of the
    /// years the base lacks.
    pub only: Vec<String>,
    pub dry_run: bool,
    /// Where the run writes one line per act.
    pub report: Option<PathBuf>,
}

/// Why an act gets its publication and no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// An earlier issue of the run printed it: it is placed in this one, its publication the first's.
    Again,
    /// The base holds its text, from Adala or an earlier run, or a code its law made.
    InBase,
    /// Printed under « TEXTES PARTICULIERS », or naming a person or one case.
    Individual,
    /// A décision, an act printed without a number, an erratum.
    Journal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Write {
    Text,
    Publication(Held),
}

impl Write {
    /// The publication carries the act's text when no row of `legal_text` does.
    fn body(&self) -> bool {
        matches!(
            self,
            Write::Publication(Held::Individual) | Write::Publication(Held::Journal)
        )
    }
}

fn code(act: &BoAct) -> &'static str {
    match (act.promulgates.is_some(), act.nature) {
        (true, _) => "LOI",
        (_, BoNature::Dahir) => "DAHIR",
        (_, BoNature::DecretLoi) => "DECRET-LOI",
        (_, BoNature::Decret) => "DECRET",
        (_, BoNature::Arrete) => "ARRETE",
        (_, BoNature::Decision) => "DECISION",
        (_, BoNature::Other) => "ACTE",
    }
}

fn nature(act: &BoAct) -> &'static str {
    match &act.promulgates {
        Some((true, _)) => "LOI_ORGANIQUE",
        Some((false, _)) => "LOI",
        None => act.nature.nature(),
    }
}

/// The uids met so far, each with its act's day and, but for the base's, the issue that printed it
/// and its object.
type Seen = HashMap<String, (Option<chrono::NaiveDate>, Option<(String, String)>)>;

/// What the act writes, and under which uid: `MA/LOI-14-16`, `MA/DECRET-2-26-814`, or
/// `MA/BO-7558-4` by its place. A number met again on another day is keyed by its day; on the same
/// day with another object, or in the same issue, by its place.
fn plan(act: &BoAct, issue: &str, rank: usize, seen: &mut Seen) -> (String, Write) {
    let by_place = || {
        (
            format!("MA/BO-{issue}-{rank}"),
            Write::Publication(Held::Journal),
        )
    };
    let number = act
        .promulgates
        .as_ref()
        .map(|(_, law)| law.as_str())
        .or(act.number.as_deref())
        .map(lj_parse::journal_number_key)
        .filter(|n| !n.is_empty() && act.nature != BoNature::Other);
    let erratum = lj_fold::fold(&act.title)
        .to_lowercase()
        .contains("rectificatif");
    let Some(number) = number.filter(|_| !erratum) else {
        return by_place();
    };
    if let Some(made) = lj_parse::adala_code(&number) {
        return (format!("MA/{made}"), Write::Publication(Held::InBase));
    }
    let uid = format!("MA/{}-{number}", code(act));
    let signed = day(act.day.as_deref());
    let uid = match seen.get(&uid) {
        Some(&(other, _)) if other != signed => match signed {
            Some(signed) => format!("{uid}-{signed}"),
            None => return by_place(),
        },
        _ => uid,
    };
    let object = object(act);
    match seen.get(&uid) {
        None => {
            seen.insert(uid.clone(), (signed, Some((issue.to_string(), object))));
        }
        Some((_, None)) => return (uid, Write::Publication(Held::InBase)),
        Some((_, Some((at, was)))) if at != issue && *was == object => {
            return (uid, Write::Publication(Held::Again))
        }
        Some(_) => return by_place(),
    }
    if act.nature == BoNature::Decision {
        return (uid, Write::Publication(Held::Journal));
    }
    let individual = act.particular
        || (act.promulgates.is_none()
            && lj_parse::ejo_individual(&act.title)
            && !lj_parse::ejo_general(&act.title));
    if individual {
        return (uid, Write::Publication(Held::Individual));
    }
    (uid, Write::Text)
}

/// The first 40 letters and digits of what the title says after its day's year.
fn object(act: &BoAct) -> String {
    let title = lj_fold::fold(&act.title).to_lowercase();
    let year = act.day.as_deref().map_or("", |d| &d[..4]);
    let after = match title.find(year) {
        Some(at) if !year.is_empty() => &title[at + year.len()..],
        _ => &title[..],
    };
    after
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(40)
        .collect()
}

fn day(d: Option<&str>) -> Option<chrono::NaiveDate> {
    d.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

fn articles(act: &BoAct) -> Vec<CorpusArticle> {
    let text = lj_parse::clean_ocr_markdown(&act.text);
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

/// The text of a typeset issue, its pages read column by column; `None` for a scan, whose layer
/// carries no text or a few letters a page.
fn typeset(pdf: &[u8]) -> Result<Option<String>> {
    let layer = lj_sources::pdf::pdftotext_extract(pdf)?;
    let pages = (lj_sources::pdf::page_count(pdf)? as usize).max(1);
    let letters = layer.chars().filter(|c| c.is_alphanumeric()).count();
    let common = layer
        .split_whitespace()
        .filter(|w| COMMON.contains(&w.to_lowercase().as_str()))
        .count();
    if letters < TEXT_PER_PAGE * pages || common * LETTERS_PER_COMMON < letters {
        return Ok(None);
    }
    let pages = lj_parse::jo_sgg_layer(&lj_sources::pdf::pdftotext_bbox_extract(pdf)?);
    Ok(Some(lj_parse::bo_text(&pages)))
}

/// The issue's text from its layer, else from the answer the OCR's lane kept, whole or without the
/// pages it invented on twice; `None` for a scan it has not read yet.
async fn text(bucket: &Bucket, file: &str, pdf: Vec<u8>) -> Result<Option<String>> {
    let layer = tokio::task::spawn_blocking(move || typeset(&pdf))
        .await
        .map_err(|e| anyhow!("text layer task: {e}"))??;
    if layer.is_some() {
        return Ok(layer);
    }
    let (pages, _) = ocr::kept_answer(bucket, &key::ocr(file)).await?;
    Ok((!pages.is_empty()).then(|| ocr::text(&pages.into_values().collect::<Vec<_>>())))
}

pub async fn sync_bo_ma_acts(a: BoActsArgs) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let bucket = settings.archive()?;
    let client = SggClient::new(&settings.egress_proxy)?;
    let listed = match client.issues(BoEdition::French).await {
        Ok(listed) => listed,
        Err(e) => {
            tracing::warn!(error = %e, "bo: the SGG refused its list, its new issues left for a later run");
            return Ok(());
        }
    };
    let written = match a.only.is_empty() {
        true => repo.journal_issue_uids(JOURNAL, LANGUAGE).await?,
        false => HashSet::new(),
    };
    let mut issues: Vec<BoIssue> = listed
        .into_iter()
        .filter(|i| match a.only.is_empty() {
            true => i.day[..4].parse().is_ok_and(|y: i32| a.years.contains(&y)),
            false => a.only.contains(&i.number),
        })
        .filter(|i| !written.contains(&format!("{JOURNAL}/{}", i.number)))
        .collect();
    issues.sort_by(|x, y| (&x.day, &x.number).cmp(&(&y.day, &y.number)));
    let mut seen: Seen = repo
        .country_texts("MA")
        .await?
        .into_iter()
        .map(|t| (t.text_uid, (t.signed, None)))
        .collect();
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let (mut cut, mut unread, mut acts_cut, mut refused) = (0, 0, 0, false);
    let mut tally: HashMap<String, usize> = HashMap::new();
    for issue in &issues {
        let file = format!("sgg/{}/{}", BoEdition::French.code(), issue.number);
        let pdf = match bucket.get(&file).await? {
            Some(pdf) => pdf.to_vec(),
            None if refused => {
                unread += 1;
                continue;
            }
            None => match client.pdf(issue).await {
                Ok(Some(pdf)) => {
                    bucket.put(&file, pdf.clone()).await?;
                    pdf
                }
                Ok(None) => {
                    tracing::warn!(
                        issue = issue.number,
                        url = issue.url,
                        "bo: the SGG serves no PDF for a listed issue"
                    );
                    unread += 1;
                    continue;
                }
                Err(e) => {
                    tracing::warn!(issue = issue.number, error = %e, "bo: the SGG refused, its new issues left for a later run");
                    refused = true;
                    unread += 1;
                    continue;
                }
            },
        };
        let Some(md) = text(&bucket, &file, pdf).await? else {
            unread += 1;
            continue;
        };
        cut += 1;
        let published = day(Some(&issue.day));
        let issue_uid = format!("{JOURNAL}/{}", issue.number);
        let acts = lj_parse::bo_acts(&md);
        acts_cut += acts.len();
        let planned: Vec<(String, Write, &BoAct)> = acts
            .iter()
            .enumerate()
            .map(|(rank, act)| {
                let (uid, write) = plan(act, &issue.number, rank + 1, &mut seen);
                (uid, write, act)
            })
            .collect();
        for (uid, write, act) in &planned {
            *tally.entry(format!("{write:?}")).or_default() += 1;
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{}\t{}\t{}\t{}\t{}\t{uid}\t{write:?}\t{}\t{}",
                    issue.number,
                    issue.day,
                    nature(act),
                    act.number.as_deref().unwrap_or(""),
                    act.day.as_deref().unwrap_or(""),
                    articles(act).len(),
                    act.title.replace(['\t', '\n'], " ")
                )?;
            }
        }
        if !a.dry_run {
            write_issue(
                &repo,
                issue,
                published,
                &issue_uid,
                &planned,
                read_on,
                &mut publie_targets,
            )
            .await?;
        }
        tracing::info!(
            issue = issue.number,
            day = issue.day,
            acts = acts.len(),
            "bo: issue cut"
        );
    }
    if let Some(mut r) = report {
        r.flush()?;
    }
    tracing::info!(
        listed = issues.len(),
        cut,
        unread,
        acts = acts_cut,
        plans = ?tally,
        dry_run = a.dry_run,
        "bo: run done"
    );
    Ok(())
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    issue: &BoIssue,
    published: Option<chrono::NaiveDate>,
    issue_uid: &str,
    planned: &[(String, Write, &BoAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let url = issue.url.clone();
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, act)| json!({"text_uid": uid, "title": act.title}))
        .collect();
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: JOURNAL.to_string(),
        num: Some(issue.number.clone()),
        date_publi: published,
        eli: Some(url.clone()),
        title: match published {
            Some(d) => format!(
                "Bulletin officiel n° {} du {}",
                issue.number,
                d.format("%d/%m/%Y")
            ),
            None => format!("Bulletin officiel n° {}", issue.number),
        },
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
                jurisdiction: "MA".to_string(),
                title: title.clone(),
                title_key: None,
                nature: nature(act).to_string(),
                translation: "officiel".to_string(),
                source_url: Some(url.clone()),
                source_asof: None,
                source_upstream_url: Some(url.clone()),
                date_texte: act.day.clone(),
                effect_date: published.map(|d| d.to_string()).or_else(|| act.day.clone()),
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles: articles(act),
                links: Vec::new(),
            };
            load_doc(repo, &doc, read_on, SOURCE, publie_targets).await?;
        }
        if *write == Write::Publication(Held::Again) {
            place(repo, uid, issue_uid, rank).await?;
            continue;
        }
        let body = write.body().then(|| {
            lj_core::normalizer::normalize_chars(&lj_parse::clean_ocr_markdown(&act.text))
        });
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: JOURNAL.to_string(),
            nature: Some(nature(act).to_string()),
            nor: None,
            title: title.clone(),
            date_texte: day(act.day.as_deref()),
            date_publi: published,
            url: url.clone(),
            body,
        };
        repo.upsert_publications(EDITION, std::slice::from_ref(&publication))
            .await
            .map_err(|e| anyhow!("upsert_publications {uid}: {e}"))?;
        let facts = json!({
            "text_uid": uid,
            "date_publi": published.map(|d| d.to_string()),
            "num_parution": issue.number,
            "title": title,
            "keywords": [],
            "blocks": {},
        });
        repo.upsert_publication_facts(EDITION, std::slice::from_ref(&facts))
            .await
            .map_err(|e| anyhow!("upsert_publication_facts {uid}: {e}"))?;
        place(repo, uid, issue_uid, rank).await?;
    }
    Ok(())
}

async fn place(
    repo: &DecisionRepository<'_>,
    uid: &str,
    issue_uid: &str,
    rank: usize,
) -> Result<()> {
    repo.place_publications(
        EDITION,
        &[IssuePlacement {
            text_uid: uid.to_string(),
            issue_uid: issue_uid.to_string(),
            issue_rank: rank as i32 + 1,
        }],
    )
    .await
    .map_err(|e| anyhow!("place_publications {uid}: {e}"))?;
    Ok(())
}
