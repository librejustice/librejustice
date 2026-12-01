//! Tunisia's Journal officiel from jort.tn, cut into acts, each a publication of its issue and a
//! text the base lacks: the French edition from jort.tn's OCR markdown, the Arabic from our OCR.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use lj_bucket::{key, Bucket};
use lj_parse::{JortAct, JortNature};
use lj_sources::jort::{JortClient, JortIssue};
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationRow,
};
use regex::Regex;
use serde_json::{json, Value};

use super::jors::{articles, bare_key, day};
use super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const SOURCE: &str = "jo-tn";
const JOURNAL: &str = "JORT";

/// The edition a run reads: the French one, « pour information », or the Arabic, authentic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum JortLanguage {
    Fr,
    Ar,
}

impl JortLanguage {
    fn edition(self) -> Edition<'static> {
        match self {
            Self::Fr => Edition {
                language: "fr",
                status: "official",
            },
            Self::Ar => Edition {
                language: "ar",
                status: "authentic",
            },
        }
    }
}

/// A title that decides one case the shared rule does not name.
static CASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:expropriation|utilit[ée] publique|emprunt|dinar symbolique|homologation des proc[èe]s-verbaux)\b").expect("regex")
});
static FOOTNOTE_CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\(\d{1,2}\)[\s.]*$").expect("regex"));

pub struct JortArgs {
    pub language: JortLanguage,
    pub years: RangeInclusive<i32>,
    /// The issues to cut alone, `<year>-<number>`, whether the base holds them or not.
    pub only: Vec<String>,
    /// Stops before an issue once the run has lasted this long.
    pub minutes: Option<u64>,
    pub dry_run: bool,
    /// Where the run writes one line per act.
    pub report: Option<PathBuf>,
    /// The Arabic edition reads on the Vibe keys whose tenant starts with this.
    pub ocr_tenant: String,
}

/// Why an act gets its publication and no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The base holds a text under its uid.
    InBase,
    /// A curated text carries its number.
    Twin,
    /// A nomination, a concours, an expropriation: no rule.
    Individual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Write {
    Text,
    Publication(Held),
}

/// `TN/LOI-85-10`, `TN/DECRET-LOI-2011-14`, `TN/DECRET-2005-159`; an act with no number,
/// `TN/ARRETE-2005-01-26-<hash>`, by its day and a hash of its folded title.
fn uid(act: &JortAct) -> String {
    let code = act.nature.code();
    match &act.number {
        Some(number) => format!("TN/{code}-{}", lj_parse::journal_number_key(number)),
        None => {
            let hash = xxhash_rust::xxh3::xxh3_64(lj_fold::fold(&act.title).as_bytes());
            format!("TN/{code}-{}-{:08x}", act.day, hash >> 32)
        }
    }
}

/// A law or a décret-loi is always a text; a décret unless it decides one case; an arrêté when
/// it lays down general rules.
fn rules(act: &JortAct, language: JortLanguage) -> bool {
    let (case, general) = match language {
        JortLanguage::Fr => (
            lj_parse::ejo_individual(&act.title) || CASE.is_match(&act.title),
            lj_parse::ejo_general(&act.title),
        ),
        JortLanguage::Ar => (
            lj_parse::jort_ar_individual(&act.title),
            lj_parse::jort_ar_general(&act.title),
        ),
    };
    match act.nature {
        JortNature::Loi
        | JortNature::LoiOrganique
        | JortNature::LoiConstitutionnelle
        | JortNature::DecretLoi => true,
        JortNature::Decret => !case,
        JortNature::Arrete => !case && general,
    }
}

/// What the act writes, and under which uid.
fn plan(act: &JortAct, held: &HashMap<String, String>, language: JortLanguage) -> (String, Write) {
    let law = matches!(
        act.nature,
        JortNature::Loi | JortNature::LoiOrganique | JortNature::LoiConstitutionnelle
    );
    if let Some(number) = act.number.as_deref().filter(|_| law) {
        if let Some(twin) = lj_norm::text_aliases::numbered("TN/", number) {
            return (twin.to_string(), Write::Publication(Held::Twin));
        }
    }
    let uid = uid(act);
    if let Some(existing) = held.get(&bare_key(&uid)) {
        return (existing.clone(), Write::Publication(Held::InBase));
    }
    if !rules(act, language) {
        return (uid, Write::Publication(Held::Individual));
    }
    (uid, Write::Text)
}

fn act_title(act: &JortAct) -> String {
    FOOTNOTE_CALL
        .replace(&act.title, "")
        .trim_end_matches(['.', ',', '\u{060C}', ' '])
        .to_string()
}

/// The issue's markdown from the bucket, else from jort.tn and then kept, `None` while jort.tn
/// has not read the issue; its PDF is kept beside it.
async fn markdown(
    client: &JortClient,
    bucket: &Bucket,
    issue: &JortIssue,
) -> Result<Option<String>> {
    let JortIssue {
        language,
        year,
        number,
        ..
    } = issue;
    let md_key = key::jort_markdown(language, *year, number);
    let md = match bucket.get_zstd(&md_key).await? {
        Some(bytes) => String::from_utf8(bytes)?,
        None => {
            let Some(md) = client.markdown(issue).await? else {
                return Ok(None);
            };
            bucket.put_zstd(&md_key, md.as_bytes()).await?;
            md
        }
    };
    let pdf_key = key::jort_pdf(language, *year, number);
    if !bucket.contains(&pdf_key).await? {
        match client.pdf(issue).await? {
            Some(pdf) => bucket.put(&pdf_key, pdf).await?,
            None => tracing::warn!(url = issue.pdf_url, "jort: the catalog lists a missing PDF"),
        }
    }
    Ok(Some(md))
}

/// The Arabic issue's text, the masthead the OCR leaves in its first page's header before it:
/// the answer the bucket keeps, else the OCR's reading of the PDF, kept beside it. `None` while a
/// page the OCR invented on twice waits for a later run.
async fn scanned(
    client: &JortClient,
    bucket: &Bucket,
    reader: &Ocr,
    issue: &JortIssue,
) -> Result<Option<(String, usize)>> {
    let JortIssue {
        language,
        year,
        number,
        ..
    } = issue;
    let label = format!("jort-{language}-{year}-{number}");
    let answer = key::jort_ocr(language, *year, number);
    let text = |pages: &[Value]| {
        let header = pages.first().and_then(|p| p["header"].as_str());
        format!("{}\n{}", header.unwrap_or_default(), ocr::text(pages))
    };
    if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
        return Ok(Some((text(&pages), 0)));
    }
    let pdf_key = key::jort_pdf(language, *year, number);
    let pdf = match bucket.get(&pdf_key).await? {
        Some(bytes) => bytes.to_vec(),
        None => {
            let Some(pdf) = client.pdf(issue).await? else {
                tracing::warn!(url = issue.pdf_url, "jort: the catalog lists a missing PDF");
                return Ok(None);
            };
            bucket.put(&pdf_key, pdf.clone()).await?;
            pdf
        }
    };
    let reading = reader.document_kept(bucket, &answer, &pdf, &label).await?;
    if !reading.refused.is_empty() {
        tracing::warn!(issue = label, pages = ?reading.refused, "jort: pages the OCR invented on twice, the issue left for a later run");
        return Ok(None);
    }
    Ok(Some((text(&reading.pages), reading.pages.len())))
}

/// An Arabic act's articles, its body whole when none is numbered.
fn arabic_articles(markdown: &str) -> Vec<CorpusArticle> {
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
    let numbered: Vec<CorpusArticle> = lj_parse::jort_ar_articles(&text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    match numbered.is_empty() {
        true => vec![article(
            String::new(),
            Some("body".to_string()),
            &lj_parse::jort_ar_body(&text),
            None,
        )],
        false => numbered,
    }
}

fn act_articles(act: &JortAct, language: JortLanguage) -> Vec<CorpusArticle> {
    match language {
        JortLanguage::Fr => articles(&act.text),
        JortLanguage::Ar => arabic_articles(&act.text),
    }
}

/// jort.tn files a double issue under each of its numbers, the same PDF: it is read once, under
/// its first number.
fn once_per_file(issues: Vec<JortIssue>) -> Vec<JortIssue> {
    let mut seen = HashSet::new();
    issues
        .into_iter()
        .filter(|i| seen.insert((i.year, i.size)))
        .collect()
}

fn issue_uid(issue: &JortIssue) -> String {
    format!("{JOURNAL}/{}-{}", issue.year, issue.number)
}

pub async fn sync_jort(a: JortArgs) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let edition = a.language.edition();
    let reader = match a.language {
        JortLanguage::Fr => None,
        // Every Arabic issue is read by the OCR: with no key, nothing is read.
        JortLanguage::Ar => match Ocr::tenants_or_warn(&repo, &a.ocr_tenant).await? {
            Some(reader) => Some(reader),
            None => return Ok(()),
        },
    };
    let bucket = settings.bucket()?;
    let client = JortClient::new(&settings.egress_proxy)?;
    let only: HashSet<&str> = a.only.iter().map(String::as_str).collect();
    let mut issues: Vec<JortIssue> = once_per_file(client.issues(edition.language).await?)
        .into_iter()
        .filter(|i| a.years.contains(&i.year))
        .filter(|i| only.is_empty() || only.contains(format!("{}-{}", i.year, i.number).as_str()))
        .collect();
    if a.language == JortLanguage::Ar {
        let french: HashMap<(i32, String), u64> = client
            .issues(JortLanguage::Fr.edition().language)
            .await?
            .into_iter()
            .map(|i| ((i.year, i.number), i.size))
            .collect();
        issues.retain(|i| {
            french
                .get(&(i.year, i.number.clone()))
                .is_none_or(|&size| size == i.size)
        });
    }
    issues.sort_by(|x, y| (y.year, &y.number).cmp(&(x.year, &x.number)));
    let done = match only.is_empty() {
        true => repo.journal_issue_uids(JOURNAL, edition.language).await?,
        false => HashSet::new(),
    };
    let held: HashMap<String, String> = repo
        .country_texts("TN")
        .await?
        .into_iter()
        .map(|t| (bare_key(&t.text_uid), t.text_uid))
        .collect();
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let started = std::time::Instant::now();
    let budget = a.minutes.map(|m| std::time::Duration::from_secs(m * 60));
    let (mut cut, mut unread, mut undated, mut empty, mut pages) = (0, 0, 0, 0, 0);
    let (mut acts_cut, mut articles_cut) = (0usize, 0usize);
    let mut tally: HashMap<String, usize> = HashMap::new();
    for issue in issues.iter().filter(|i| !done.contains(&issue_uid(i))) {
        let uid_of_issue = issue_uid(issue);
        if budget.is_some_and(|b| started.elapsed() >= b) {
            tracing::info!(next = uid_of_issue, "jort: the run's minutes are spent");
            break;
        }
        let read = match &reader {
            None => markdown(&client, &bucket, issue)
                .await
                .map(|md| md.map(|md| (md, 0))),
            Some(reader) => scanned(&client, &bucket, reader, issue).await,
        };
        let (md, read) = match read {
            Ok(Some(got)) => got,
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if reader.as_ref().is_some_and(Ocr::spent) => {
                tracing::warn!(issue = uid_of_issue, error = %e, "jort: every Vibe key refused, stopping");
                break;
            }
            Err(e) if reader.as_ref().is_some_and(Ocr::refused) => {
                tracing::warn!(issue = uid_of_issue, error = %e, "jort: a Vibe key refused, the issue left for a later run");
                unread += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        pages += read;
        if let (Some(reader), true) = (&reader, read > 0) {
            reader.park_spent(&repo).await?;
        }
        let issue_day = match a.language {
            JortLanguage::Fr => lj_parse::jort_issue_day(&md, issue.year),
            JortLanguage::Ar => lj_parse::jort_ar_issue_day(&md, issue.year),
        };
        let Some(issue_day) = issue_day else {
            tracing::warn!(issue = uid_of_issue, "jort: no day on the masthead");
            undated += 1;
            continue;
        };
        let acts = match a.language {
            JortLanguage::Fr => lj_parse::jort_acts(&md),
            JortLanguage::Ar => lj_parse::jort_ar_acts(&md),
        };
        if acts.is_empty() {
            tracing::warn!(issue = uid_of_issue, "jort: no act cut");
            empty += 1;
            continue;
        }
        cut += 1;
        acts_cut += acts.len();
        let planned: Vec<(String, Write, &JortAct)> = acts
            .iter()
            .map(|act| {
                let (uid, write) = plan(act, &held, a.language);
                (uid, write, act)
            })
            .collect();
        for (uid, write, act) in &planned {
            *tally.entry(format!("{write:?}")).or_default() += 1;
            if *write == Write::Text {
                articles_cut += act_articles(act, a.language).len();
            }
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{uid_of_issue}\t{issue_day}\t{}\t{}\t{}\t{uid}\t{write:?}\t{}",
                    act.nature.nature(),
                    act.number.as_deref().unwrap_or(""),
                    act.day,
                    act_title(act).replace(['\t', '\n'], " ")
                )?;
            }
        }
        if !a.dry_run {
            write_issue(
                &repo,
                a.language,
                issue,
                &issue_day,
                &planned,
                read_on,
                &mut publie_targets,
            )
            .await?;
        }
        tracing::info!(
            issue = uid_of_issue,
            day = issue_day,
            acts = acts.len(),
            "jort: issue cut"
        );
    }
    if let Some(mut r) = report {
        r.flush()?;
    }
    if let Some(reader) = &reader {
        reader.park_spent(&repo).await?;
    }
    tracing::info!(
        listed = issues.len(),
        held = done.len(),
        cut,
        pages,
        unread,
        undated,
        empty,
        acts = acts_cut,
        articles = articles_cut,
        plans = ?tally,
        dry_run = a.dry_run,
        "jort: run done"
    );
    Ok(())
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    language: JortLanguage,
    issue: &JortIssue,
    issue_day: &str,
    planned: &[(String, Write, &JortAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let issue_uid = issue_uid(issue);
    let edition = language.edition();
    let number = issue.number.trim_start_matches('0');
    let published = day(Some(issue_day));
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, act)| json!({"text_uid": uid, "title": act_title(act)}))
        .collect();
    let title = match (language, published) {
        (JortLanguage::Fr, Some(d)) => format!(
            "Journal officiel de la République tunisienne n° {number} du {}",
            d.format("%d/%m/%Y")
        ),
        (JortLanguage::Fr, None) => {
            format!("Journal officiel de la République tunisienne n° {number}")
        }
        (JortLanguage::Ar, Some(d)) => format!(
            "الرائد الرسمي للجمهورية التونسية عدد {number} بتاريخ {}",
            d.format("%d/%m/%Y")
        ),
        (JortLanguage::Ar, None) => format!("الرائد الرسمي للجمهورية التونسية عدد {number}"),
    };
    let row = JournalIssueRow {
        issue_uid: issue_uid.clone(),
        journal_code: JOURNAL.to_string(),
        num: Some(number.to_string()),
        date_publi: published,
        eli: Some(issue.pdf_url.clone()),
        title,
        toc: json!(toc),
    };
    repo.upsert_journal_issues(edition, std::slice::from_ref(&row))
        .await
        .map_err(|e| anyhow!("upsert_journal_issues {issue_uid}: {e}"))?;
    let mut placed = HashSet::new();
    for (rank, (uid, write, act)) in planned.iter().enumerate() {
        if !placed.insert(uid.clone()) {
            continue;
        }
        let title = act_title(act);
        if *write == Write::Text {
            let doc = CorpusDoc {
                text_uid: uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: "TN".to_string(),
                title: title.clone(),
                title_key: None,
                nature: act.nature.nature().to_string(),
                translation: "officiel".to_string(),
                source_url: Some(issue.pdf_url.clone()),
                source_asof: None,
                source_upstream_url: None,
                date_texte: Some(act.day.clone()),
                effect_date: Some(issue_day.to_string()),
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles: act_articles(act, language),
                links: Vec::new(),
            };
            load_doc(repo, &doc, read_on, SOURCE, publie_targets).await?;
            if language == JortLanguage::Ar {
                repo.set_texte_language(uid, edition.language)
                    .await
                    .map_err(|e| anyhow!("set_texte_language {uid}: {e}"))?;
            }
        }
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: JOURNAL.to_string(),
            nature: Some(act.nature.nature().to_string()),
            nor: None,
            title: title.clone(),
            date_texte: day(Some(&act.day)),
            date_publi: published,
            url: issue.pdf_url.clone(),
            body: None,
        };
        repo.upsert_publications(edition, std::slice::from_ref(&publication))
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
        repo.upsert_publication_facts(edition, std::slice::from_ref(&facts))
            .await
            .map_err(|e| anyhow!("upsert_publication_facts {uid}: {e}"))?;
        repo.place_publications(
            edition,
            &[IssuePlacement {
                text_uid: uid.clone(),
                issue_uid: issue_uid.clone(),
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

    fn act(nature: JortNature, number: Option<&str>, day: &str, title: &str) -> JortAct {
        JortAct {
            nature,
            number: number.map(str::to_string),
            day: day.to_string(),
            title: title.to_string(),
            text: String::new(),
        }
    }

    #[test]
    fn a_law_enacting_a_code_publishes_the_code_and_a_general_arrete_is_a_text() {
        let held = HashMap::new();
        let code = act(
            JortNature::Loi,
            Some("68-23"),
            "1968-07-24",
            "Loi n° 68-23 du 24 juillet 1968, portant refonte du code de procédure pénale.",
        );
        assert_eq!(
            plan(&code, &held, JortLanguage::Fr),
            (
                "TN/CODE-PROCEDURE-PENALE".to_string(),
                Write::Publication(Held::Twin)
            )
        );
        let pensions = act(
            JortNature::Loi,
            Some("85-12"),
            "1985-03-05",
            "Loi N° 85-12 du 5 mars 1985, portant régime des pensions civiles et militaires de retraite",
        );
        assert_eq!(
            plan(&pensions, &held, JortLanguage::Fr),
            ("TN/LOI-85-12".to_string(), Write::Text)
        );
        let tarifs = act(
            JortNature::Arrete,
            None,
            "1993-01-25",
            "Arrêté des ministres des finances et de la santé publique du 25 janvier 1993, fixant les tarifs des consultations",
        );
        let (uid, write) = plan(&tarifs, &held, JortLanguage::Fr);
        assert!(uid.starts_with("TN/ARRETE-1993-01-25-"), "{uid}");
        assert_eq!(write, Write::Text);
    }

    #[test]
    fn a_nomination_a_concours_and_an_expropriation_write_their_publication_alone() {
        let held = HashMap::new();
        for (nature, number, title) in [
            (
                JortNature::Decret,
                Some("85-315"),
                "Décret N° 85-315 du 28 février 1985, portant nomination de Conseillers des Services Publics",
            ),
            (
                JortNature::Arrete,
                None,
                "Arrêté du ministre de la culture du 25 janvier 1993, portant ouverture d'un concours interne",
            ),
            (
                JortNature::Decret,
                Some("74-748"),
                "Décret N° 74-748 du 23 juillet 1974, portant expropriation pour cause d'utilité publique des parcelles",
            ),
        ] {
            let decree = act(nature, number, "1985-02-28", title);
            assert_eq!(plan(&decree, &held, JortLanguage::Fr).1, Write::Publication(Held::Individual));
        }
    }

    #[test]
    fn an_arabic_decree_that_amends_is_a_text_and_a_delegation_of_signature_is_not() {
        let held = HashMap::new();
        let amends = act(
            JortNature::Decret,
            Some("2019-212"),
            "2019-03-05",
            "أمر حكومي عدد 212 لسنة 2019 مؤرخ في 5 مارس 2019 يتعلق بتنقيح الأمر عدد 1649 لسنة 1999",
        );
        assert_eq!(
            plan(&amends, &held, JortLanguage::Ar),
            ("TN/DECRET-2019-212".to_string(), Write::Text)
        );
        let rules = act(
            JortNature::Arrete,
            None,
            "2019-03-05",
            "قرار من وزير المالية مؤرخ في 5 مارس 2019 يتعلق بضبط المعلومات التي تقدمها مصالح الجباية",
        );
        assert_eq!(plan(&rules, &held, JortLanguage::Ar).1, Write::Text);
        for title in [
            "قرار من وزير التربية مؤرخ في 16 جوان 2011 يتعلق بتفويض حق الإمضاء.",
            "قرار من وزير الشؤون الاجتماعية مؤرخ في 5 مارس 2019 يتعلق بفتح مناظرة داخلية بالملفات",
        ] {
            let arrete = act(JortNature::Arrete, None, "2011-06-16", title);
            assert_eq!(
                plan(&arrete, &held, JortLanguage::Ar).1,
                Write::Publication(Held::Individual)
            );
        }
    }
}
