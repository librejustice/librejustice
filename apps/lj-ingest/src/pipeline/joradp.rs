//! Algeria's Journal officiel: each issue from joradp.dz kept in the bucket; the French edition read from its text layer or by the OCR and cut into its acts, the Arabic edition read by the OCR, each act hung on its French counterpart.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_parse::{JoradpAct, JoradpNature};
use lj_sources::joradp::{pdf_url, JoradpClient};
use lj_store::repository::{
    ArticleLanguageWrite, DecisionRepository, Edition, IssuePlacement, JournalIssueRow,
    PublicationRow,
};
use serde_json::{json, Value};

use super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const SOURCE: &str = "joradp";
const JOURNAL: &str = "JORADP";
const LANGUAGE: &str = "fr";
const EDITION: Edition = Edition {
    language: LANGUAGE,
    status: "official",
};
const ARABIC: Edition = Edition {
    language: "ar",
    status: "authentic",
};
/// A year's numbering ends at this many missing files in a row.
const GAP: u32 = 3;
/// Letters and digits a page of text carries at least; a scan's layer carries none or a few.
const TEXT_PER_PAGE: usize = 200;
/// The commonest French words, one per 30 letters of prose and one per 100 of an issue of tables;
/// a layer whose font maps its letters to other codes carries none.
const COMMON: [&str; 6] = ["de", "la", "le", "les", "et", "des"];
const LETTERS_PER_COMMON: usize = 500;
/// Issues read at once; the pool's window spaces their pages among its accounts.
const IN_FLIGHT: usize = 8;

pub struct JoradpArgs {
    /// `fr` or `ar`.
    pub language: &'static str,
    pub years: RangeInclusive<i32>,
    /// The issues to read alone, as `(year, number)`, written or not; when empty, every issue of the
    /// years the base lacks.
    pub only: Vec<(i32, u32)>,
    /// Pages the OCR reads at most; a scan it has not read is left for a later run.
    pub pages: usize,
    pub ocr_tenant: String,
    pub dry_run: bool,
    /// Where the run writes one line per act.
    pub report: Option<PathBuf>,
}

/// `2025/15`, an issue as `--only` names it.
pub fn joradp_issue(s: &str) -> std::result::Result<(i32, u32), String> {
    let (year, number) = s
        .split_once('/')
        .ok_or_else(|| format!("{s}: expected <year>/<number>"))?;
    Ok((
        year.parse().map_err(|e| format!("{s}: {e}"))?,
        number.parse().map_err(|e| format!("{s}: {e}"))?,
    ))
}

/// Why an act gets its publication and no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The base or an earlier issue holds the act under its uid and day: printed again, it is placed
    /// in this issue and its publication stays its first issue's.
    InBase,
    /// A curated text carries its number.
    Twin,
    /// A nomination, a concession, an honour: no rule.
    Individual,
    /// An arrêté, a décision, an avis, an erratum, or an act printed without a number.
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

fn code(nature: JoradpNature) -> &'static str {
    match nature {
        JoradpNature::Loi | JoradpNature::LoiOrganique => "LOI",
        JoradpNature::Ordonnance => "ORDONNANCE",
        JoradpNature::DecretLegislatif => "DECRET-LEGISLATIF",
        JoradpNature::DecretPresidentiel => "DECRET-PRESIDENTIEL",
        JoradpNature::DecretExecutif => "DECRET-EXECUTIF",
        JoradpNature::Decret => "DECRET",
        JoradpNature::Arrete => "ARRETE",
        JoradpNature::Decision => "DECISION",
        JoradpNature::Avis => "AVIS",
        JoradpNature::Other => "ACTE",
    }
}

/// The uids met so far, each with its act's day and, but for the base's, the issue that printed it
/// and its object.
type Seen = HashMap<String, (Option<chrono::NaiveDate>, Option<((i32, u32), String)>)>;

/// What the act writes, and under which uid: `DZ/LOI-84-11`, or `DZ/JORADP-2025-1-4` by its place.
/// A number met again on another day is a second act the journal numbered alike, keyed by its day;
/// on the same day with another object, or in the same issue, it is keyed by its place.
fn plan(act: &JoradpAct, issue: (i32, u32), rank: usize, seen: &mut Seen) -> (String, Write) {
    let (year, num) = issue;
    let by_place = || {
        (
            format!("DZ/JORADP-{year}-{num}-{rank}"),
            Write::Publication(Held::Journal),
        )
    };
    let number = act
        .number
        .as_deref()
        .map(lj_parse::journal_number_key)
        .filter(|n| {
            !n.is_empty() && !matches!(act.nature, JoradpNature::Arrete | JoradpNature::Other)
        });
    let erratum = lj_fold::fold(&act.title)
        .to_lowercase()
        .contains("rectificatif");
    let Some(number) = number.filter(|_| !erratum) else {
        return by_place();
    };
    let uid = format!("DZ/{}-{number}", code(act.nature));
    let law = matches!(
        act.nature,
        JoradpNature::Loi | JoradpNature::LoiOrganique | JoradpNature::Ordonnance
    );
    if law {
        if let Some(twin) = lj_norm::text_aliases::numbered("DZ/", &number) {
            return (twin.to_string(), Write::Publication(Held::Twin));
        }
    }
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
            seen.insert(uid.clone(), (signed, Some((issue, object))));
        }
        Some((_, None)) => return (uid, Write::Publication(Held::InBase)),
        Some((_, Some((at, was)))) if *at != issue && *was == object => {
            return (uid, Write::Publication(Held::InBase))
        }
        Some(_) => return by_place(),
    }
    if matches!(act.nature, JoradpNature::Decision | JoradpNature::Avis) {
        return (uid, Write::Publication(Held::Journal));
    }
    let decree = matches!(
        act.nature,
        JoradpNature::DecretPresidentiel | JoradpNature::DecretExecutif | JoradpNature::Decret
    );
    if decree && lj_parse::ejo_individual(&act.title) && !lj_parse::ejo_general(&act.title) {
        return (uid, Write::Publication(Held::Individual));
    }
    (uid, Write::Text)
}

/// The first 40 letters and digits of what the title says after its day's year.
fn object(act: &JoradpAct) -> String {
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

fn issue_title(number: u32, published: Option<chrono::NaiveDate>) -> String {
    let name = "Journal officiel de la République algérienne démocratique et populaire";
    match published {
        Some(d) => format!("{name} n° {number} du {}", d.format("%d/%m/%Y")),
        None => format!("{name} n° {number}"),
    }
}

fn articles(act: &JoradpAct) -> Vec<CorpusArticle> {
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

/// The issues of `years`, or `only` alone, whose file the bucket holds or the site gives, each
/// file the site gives put in the bucket. Once the site refuses a request, the bucket's alone.
async fn issues(
    client: &JoradpClient,
    bucket: &Bucket,
    language: &str,
    years: &RangeInclusive<i32>,
    only: &[(i32, u32)],
) -> Result<Vec<(i32, u32)>> {
    let years: BTreeSet<i32> = match only.is_empty() {
        true => years.clone().collect(),
        false => only.iter().map(|&(year, _)| year).collect(),
    };
    let (mut out, mut refused) = (Vec::new(), false);
    for year in years {
        let held: BTreeSet<u32> = bucket
            .keys(&format!("joradp/{language}/{year}"))
            .await?
            .iter()
            .filter_map(|k| k.rsplit('/').next()?.strip_suffix(".pdf")?.parse().ok())
            .collect();
        let wanted: BTreeSet<u32> = only
            .iter()
            .filter(|&&(y, _)| y == year)
            .map(|&(_, n)| n)
            .collect();
        let (mut number, mut missing) = (0, 0);
        loop {
            number = match wanted.is_empty() {
                true => number + 1,
                false => match wanted.range(number + 1..).next() {
                    Some(&n) => n,
                    None => break,
                },
            };
            let found = held.contains(&number)
                || (!refused
                    && match client.pdf(language, year, number).await {
                        Ok(Some(pdf)) => {
                            bucket
                                .put(&format!("{}.pdf", stem(language, (year, number))), pdf)
                                .await?;
                            true
                        }
                        Ok(None) => false,
                        Err(e) => {
                            tracing::warn!(year, number, error = %e, "joradp: the site refused, its new issues left for a later run");
                            refused = true;
                            false
                        }
                    });
            if found {
                out.push((year, number));
                missing = 0;
                continue;
            }
            if refused {
                out.extend(
                    held.range(number + 1..)
                        .filter(|n| wanted.is_empty() || wanted.contains(n))
                        .map(|&n| (year, n)),
                );
                break;
            }
            tracing::debug!(year, number, "joradp: no file");
            missing += 1;
            if missing >= GAP && wanted.is_empty() {
                break;
            }
        }
        tracing::info!(
            year,
            issues = out.iter().filter(|&&(y, _)| y == year).count(),
            "joradp: year listed"
        );
    }
    Ok(out)
}

fn stem(language: &str, (year, number): (i32, u32)) -> String {
    format!("joradp/{language}/{year}/{number:03}")
}

/// The text of a typeset issue, its pages read column by column; `None` for a scan, whose layer
/// carries no text or a few letters a page, and for a layer that reads as no French.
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
    Ok(Some(lj_parse::joradp_text(&pages)))
}

/// The issue's text in reading order and the pages the OCR read for it, `None` for a scan no OCR
/// reads.
async fn text(
    bucket: &Bucket,
    ocr: Option<&Ocr>,
    issue: (i32, u32),
) -> Result<Option<(String, usize)>> {
    let stem = stem(LANGUAGE, issue);
    let file = format!("{stem}.pdf");
    let pdf = bucket
        .get(&file)
        .await?
        .ok_or_else(|| anyhow!("{file}: gone from the bucket"))?;
    let bytes = pdf.clone();
    let layer = tokio::task::spawn_blocking(move || typeset(&bytes))
        .await
        .map_err(|e| anyhow!("text layer task: {e}"))??;
    if let Some(text) = layer {
        return Ok(Some((text, 0)));
    }
    let answer = key::ocr(&stem);
    if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
        return Ok(Some((scanned(&pages), 0)));
    }
    let Some(ocr) = ocr else {
        return Ok(None);
    };
    let reading = ocr
        .document_kept(bucket, &answer, &pdf, &stem.replace('/', "-"))
        .await?;
    Ok(Some((scanned(&reading.pages), reading.pages.len())))
}

/// The OCR's text, opened by the cover's header, where the OCR leaves the issue's day.
fn scanned(pages: &[Value]) -> String {
    let header = pages.first().and_then(|p| p["header"].as_str());
    format!("{}\n{}", header.unwrap_or_default(), ocr::text(pages))
}

pub async fn sync_joradp(a: JoradpArgs) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let ocr = match a.pages {
        0 => None,
        _ => {
            let ocr = Ocr::tenants(&repo, &a.ocr_tenant).await?;
            if ocr.is_none() {
                tracing::warn!(tenants = %a.ocr_tenant, "joradp: no Vibe key in the pool, the scans left for a later run");
            }
            ocr
        }
    };
    let bucket = settings.bucket()?;
    let client = JoradpClient::new(&settings.egress_proxy)?;
    if a.language == ARABIC.language {
        return arabic(&a, &repo, ocr.as_ref(), &bucket, &client).await;
    }
    let mut seen: Seen = repo
        .country_texts("DZ")
        .await?
        .into_iter()
        .map(|t| (t.text_uid, (t.signed, None)))
        .collect();
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let written = match a.only.is_empty() {
        true => repo.journal_issue_uids(JOURNAL, LANGUAGE).await?,
        false => HashSet::new(),
    };
    let issues: Vec<(i32, u32)> = issues(&client, &bucket, LANGUAGE, &a.years, &a.only)
        .await?
        .into_iter()
        .filter(|&(year, number)| !written.contains(&format!("{JOURNAL}/{year}-{number}")))
        .collect();
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let (mut cut, mut unread, mut read, mut acts_cut) = (0, 0, 0, 0);
    let mut tally: HashMap<String, usize> = HashMap::new();
    let launched = AtomicUsize::new(0);
    let mut texts = futures::stream::iter(issues.iter().copied())
        .map(|issue| {
            let within = ocr
                .as_ref()
                .filter(|o| launched.load(Ordering::Relaxed) < a.pages && !o.spent());
            let (bucket, launched) = (&bucket, &launched);
            async move {
                let got = text(bucket, within, issue).await;
                if let Ok(Some((_, pages))) = &got {
                    launched.fetch_add(*pages, Ordering::Relaxed);
                }
                (issue, got)
            }
        })
        .buffered(IN_FLIGHT);
    while let Some((issue, got)) = texts.next().await {
        let (year, number) = issue;
        let (md, pages) = match got {
            Ok(Some(got)) => got,
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::spent) => {
                tracing::warn!(year, number, error = %e, "joradp: every Vibe key refused, stopping");
                break;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::refused) => {
                tracing::warn!(year, number, error = %e, "joradp: a Vibe key refused, the issue left for a later run");
                unread += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        read += pages;
        cut += 1;
        let published = day(lj_parse::joradp_masthead_day(&md).as_deref());
        let issue_uid = format!("{JOURNAL}/{year}-{number}");
        let acts = lj_parse::joradp_acts(&md);
        acts_cut += acts.len();
        let mut planned: Vec<(String, Write, &JoradpAct)> = Vec::with_capacity(acts.len());
        for (rank, act) in acts.iter().enumerate() {
            let (uid, write) = plan(act, issue, rank + 1, &mut seen);
            planned.push((uid, write, act));
        }
        for (uid, write, act) in &planned {
            *tally.entry(format!("{write:?}")).or_default() += 1;
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{year}\t{number}\t{}\t{}\t{}\t{}\t{uid}\t{write:?}\t{}\t{}",
                    published.map(|d| d.to_string()).unwrap_or_default(),
                    act.nature.nature(),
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
        if let (Some(ocr), true) = (&ocr, pages > 0) {
            ocr.park_spent(&repo).await?;
        }
        tracing::info!(
            year,
            number,
            published = ?published,
            pages,
            acts = acts.len(),
            "joradp: issue cut"
        );
    }
    drop(texts);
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
        "joradp: run done"
    );
    Ok(())
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    (year, number): (i32, u32),
    published: Option<chrono::NaiveDate>,
    issue_uid: &str,
    planned: &[(String, Write, &JoradpAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let url = pdf_url(LANGUAGE, year, number);
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, act)| json!({"text_uid": uid, "title": act.title}))
        .collect();
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: JOURNAL.to_string(),
        num: Some(number.to_string()),
        date_publi: published,
        eli: Some(url.clone()),
        title: issue_title(number, published),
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
                jurisdiction: "DZ".to_string(),
                title: title.clone(),
                title_key: None,
                nature: act.nature.nature().to_string(),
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
        if *write == Write::Publication(Held::InBase) {
            place(repo, EDITION, uid, issue_uid, rank).await?;
            continue;
        }
        let body = write.body().then(|| {
            lj_core::normalizer::normalize_chars(&lj_parse::clean_ocr_markdown(&act.text))
        });
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: JOURNAL.to_string(),
            nature: Some(act.nature.nature().to_string()),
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
            "num_parution": number.to_string(),
            "title": title,
            "keywords": [],
            "blocks": {},
        });
        repo.upsert_publication_facts(EDITION, std::slice::from_ref(&facts))
            .await
            .map_err(|e| anyhow!("upsert_publication_facts {uid}: {e}"))?;
        place(repo, EDITION, uid, issue_uid, rank).await?;
    }
    Ok(())
}

async fn place(
    repo: &DecisionRepository<'_>,
    edition: Edition<'_>,
    uid: &str,
    issue_uid: &str,
    rank: usize,
) -> Result<()> {
    repo.place_publications(
        edition,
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

/// An OCR page as the Arabic parser reads it, its blocks and their boxes.
fn ocr_page(page: &Value) -> Result<lj_parse::OcrPage> {
    let blocks = page["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            let at = |k: &str| {
                b[k].as_f64()
                    .ok_or_else(|| anyhow!("an OCR block without {k}"))
            };
            Ok(lj_parse::OcrBlock {
                kind: b["type"].as_str().unwrap_or_default().to_string(),
                x0: at("top_left_x")?,
                y0: at("top_left_y")?,
                x1: at("bottom_right_x")?,
                y1: at("bottom_right_y")?,
                content: b["content"].as_str().unwrap_or_default().to_string(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(lj_parse::OcrPage {
        width: page["dimensions"]["width"].as_f64().unwrap_or_default(),
        blocks,
    })
}

/// The Arabic issue's text and the pages the OCR read for it, `None` when no OCR reads it.
async fn arabic_text(
    bucket: &Bucket,
    ocr: Option<&Ocr>,
    issue: (i32, u32),
) -> Result<Option<(String, usize)>> {
    let stem = stem(ARABIC.language, issue);
    let answer = key::ocr(&stem);
    let (pages, read) = match ocr::kept::<Vec<Value>>(bucket, &answer).await? {
        Some(pages) => (pages, 0),
        None => {
            let Some(ocr) = ocr else {
                return Ok(None);
            };
            let file = format!("{stem}.pdf");
            let pdf = bucket
                .get(&file)
                .await?
                .ok_or_else(|| anyhow!("{file}: gone from the bucket"))?;
            let reading = ocr
                .document_kept(bucket, &answer, &pdf, &stem.replace('/', "-"))
                .await?;
            let read = reading.pages.len();
            (reading.pages, read)
        }
    };
    let pages = pages.iter().map(ocr_page).collect::<Result<Vec<_>>>()?;
    Ok(Some((lj_parse::joradp_ar_text(&pages), read)))
}

/// The Arabic of a text's articles, each version hung on by its number.
fn hang(
    versions: &[(i64, String, Option<chrono::NaiveDate>)],
    act: &JoradpAct,
) -> Vec<ArticleLanguageWrite> {
    let checksum = xxhash_rust::xxh3::xxh3_64(act.text.as_bytes());
    let articles: HashMap<String, String> = lj_parse::joradp_ar_articles(&act.text)
        .into_iter()
        .map(|(num, texte)| (lj_norm::article_key::identity_key(&num), texte))
        .collect();
    let mut rows: Vec<ArticleLanguageWrite> = versions
        .iter()
        .filter_map(|(id, num, _)| {
            let texte = articles.get(&lj_norm::article_key::identity_key(num))?;
            Some(ArticleLanguageWrite {
                article_id: *id,
                text_status: ARABIC.status.to_string(),
                texte: lj_core::normalizer::normalize_chars(texte),
                title_path: None,
                content_checksum: i64::from_ne_bytes(checksum.to_ne_bytes()),
            })
        })
        .collect();
    rows.sort_by_key(|r| r.article_id);
    rows
}

/// An Arabic act paired with its French counterpart's uid, and the Arabic of that text's articles
/// when the French edition made it a text.
type Paired<'a> = (String, &'a JoradpAct, Option<Vec<ArticleLanguageWrite>>);

/// The Arabic edition: each issue the base holds in French and lacks in Arabic, read by the OCR,
/// its acts paired in order with the French issue's.
async fn arabic(
    a: &JoradpArgs,
    repo: &DecisionRepository<'_>,
    ocr: Option<&Ocr>,
    bucket: &Bucket,
    client: &JoradpClient,
) -> Result<()> {
    let written = match a.only.is_empty() {
        true => repo.journal_issue_uids(JOURNAL, ARABIC.language).await?,
        false => HashSet::new(),
    };
    let french = repo.journal_issue_uids(JOURNAL, LANGUAGE).await?;
    let issues: Vec<(i32, u32)> = issues(client, bucket, ARABIC.language, &a.years, &a.only)
        .await?
        .into_iter()
        .filter(|&(year, number)| {
            let uid = format!("{JOURNAL}/{year}-{number}");
            french.contains(&uid) && !written.contains(&uid)
        })
        .collect();
    let texts = repo.texts_of_source("DZ", SOURCE).await?;
    let held: HashSet<String> = repo
        .country_texts("DZ")
        .await?
        .into_iter()
        .map(|t| t.text_uid)
        .collect();
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let (mut cut, mut unread, mut read, mut acts_cut, mut paired, mut hung) = (0, 0, 0, 0, 0, 0);
    let launched = AtomicUsize::new(0);
    let mut read_issues = futures::stream::iter(issues.iter().copied())
        .map(|issue| {
            let within = ocr.filter(|o| launched.load(Ordering::Relaxed) < a.pages && !o.spent());
            let launched = &launched;
            async move {
                let got = arabic_text(bucket, within, issue).await;
                if let Ok(Some((_, pages))) = &got {
                    launched.fetch_add(*pages, Ordering::Relaxed);
                }
                (issue, got)
            }
        })
        .buffered(IN_FLIGHT);
    while let Some((issue, got)) = read_issues.next().await {
        let (year, number) = issue;
        let (md, pages) = match got {
            Ok(Some(got)) => got,
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if ocr.is_some_and(Ocr::spent) => {
                tracing::warn!(year, number, error = %e, "joradp: every Vibe key refused, stopping");
                break;
            }
            Err(e) if ocr.is_some_and(Ocr::refused) => {
                tracing::warn!(year, number, error = %e, "joradp: a Vibe key refused, the issue left for a later run");
                unread += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        read += pages;
        cut += 1;
        let issue_uid = format!("{JOURNAL}/{year}-{number}");
        let (published, toc) = repo
            .journal_issue_toc(&issue_uid, LANGUAGE)
            .await?
            .ok_or_else(|| anyhow!("{issue_uid}: gone from the base in French"))?;
        let entries: Vec<(&str, &str)> = toc
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e["text_uid"].as_str()?, e["title"].as_str()?)))
            .collect();
        let french_acts: Vec<JoradpAct> = entries
            .iter()
            .map(|&(_, title)| {
                lj_parse::joradp_heading(title).unwrap_or_else(|| JoradpAct {
                    nature: JoradpNature::Other,
                    number: None,
                    day: None,
                    title: title.to_string(),
                    text: String::new(),
                })
            })
            .collect();
        let acts = lj_parse::joradp_ar_acts(&md);
        acts_cut += acts.len();
        let pairs = lj_parse::joradp_ar_pairs(&acts, &french_acts);
        let mut planned: Vec<Paired> = Vec::with_capacity(acts.len());
        for (act, pair) in acts.iter().zip(&pairs) {
            let uid = pair.map(|j| entries[j].0.to_string());
            let rows = match &uid {
                Some(uid) if texts.contains(uid) => {
                    Some(hang(&repo.article_version_ends(uid).await?, act))
                }
                _ => None,
            };
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{year}\t{number}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    published.map(|d| d.to_string()).unwrap_or_default(),
                    act.nature.nature(),
                    act.number.as_deref().unwrap_or(""),
                    act.day.as_deref().unwrap_or(""),
                    uid.as_deref().unwrap_or(""),
                    rows.as_ref()
                        .map_or("-".to_string(), |r| r.len().to_string()),
                    act.title.replace(['\t', '\n'], " ")
                )?;
            }
            if let Some(uid) = uid {
                paired += 1;
                hung += rows.as_ref().map_or(0, Vec::len);
                planned.push((uid, act, rows));
            }
        }
        if !a.dry_run {
            write_arabic_issue(repo, issue, published, &issue_uid, &planned, &held).await?;
        }
        if let (Some(ocr), true) = (ocr, pages > 0) {
            ocr.park_spent(repo).await?;
        }
        tracing::info!(
            year,
            number,
            pages,
            acts = acts.len(),
            french = entries.len(),
            paired = planned.len(),
            "joradp: Arabic issue cut"
        );
    }
    drop(read_issues);
    if let Some(ocr) = ocr {
        ocr.park_spent(repo).await?;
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
        paired,
        articles = hung,
        dry_run = a.dry_run,
        "joradp: Arabic run done"
    );
    Ok(())
}

/// The Arabic issue, each paired act's publication in Arabic, written in the issue that first
/// published it in French, and each text's articles in Arabic and its Arabic title.
async fn write_arabic_issue(
    repo: &DecisionRepository<'_>,
    (year, number): (i32, u32),
    published: Option<chrono::NaiveDate>,
    issue_uid: &str,
    planned: &[Paired<'_>],
    held: &HashSet<String>,
) -> Result<()> {
    let url = pdf_url(ARABIC.language, year, number);
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, act, _)| json!({"text_uid": uid, "title": act.title}))
        .collect();
    let name = "الجريدة الرسمية للجمهورية الجزائرية الديمقراطية الشعبية";
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: JOURNAL.to_string(),
        num: Some(number.to_string()),
        date_publi: published,
        eli: Some(url.clone()),
        title: format!("{name}، العدد {number}"),
        toc: json!(toc),
    };
    repo.upsert_journal_issues(ARABIC, std::slice::from_ref(&row))
        .await
        .map_err(|e| anyhow!("upsert_journal_issues {issue_uid}: {e}"))?;
    let uids: Vec<&str> = planned.iter().map(|(uid, _, _)| uid.as_str()).collect();
    let first = repo.publication_days(&uids, LANGUAGE).await?;
    let mut titles: Vec<(&str, &str)> = Vec::new();
    let mut placed = HashSet::new();
    for (rank, (uid, act, rows)) in planned.iter().enumerate() {
        if !placed.insert(uid.as_str()) {
            continue;
        }
        if let Some(rows) = rows {
            repo.replace_language_texts(uid, ARABIC.language, rows)
                .await
                .map_err(|e| anyhow!("replace_language_texts {uid}: {e}"))?;
            titles.push((uid, act.title.as_str()));
        }
        if first.get(uid.as_str()).is_none_or(|d| *d == published) {
            let body = (!held.contains(uid)).then(|| {
                lj_core::normalizer::normalize_chars(&lj_parse::clean_ocr_markdown(&act.text))
            });
            let publication = PublicationRow {
                text_uid: uid.clone(),
                journal_code: JOURNAL.to_string(),
                nature: Some(act.nature.nature().to_string()),
                nor: None,
                title: act.title.clone(),
                date_texte: day(act.day.as_deref()),
                date_publi: published,
                url: url.clone(),
                body,
            };
            repo.upsert_publications(ARABIC, std::slice::from_ref(&publication))
                .await
                .map_err(|e| anyhow!("upsert_publications {uid}: {e}"))?;
            let facts = json!({
                "text_uid": uid,
                "date_publi": published.map(|d| d.to_string()),
                "num_parution": number.to_string(),
                "title": act.title,
                "keywords": [],
                "blocks": {},
            });
            repo.upsert_publication_facts(ARABIC, std::slice::from_ref(&facts))
                .await
                .map_err(|e| anyhow!("upsert_publication_facts {uid}: {e}"))?;
        }
        place(repo, ARABIC, uid, issue_uid, rank).await?;
    }
    if !titles.is_empty() {
        repo.put_language_titles(ARABIC.language, &titles)
            .await
            .map_err(|e| anyhow!("put_language_titles {issue_uid}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(nature: JoradpNature, number: Option<&str>, day: &str, title: &str) -> JoradpAct {
        JoradpAct {
            nature,
            number: number.map(str::to_string),
            day: Some(day.to_string()),
            title: title.to_string(),
            text: String::new(),
        }
    }

    #[test]
    fn a_law_a_code_carries_is_its_twin_and_a_decree_of_the_same_number_is_a_text() {
        let mut seen = Seen::new();
        let procedure = act(
            JoradpNature::Loi,
            Some("08-09"),
            "2008-02-25",
            "Loi n° 08-09 du 25 février 2008 portant code de procédure civile et administrative",
        );
        assert_eq!(
            plan(&procedure, (2008, 21), 1, &mut seen),
            (
                "DZ/CODE-PROCEDURE-CIVILE-ADMINISTRATIVE".to_string(),
                Write::Publication(Held::Twin)
            )
        );
        let decree = act(
            JoradpNature::DecretExecutif,
            Some("08-09"),
            "2008-01-19",
            "Décret exécutif n° 08-09 du 19 janvier 2008 fixant les attributions du ministre",
        );
        assert_eq!(
            plan(&decree, (2008, 4), 2, &mut seen),
            ("DZ/DECRET-EXECUTIF-08-09".to_string(), Write::Text)
        );
    }

    #[test]
    fn a_number_met_again_is_its_act_printed_again_on_its_day_and_another_act_on_another() {
        let mut seen = Seen::from([("DZ/LOI-12-01".to_string(), (day(Some("2012-01-12")), None))]);
        let electoral = act(
            JoradpNature::LoiOrganique,
            Some("12-01"),
            "2012-01-12",
            "Loi organique n° 12-01 du 12 janvier 2012 relative au régime électoral",
        );
        assert_eq!(
            plan(&electoral, (2012, 1), 1, &mut seen),
            ("DZ/LOI-12-01".to_string(), Write::Publication(Held::InBase))
        );
        let worship = act(
            JoradpNature::Ordonnance,
            Some("06-03"),
            "2006-02-28",
            "Ordonnance n° 06-03 du 28 février 2006 fixant les conditions d'exercice des cultes",
        );
        let service = act(
            JoradpNature::Ordonnance,
            Some("06-03"),
            "2006-07-15",
            "Ordonnance n° 06-03 du 15 juillet 2006 portant statut général de la fonction publique",
        );
        assert_eq!(plan(&worship, (2006, 12), 1, &mut seen).1, Write::Text);
        assert_eq!(
            plan(&service, (2006, 46), 1, &mut seen),
            ("DZ/ORDONNANCE-06-03-2006-07-15".to_string(), Write::Text)
        );
        assert_eq!(
            plan(&worship, (2006, 54), 7, &mut seen),
            (
                "DZ/ORDONNANCE-06-03".to_string(),
                Write::Publication(Held::InBase)
            )
        );
        let misprinted = act(
            JoradpNature::DecretExecutif,
            Some("02-283"),
            "2002-09-03",
            "Décret exécutif n° 02-283 du 3 septembre 2002 portant transfert du siège",
        );
        assert_eq!(plan(&misprinted, (2002, 60), 3, &mut seen).1, Write::Text);
        assert_eq!(
            plan(&misprinted, (2002, 60), 4, &mut seen),
            (
                "DZ/JORADP-2002-60-4".to_string(),
                Write::Publication(Held::Journal)
            )
        );
        let school = act(
            JoradpNature::Decret,
            Some("65-69"),
            "1965-03-11",
            "Décret n° 65-69 du 11 mars 1965 portant création d'une école nationale vétérinaire",
        );
        let census = act(
            JoradpNature::Decret,
            Some("65-69"),
            "1965-03-11",
            "Décret n° 65-69 du 11 mars 1965 portant création d'une commission centrale du recensement",
        );
        assert_eq!(plan(&school, (1965, 22), 2, &mut seen).1, Write::Text);
        assert_eq!(
            plan(&census, (1965, 23), 5, &mut seen).0,
            "DZ/JORADP-1965-23-5"
        );
        let again = act(
            JoradpNature::Decret,
            Some("64-185 bis"),
            "1964-06-22",
            "Décret n° 64-185 bis du 22 juin 1964 créant un comité de gestion provisoire",
        );
        assert_eq!(
            plan(&again, (1964, 66), 1, &mut seen),
            ("DZ/DECRET-64-185-BIS".to_string(), Write::Text)
        );
    }

    #[test]
    fn an_act_without_a_number_or_an_erratum_is_keyed_by_its_place_and_its_publication_carries_its_text(
    ) {
        let mut seen = Seen::new();
        let nomination = act(
            JoradpNature::DecretPresidentiel,
            None,
            "2025-01-07",
            "Décret présidentiel du 7 janvier 2025 portant nomination d'un directeur",
        );
        let (uid, write) = plan(&nomination, (2025, 1), 4, &mut seen);
        assert_eq!(uid, "DZ/JORADP-2025-1-4");
        assert!(write.body());
        let erratum = act(
            JoradpNature::DecretExecutif,
            Some("12-370"),
            "2012-10-24",
            "Décret exécutif n° 12-370 du 24 octobre 2012 portant déclassement de parcelles (réctificatif)",
        );
        assert_eq!(
            plan(&erratum, (2014, 19), 9, &mut seen).0,
            "DZ/JORADP-2014-19-9"
        );
        let ruling = act(
            JoradpNature::Decision,
            Some("01/D.CC/19"),
            "2019-11-11",
            "Décision n° 01/D.CC/19 du 11 novembre 2019",
        );
        assert_eq!(
            plan(&ruling, (2019, 70), 2, &mut seen),
            (
                "DZ/DECISION-01-D-CC-19".to_string(),
                Write::Publication(Held::Journal)
            )
        );
        assert_eq!(
            plan(&ruling, (2019, 71), 1, &mut seen).1,
            Write::Publication(Held::InBase)
        );
    }

    #[test]
    fn a_decree_that_names_a_person_writes_its_publication_alone_and_a_law_never_does() {
        let mut seen = Seen::new();
        let medal = act(
            JoradpNature::DecretPresidentiel,
            Some("06-87"),
            "2006-02-20",
            "Décret présidentiel n° 06-87 du 20 février 2006 portant attribution de la médaille de l'Ordre du mérite national",
        );
        assert_eq!(
            plan(&medal, (2006, 10), 1, &mut seen).1,
            Write::Publication(Held::Individual)
        );
        let grant = act(
            JoradpNature::DecretExecutif,
            Some("18-165"),
            "2018-06-14",
            "Décret exécutif n° 18-165 du 14 juin 2018 fixant les modalités d'octroi des décisions anticipées",
        );
        assert_eq!(plan(&grant, (2018, 36), 1, &mut seen).1, Write::Text);
        let disabled = act(
            JoradpNature::Loi,
            Some("02-09"),
            "2002-05-08",
            "Loi n° 02-09 du 8 mai 2002 relative à la protection et à la promotion des personnes handicapées",
        );
        assert_eq!(plan(&disabled, (2002, 34), 2, &mut seen).1, Write::Text);
    }
}
