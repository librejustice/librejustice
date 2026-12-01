//! The Journal officiel of Mali's and Mauritania's SGG sites, each issue's file in the bucket, read
//! from its text layer or by the OCR, cut into acts: each a publication, and a text when new.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_parse::{JoSggIssue, JoSite, JorsAct, JorsNature};
use lj_sources::jo_sgg::JoSggClient;
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationRow,
};
use regex::Regex;
use serde_json::{json, Value};

use super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const EDITION: Edition = Edition {
    language: "fr",
    status: "authentic",
};
/// A scan's page carries 1 to 3 characters of text layer; a typeset page, 1,400 to 3,900.
const LAYER_PAGE_CHARS: usize = 200;
/// Issues read at once: their files come one at a time through the site's pace, and the OCR
/// shares their pages among the pool's accounts.
const IN_FLIGHT: usize = 12;

/// The countries whose Secrétariat général du gouvernement serves its journal on this CMS.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum JoSggCountry {
    Ml,
    Mr,
}

impl JoSggCountry {
    pub fn site(self) -> &'static JoSite {
        match self {
            Self::Ml => &lj_parse::JO_ML,
            Self::Mr => &lj_parse::JO_MR,
        }
    }
}

pub struct JoSggArgs {
    pub site: &'static JoSite,
    /// Every listing page, back to 1960, rather than the first one.
    pub every_page: bool,
    pub years: Option<RangeInclusive<i32>>,
    /// The issues to read alone, by key (`2016-42`, `2016-10-SP`).
    pub only: Vec<String>,
    /// Cuts again the issues the base holds.
    pub recut: bool,
    /// Issues cut at most.
    pub limit: Option<usize>,
    /// Pages the OCR reads at most; a scan it has not read is left for a later run.
    pub pages: usize,
    pub ocr_tenant: String,
    pub dry_run: bool,
    pub report: Option<PathBuf>,
}

/// Why an act gets its publication and no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// The base holds a text under its uid.
    InBase,
    /// A text of the base carries its number, in its title or as an alias.
    Twin,
    /// A nomination, a decoration, a retirement: no rule.
    Individual,
    /// A ruling, the journal's and not a norm.
    Ruling,
    /// Printed again in another issue of the run, whose cut holds as many articles or more.
    Reprint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Write {
    Text,
    Publication(Held),
}

/// The natures a number is told apart within: a law and a décret may share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Law,
    Ordinance,
    Decree,
    Order,
}

impl Kind {
    fn of(nature: JorsNature) -> Option<Self> {
        match nature {
            JorsNature::Loi | JorsNature::LoiOrganique | JorsNature::LoiConstitutionnelle => {
                Some(Self::Law)
            }
            JorsNature::Ordonnance => Some(Self::Ordinance),
            JorsNature::Decret => Some(Self::Decree),
            JorsNature::Arrete => Some(Self::Order),
            JorsNature::Decision => None,
        }
    }
}

/// The number an act is keyed by: what precedes its issuer's initials, `05-486` of
/// `05-486/P-RM`, `97-1585` of `97/1585/MESSRS-SG`, its year before it when it gives none,
/// `1968-195` of `195/PG-RM`.
fn number(act: &JorsAct, issue_year: i32) -> String {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let printed = printed(act);
    let parts: Vec<&str> = printed.split('/').collect();
    let n = match parts.as_slice() {
        [year, n, ..] if year.len() <= 4 && digits(year) && digits(n) => format!("{year}-{n}"),
        _ => parts[0].trim_end_matches(['-', '.']).replace('.', "-"),
    };
    match n.contains('-') {
        true => n,
        false => {
            let year = act
                .day
                .as_deref()
                .map_or(issue_year.to_string(), |d| d[..4].to_string());
            format!("{year}-{n}")
        }
    }
}

/// The number as the printer meant it: an `l` after a digit reads `1`, `20l7-2536`, and the
/// slash before the issuer dropped in `2018-0712P-RM` or dashed in `09-1067-MEF-SG` is put back.
fn printed(act: &JorsAct) -> String {
    static GLUED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(\d+(?:[-.]\d+)*)-?([A-Za-z][A-Za-z.-]*)$").expect("regex"));
    let mut out = String::with_capacity(act.number.len());
    for c in act.number.chars() {
        let after_digit = out.ends_with(|p: char| p.is_ascii_digit());
        out.push(if after_digit && matches!(c, 'l' | 'I') {
            '1'
        } else {
            c
        });
    }
    match GLUED.captures(&out) {
        Some(c) if !matches!(c[2].to_lowercase().as_str(), "bis" | "ter") => {
            format!("{}/{}", &c[1], &c[2])
        }
        _ => out,
    }
}

/// The issuer's initials after the number, `P-RM` of `05-486/P-RM`, `MESSRS-SG` of
/// `97/1585/MESSRS-SG`, `MEF-AI` of `500/MEF/AI`.
fn issuer(act: &JorsAct) -> String {
    let printed = printed(act);
    let head = printed.split_whitespace().next().unwrap_or_default();
    let initials =
        head.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '/' | '-' | '.'));
    lj_fold::slug(initials, '-').to_uppercase()
}

/// `ML/LOI-2016-046`, `ML/DECRET-05-486`: the country, the nature, then the number as printed.
/// Each Togolese ministry numbers its own arrêtés, so a Togolese arrêté carries its issuer too,
/// `TG/ARRETE-1982-500-MEF-AI`.
pub(super) fn uid(country: &str, act: &JorsAct, issue_year: i32) -> String {
    let code = match act.nature {
        JorsNature::Loi | JorsNature::LoiOrganique | JorsNature::LoiConstitutionnelle => "LOI",
        JorsNature::Ordonnance => "ORDONNANCE",
        JorsNature::Decret => "DECRET",
        JorsNature::Arrete => "ARRETE",
        JorsNature::Decision => "DECISION",
    };
    let key = lj_parse::journal_number_key(&number(act, issue_year));
    match (country, act.nature, issuer(act)) {
        ("TG", JorsNature::Arrete, issuer) if !issuer.is_empty() => {
            format!("{country}/{code}-{key}-{issuer}")
        }
        _ => format!("{country}/{code}-{key}"),
    }
}

/// The articles and the issue's day of each text a run writes: a text printed again in another
/// issue is written again from a cut that holds more articles, or as many from an earlier issue.
#[derive(Default)]
pub(super) struct Cuts(HashMap<String, (usize, String)>);

impl Cuts {
    /// What an act planned as a text writes, given the cut of its uid the run wrote before.
    pub(super) fn write(&mut self, uid: &str, articles: usize, issue_day: &str) -> Write {
        let fuller = match self.0.get(uid) {
            None => true,
            Some((n, day)) => articles > *n || (articles == *n && issue_day < day.as_str()),
        };
        if !fuller {
            return Write::Publication(Held::Reprint);
        }
        self.0
            .insert(uid.to_string(), (articles, issue_day.to_string()));
        Write::Text
    }
}

/// A number's comparison key, each part without its leading zeros: `01-079` is `1-79`.
fn bare(number: &str) -> String {
    number
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| match t.trim_start_matches('0') {
            "" => "0".to_string(),
            bare => bare.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// A uid's comparison key, the numbers after its nature without their leading zeros.
fn bare_key(uid: &str) -> String {
    match uid.split_once('-') {
        Some((head, rest)) if rest.starts_with(|c: char| c.is_ascii_digit()) => {
            format!("{head}-{}", bare(rest))
        }
        _ => uid.to_string(),
    }
}

/// The act a title names by nature and number: `Code pénal (Mali), loi n°01-079`.
fn named(title: &str) -> Option<(Kind, String)> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(loi|ordonnance|d[ée]cret|arr[êe]t[ée])\b[^,;()]{0,30}?\bn\s*[°º]\s*(\d+(?:\s*[-.]\s*\d+)+)")
            .expect("regex")
    });
    let c = NAMED.captures(title)?;
    let kind = match lj_fold::fold(&c[1]).to_lowercase().as_str() {
        "loi" => Kind::Law,
        "ordonnance" => Kind::Ordinance,
        "decret" => Kind::Decree,
        _ => Kind::Order,
    };
    Some((kind, bare(&c[2])))
}

/// A décret or an arrêté of one case these journals print often, beside the nominations: a
/// pension, a roll of taxes made enforceable, a commune's budget.
static ONE_CASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bnominations\b|\bnomm[ée]e?s\b|\bd[ée]signation\b|\bcessation\b|\bapprobation\s+du\s+march[ée]|\bpermis\s+de\s+(?:recherche|prospection|exploitation)|\bautorisation\s+de\s+prospection|\bune\s+pension\b|\bpension\s+de\s+(?:r[ée]version|veuve)\b|\bavancements\s+d.[ée]chelon|\brendus?\s+ex[ée]cutoires?\b|\b[ée]tats?\s+de\s+liquidation\b|\ben\s+ce\s+qui\s+concerne\s+(?:M\.|Mr\b|Mme\b|Mlle\b|Monsieur\b|Madame\b)|\bcaisse\s+de\s+menues\s+d[ée]penses\b|\bbudget\s+(?:primitif|additionnel)\b|\bapprobation\s+du\s+budget\b")
        .expect("regex")
});

/// What the base holds already: each text by its bare key with the day it was signed, each
/// numbered act by its kind and number, and the texts this lane wrote, which it writes again.
pub(super) struct Base {
    country: &'static str,
    held: HashMap<String, Vec<(String, Option<chrono::NaiveDate>)>>,
    twins: HashMap<(Kind, String), String>,
    ours: HashSet<String>,
}

impl Base {
    async fn read(repo: &DecisionRepository<'_>, site: &JoSite) -> Result<Self> {
        Self::of(repo, site.country, site.source).await
    }

    /// What the base holds of `country`, the texts `source` wrote apart.
    pub(super) async fn of(
        repo: &DecisionRepository<'_>,
        country: &'static str,
        source: &str,
    ) -> Result<Self> {
        let texts = repo.country_texts(country).await?;
        let title: HashMap<&str, &str> = texts
            .iter()
            .map(|t| (t.text_uid.as_str(), t.title.as_str()))
            .collect();
        let mut numbers: Vec<(String, String)> =
            repo.number_aliases(&format!("{country}/")).await?;
        for t in &texts {
            numbers.extend(
                lj_norm::text_aliases::of(&t.text_uid)
                    .into_iter()
                    .filter(|a| a.kind == lj_norm::text_aliases::TextAliasKind::Number)
                    .map(|a| (t.text_uid.clone(), a.value)),
            );
        }
        let mut claims: BTreeMap<(Kind, String), BTreeSet<String>> = BTreeMap::new();
        for t in &texts {
            if let Some(k) = named(&t.title) {
                claims.entry(k).or_default().insert(t.text_uid.clone());
            }
        }
        for (uid, value) in numbers {
            let kind = title
                .get(uid.as_str())
                .and_then(|t| named(t))
                .map_or(Kind::Law, |(k, _)| k);
            claims.entry((kind, bare(&value))).or_default().insert(uid);
        }
        let twins = claims
            .into_iter()
            .filter_map(|(k, uids)| match uids.len() {
                1 => uids.into_iter().next().map(|u| (k, u)),
                _ => {
                    tracing::warn!(number = ?k, uids = ?uids, "jo-sgg: texts sharing a number, none twinned");
                    None
                }
            })
            .collect();
        let mut held: HashMap<String, Vec<(String, Option<chrono::NaiveDate>)>> = HashMap::new();
        for t in &texts {
            held.entry(bare_key(&t.text_uid))
                .or_default()
                .push((t.text_uid.clone(), t.signed));
        }
        Ok(Self {
            country,
            held,
            twins,
            ours: repo.texts_of_source(country, source).await?,
        })
    }

    /// What the act writes, and under which uid. A text it writes is held from then on, so the
    /// same act printed later with its number spelled otherwise, `0155` for `155`, finds it.
    pub(super) fn plan(&mut self, act: &JorsAct, issue_year: i32) -> (String, Write) {
        let uid = uid(self.country, act, issue_year);
        if act.nature == JorsNature::Decision {
            return (uid, Write::Publication(Held::Ruling));
        }
        let twin = Kind::of(act.nature)
            .and_then(|k| self.twins.get(&(k, bare(&number(act, issue_year)))))
            .filter(|t| !self.ours.contains(*t));
        if let Some(twin) = twin {
            return (twin.clone(), Write::Publication(Held::Twin));
        }
        let signed = day(act.day.as_deref());
        if let Some(existing) = self.same_act(&uid, signed) {
            return match self.ours.contains(&existing) {
                true => (existing, Write::Text),
                false => (existing, Write::Publication(Held::InBase)),
            };
        }
        if matches!(act.nature, JorsNature::Decret | JorsNature::Arrete)
            && (lj_parse::ejo_individual(&act.title) || ONE_CASE.is_match(&act.title))
        {
            return (uid, Write::Publication(Held::Individual));
        }
        self.held
            .entry(bare_key(&uid))
            .or_default()
            .push((uid.clone(), signed));
        self.ours.insert(uid.clone());
        (uid, Write::Text)
    }

    /// The held text `uid` names: its own, else one of its bare key signed the same day, else
    /// the only one when a day is missing. A text of its bare key signed another day is another
    /// act, as `N° 1 CMLN` and `N° 01 PG-RM` of one year, two series.
    fn same_act(&self, uid: &str, signed: Option<chrono::NaiveDate>) -> Option<String> {
        let held = self.held.get(&bare_key(uid))?;
        held.iter()
            .find(|(u, _)| u == uid)
            .or_else(|| held.iter().find(|(_, d)| d.is_some() && *d == signed))
            .or_else(|| match held.as_slice() {
                [only] if only.1.is_none() || signed.is_none() => Some(only),
                _ => None,
            })
            .map(|(u, _)| u.clone())
    }
}

pub(super) fn day(d: Option<&str>) -> Option<chrono::NaiveDate> {
    d.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

fn issue_title(site: &JoSite, issue: &JoSggIssue) -> String {
    let special = match issue.special {
        true => " spécial",
        false => "",
    };
    let on =
        day(Some(&issue.day)).map_or(String::new(), |d| format!(" du {}", d.format("%d/%m/%Y")));
    format!(
        "Journal officiel de la {} n° {}{special}{on}",
        site.state, issue.number
    )
}

pub(super) fn articles(act: &JorsAct) -> Vec<CorpusArticle> {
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

/// How an issue's text was read.
#[derive(Debug, Clone, Copy)]
enum Read {
    Layer,
    Ocr,
    Kept,
}

/// The pages a typeset issue's text layer gives, `None` for a scan, a quarter of whose pages or
/// more carry next to no text or a picture of the page.
fn layer(pdf: &[u8]) -> Result<Option<Vec<String>>> {
    let scanned = lj_parse::pdf_pages::scanned_pages(&lj_sources::pdf::pdfimages_list(pdf)?);
    let pages = lj_parse::jo_sgg_layer(&lj_sources::pdf::pdftotext_bbox_extract(pdf)?);
    let typeset = (1..)
        .zip(&pages)
        .filter(|(n, p)| {
            !scanned.contains(n)
                && p.chars().filter(|c| !c.is_whitespace()).count() >= LAYER_PAGE_CHARS
        })
        .count();
    Ok((!pages.is_empty() && typeset * 4 >= pages.len() * 3).then_some(pages))
}

/// An issue's text: Mistral's answer the bucket keeps, else its text layer, else the OCR's, its
/// file put in the bucket at its first read. `None` when the site or the OCR gives none.
async fn text(
    site: &JoSite,
    client: &JoSggClient,
    ocr: Option<&Ocr>,
    bucket: &Bucket,
    issue: &JoSggIssue,
) -> Result<Option<(String, Read, usize)>> {
    let file = key::jo_sgg(site.source, issue.path.trim_start_matches("JO/"));
    let answer = key::ocr(&file);
    if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
        return Ok(Some((ocr::text(&pages), Read::Kept, 0)));
    }
    let pdf = match bucket.get(&file).await? {
        Some(bytes) => bytes.to_vec(),
        None => {
            let Some(pdf) = client.pdf(issue).await? else {
                return Ok(None);
            };
            bucket.put(&file, pdf.clone()).await?;
            pdf
        }
    };
    let bytes = pdf.clone();
    if let Some(pages) = tokio::task::spawn_blocking(move || layer(&bytes))
        .await
        .map_err(|e| anyhow!("text layer task: {e}"))??
    {
        return Ok(Some((pages.join("\n\n"), Read::Layer, 0)));
    }
    let Some(ocr) = ocr else {
        return Ok(None);
    };
    let reading = ocr
        .document_kept(
            bucket,
            &answer,
            &pdf,
            &format!("{}-{}", site.source, issue.key()),
        )
        .await?;
    Ok(Some((reading.text(), Read::Ocr, reading.pages.len())))
}

/// Each issue's uid: its key, or for a second file the listing numbers alike, its key and its
/// file's name.
fn issue_uids(site: &JoSite, issues: &[JoSggIssue]) -> HashMap<String, String> {
    let mut sorted: Vec<&JoSggIssue> = issues.iter().collect();
    sorted.sort_by(|x, y| (&x.day, &x.path).cmp(&(&y.day, &y.path)));
    let mut taken = HashSet::new();
    let mut out = HashMap::new();
    for issue in sorted {
        let mut k = issue.key();
        if !taken.insert(k.clone()) {
            let tail = issue
                .stem()
                .split_once(&format!("-jo-{}-", issue.number))
                .map_or(issue.stem(), |(_, tail)| tail);
            k = format!("{k}-{}", lj_parse::journal_number_key(tail));
            taken.insert(k.clone());
        }
        out.insert(issue.path.clone(), format!("{}/{k}", site.journal));
    }
    out
}

pub async fn sync_jo_sgg(a: JoSggArgs) -> Result<()> {
    let site = a.site;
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
    let client = JoSggClient::new(&settings.egress_proxy, site)?;
    let listed = client.issues(a.every_page).await?;
    let uids = issue_uids(site, &listed);
    let held_issues = repo
        .journal_issue_uids(site.journal, EDITION.language)
        .await?;
    let only: HashSet<String> = a.only.iter().map(|k| k.to_uppercase()).collect();
    let mut issues: Vec<&JoSggIssue> = listed
        .iter()
        .filter(|i| a.years.as_ref().is_none_or(|y| y.contains(&i.year())))
        .filter(|i| only.is_empty() || only.contains(&i.key()))
        .collect();
    issues.sort_by(|x, y| (&y.day, &y.path).cmp(&(&x.day, &x.path)));
    let held = |i: &&JoSggIssue| held_issues.contains(&uids[&i.path]);
    match (a.recut || !only.is_empty(), a.every_page) {
        (true, _) => {}
        (false, true) => issues.retain(|i| !held(i)),
        // The daily run reads what is newer than the newest issue held; the stock run catches up
        // on the issues it left, an unread scan, a file the site served late.
        (false, false) => issues.truncate(issues.iter().position(held).unwrap_or(issues.len())),
    }
    if let Some(limit) = a.limit {
        issues.truncate(limit);
    }
    let mut base = Base::read(&repo, site).await?;
    let mut report = match &a.report {
        Some(path) => Some(std::io::BufWriter::new(std::fs::File::create(path)?)),
        None => None,
    };
    let read_on = chrono::Utc::now().date_naive();
    let mut publie_targets = HashSet::new();
    let (mut ocr_pages, mut cut, mut unread, mut acts_cut) = (0usize, 0usize, 0usize, 0usize);
    let mut tally: HashMap<String, usize> = HashMap::new();
    let mut reads: HashMap<String, usize> = HashMap::new();
    let mut issuers: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut cuts = Cuts::default();
    let launched = AtomicUsize::new(0);
    let mut texts = futures::stream::iter(issues.iter().copied())
        .map(|issue| {
            let within = ocr
                .as_ref()
                .filter(|o| launched.load(Ordering::Relaxed) < a.pages && !o.spent());
            let (client, bucket, launched) = (&client, &bucket, &launched);
            async move {
                let got = text(site, client, within, bucket, issue).await;
                if let Ok(Some((_, _, pages))) = &got {
                    launched.fetch_add(*pages, Ordering::Relaxed);
                }
                (issue, got)
            }
        })
        .buffered(IN_FLIGHT);
    while let Some((issue, got)) = texts.next().await {
        let (md, read, pages) = match got {
            Ok(Some(got)) => got,
            Ok(None) => {
                unread += 1;
                continue;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::spent) => {
                tracing::warn!(issue = issue.key(), error = %e, "jo-sgg: every Vibe key refused, stopping");
                break;
            }
            Err(e) if ocr.as_ref().is_some_and(Ocr::refused) => {
                tracing::warn!(issue = issue.key(), error = %e, "jo-sgg: a Vibe key refused, the issue left for a later run");
                unread += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        if let (Some(ocr), true) = (&ocr, pages > 0) {
            ocr.park_spent(&repo).await?;
        }
        ocr_pages += pages;
        cut += 1;
        *reads.entry(format!("{read:?}")).or_default() += 1;
        let issue_uid = &uids[&issue.path];
        let acts = lj_parse::jors_acts(&md);
        acts_cut += acts.len();
        let planned: Vec<(String, Write, &JorsAct)> = acts
            .iter()
            .map(|act| match base.plan(act, issue.year()) {
                (uid, Write::Text) => {
                    let write = cuts.write(&uid, articles(act).len(), &issue.day);
                    (uid, write, act)
                }
                (uid, write) => (uid, write, act),
            })
            .collect();
        for (uid, write, act) in &planned {
            *tally.entry(format!("{write:?}")).or_default() += 1;
            issuers
                .entry(self::uid(site.country, act, issue.year()))
                .or_default()
                .insert(issuer(act));
            if let Some(r) = report.as_mut() {
                writeln!(
                    r,
                    "{issue_uid}\t{}\t{read:?}\t{}\t{}\t{}\t{uid}\t{write:?}\t{}\t{}",
                    issue.day,
                    act.nature.nature(),
                    act.number,
                    act.day.as_deref().unwrap_or(""),
                    articles(act).len(),
                    act.title.replace(['\t', '\n'], " ")
                )?;
            }
        }
        if !a.dry_run {
            write_issue(
                &repo,
                site,
                issue,
                issue_uid,
                &planned,
                read_on,
                &mut publie_targets,
            )
            .await?;
        }
        tracing::info!(
            issue = issue_uid,
            day = issue.day,
            read = ?read,
            pages,
            acts = acts.len(),
            "jo-sgg: issue cut"
        );
    }
    if let Some(ocr) = &ocr {
        ocr.park_spent(&repo).await?;
    }
    if let Some(mut r) = report {
        r.flush()?;
    }
    let shared: Vec<(&String, &BTreeSet<String>)> =
        issuers.iter().filter(|(_, i)| i.len() > 1).collect();
    tracing::info!(
        listed = listed.len(),
        held = held_issues.len(),
        queued = issues.len(),
        cut,
        unread,
        ocr_pages,
        acts = acts_cut,
        reads = ?reads,
        plans = ?tally,
        shared_numbers = shared.len(),
        dry_run = a.dry_run,
        "jo-sgg: run done"
    );
    if a.every_page && !a.recut && only.is_empty() && cut > 0 {
        tracing::warn!(
            cut,
            acts = acts_cut,
            "jo-sgg: the stock run cut issues the daily runs left"
        );
    }
    for (uid, issuers) in shared.iter().take(50) {
        tracing::info!(uid, issuers = ?issuers, "jo-sgg: a number several issuers print");
    }
    Ok(())
}

async fn write_issue(
    repo: &DecisionRepository<'_>,
    site: &JoSite,
    issue: &JoSggIssue,
    issue_uid: &str,
    planned: &[(String, Write, &JorsAct)],
    read_on: chrono::NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<()> {
    let toc: Vec<Value> = planned
        .iter()
        .map(|(uid, _, act)| json!({"text_uid": uid, "title": act.title}))
        .collect();
    let number = issue_uid.trim_start_matches(&format!("{}/", site.journal));
    let row = JournalIssueRow {
        issue_uid: issue_uid.to_string(),
        journal_code: site.journal.to_string(),
        num: Some(number.to_string()),
        date_publi: day(Some(&issue.day)),
        eli: Some(issue.url(site)),
        title: issue_title(site, issue),
        toc: json!(toc),
    };
    repo.upsert_journal_issues(EDITION, std::slice::from_ref(&row))
        .await
        .map_err(|e| anyhow!("upsert_journal_issues {issue_uid}: {e}"))?;
    let mut placed = HashSet::new();
    for (rank, (uid, write, act)) in planned.iter().enumerate() {
        let title = act
            .title
            .replace('*', "")
            .trim_end_matches(['.', ' '])
            .to_string();
        if *write == Write::Text {
            let doc = CorpusDoc {
                text_uid: uid.clone(),
                source: site.source.to_string(),
                jurisdiction: site.country.to_string(),
                title: title.clone(),
                title_key: None,
                nature: act.nature.nature().to_string(),
                translation: "officiel".to_string(),
                source_url: Some(issue.url(site)),
                source_asof: None,
                source_upstream_url: Some(issue.url(site)),
                date_texte: act.day.clone(),
                effect_date: Some(issue.day.clone()),
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles: articles(act),
                links: Vec::new(),
            };
            load_doc(repo, &doc, read_on, site.source, publie_targets).await?;
        }
        if !placed.insert(uid.clone()) {
            continue;
        }
        let publication = PublicationRow {
            text_uid: uid.clone(),
            journal_code: site.journal.to_string(),
            nature: Some(act.nature.nature().to_string()),
            nor: None,
            title: title.clone(),
            date_texte: day(act.day.as_deref()),
            date_publi: day(Some(&issue.day)),
            url: issue.url(site),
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

    fn base(texts: &[(&str, &str)], aliases: &[(&str, &str)]) -> Base {
        let title: HashMap<&str, &str> = texts.iter().copied().collect();
        let mut twins = HashMap::new();
        for (uid, t) in texts {
            if let Some(k) = named(t) {
                twins.insert(k, uid.to_string());
            }
        }
        for (uid, value) in aliases {
            let kind = named(title[uid]).map_or(Kind::Law, |(k, _)| k);
            twins.insert((kind, bare(value)), uid.to_string());
        }
        let mut held: HashMap<String, Vec<(String, Option<chrono::NaiveDate>)>> = HashMap::new();
        for (u, _) in texts {
            held.entry(bare_key(u))
                .or_default()
                .push((u.to_string(), None));
        }
        Base {
            country: "ML",
            held,
            twins,
            ours: HashSet::new(),
        }
    }

    #[test]
    fn a_number_spelled_otherwise_is_the_same_act_only_when_signed_the_same_day() {
        let mut held = base(&[], &[]);
        let decree =
            |number: &str, day: &str, title: &str| act(JorsNature::Decret, number, day, title);
        let first = decree(
            "89-0155/P-RM",
            "1989-05-16",
            "Décret N°89-0155/P-RM fixant les indemnités de responsabilité",
        );
        let again = decree(
            "89-155/P-RM",
            "1989-05-16",
            "Décret N°89-155/P-RM fixant les indemnités de responsabilité",
        );
        assert_eq!(
            held.plan(&first, 1989),
            ("ML/DECRET-89-0155".to_string(), Write::Text)
        );
        assert_eq!(
            held.plan(&again, 1989),
            ("ML/DECRET-89-0155".to_string(), Write::Text)
        );
        let cmln = decree(
            "1",
            "1977-01-04",
            "N° 1 CMLN. DECRET portant création de l'OMVS amendée",
        );
        let pgrm = decree(
            "01",
            "1977-01-24",
            "N° 01 P/CMLN. DECRET portant promulgation de l'ordonnance n° 77-9/CMLN",
        );
        assert_eq!(held.plan(&cmln, 1977).0, "ML/DECRET-1977-1");
        assert_eq!(held.plan(&pgrm, 1977).0, "ML/DECRET-1977-01");
    }

    #[test]
    fn a_togolese_arrete_is_keyed_by_its_issuer_too() {
        let arrete = |number: &str, day: &str| {
            act(
                JorsNature::Arrete,
                number,
                day,
                &format!("Arrêté n° {number}"),
            )
        };
        assert_eq!(
            uid("TG", &arrete("500/MEF/AI", "1982-06-02"), 1982),
            "TG/ARRETE-1982-500-MEF-AI"
        );
        assert_eq!(
            uid("TG", &arrete("500/MTFP/EC", "1982-06-10"), 1982),
            "TG/ARRETE-1982-500-MTFP-EC"
        );
        assert_eq!(
            uid("TG", &arrete("4-D-PR-MDN", "1979-01-22"), 1979),
            "TG/ARRETE-1979-4-D-PR-MDN"
        );
        assert_eq!(
            uid(
                "TG",
                &arrete("4/INT-SG-DSTCL du 28/01/1982", "1982-01-28"),
                1982
            ),
            "TG/ARRETE-1982-4-INT-SG-DSTCL"
        );
        assert_eq!(
            uid("TG", &arrete("6", "1983-06-09"), 1983),
            "TG/ARRETE-1983-6"
        );
        let decret = act(JorsNature::Decret, "82-50", "1982-03-15", "Décret n° 82-50");
        assert_eq!(uid("TG", &decret, 1982), "TG/DECRET-82-50");
        assert_eq!(
            uid("ML", &arrete("2012-0482/MEALN-SG", "2012-03-01"), 2012),
            "ML/ARRETE-2012-0482"
        );
    }

    #[test]
    fn a_text_printed_again_is_written_from_its_fullest_cut_the_earliest_among_equals() {
        let mut cuts = Cuts::default();
        let reprint = Write::Publication(Held::Reprint);
        assert_eq!(
            cuts.write("TG/ORDONNANCE-80-16", 727, "1980-01-31"),
            Write::Text
        );
        assert_eq!(cuts.write("TG/ORDONNANCE-80-16", 1, "1980-01-31"), reprint);
        assert_eq!(cuts.write("ML/LOI-2021-069", 93, "2024-06-01"), Write::Text);
        assert_eq!(cuts.write("ML/LOI-2021-069", 36, "2021-12-01"), reprint);
        assert_eq!(cuts.write("ML/LOI-2021-069", 93, "2022-08-01"), Write::Text);
        assert_eq!(cuts.write("ML/LOI-2021-069", 93, "2023-05-01"), reprint);
    }

    #[test]
    fn an_act_is_keyed_by_its_number_before_the_issuer_and_dated_when_it_gives_no_year() {
        let lo = act(
            JorsNature::Loi,
            "2016-046",
            "2016-09-23",
            "LOI N°2016-046/ DU 23 SEPTEMBRE 2016 PORTANT LOI ORGANIQUE",
        );
        assert_eq!(uid("ML", &lo, 2016), "ML/LOI-2016-046");
        let decret = act(
            JorsNature::Decret,
            "05-486/P-RM",
            "2005-11-07",
            "DECRET N°05-486/P-RM DU 7 NOVEMBRE 2005",
        );
        assert_eq!(uid("ML", &decret, 2005), "ML/DECRET-05-486");
        assert_eq!(issuer(&decret), "P-RM");
        let old = act(
            JorsNature::Decret,
            "195/PG-RM",
            "1968-10-10",
            "DECRET N°195/PG-RM DU 10 OCTOBRE 1968",
        );
        assert_eq!(uid("ML", &old, 1968), "ML/DECRET-1968-195");
        let slashed = act(
            JorsNature::Arrete,
            "97/1585/MESSRS-SG",
            "1997-10-07",
            "Arrêté N°97/1585/MESSRS-SG Portant nomination",
        );
        assert_eq!(uid("ML", &slashed, 1997), "ML/ARRETE-97-1585");
        assert_eq!(issuer(&slashed), "MESSRS-SG");
        let dotted = act(
            JorsNature::Decret,
            "62.135",
            "1962-07-12",
            "Décret n° 62.135 du 12 juillet 1962 portant statut",
        );
        assert_eq!(uid("MR", &dotted, 1962), "MR/DECRET-62-135");
        let glued = act(
            JorsNature::Decret,
            "2018-0712P-RM",
            "2018-08-30",
            "DECRET N°2018-0712P-RM DU 30 AOUT 2018",
        );
        assert_eq!(uid("ML", &glued, 2018), "ML/DECRET-2018-0712");
        assert_eq!(issuer(&glued), "P-RM");
        let ell = act(
            JorsNature::Arrete,
            "20l7-2536/MESRS-SG",
            "2017-08-03",
            "ARRETE N°20l7-2536/MESRS-SG DU 3 AOUT 2017",
        );
        assert_eq!(uid("ML", &ell, 2017), "ML/ARRETE-2017-2536");
        let dotted_issuer = act(
            JorsNature::Loi,
            "2025-030P.R",
            "2025-07-10",
            "Loi n°2025-030P.R du 10 juillet 2025",
        );
        assert_eq!(uid("MR", &dotted_issuer, 2025), "MR/LOI-2025-030");
        let dashed_issuer = act(
            JorsNature::Arrete,
            "09-1067-MEF-SG",
            "2009-05-11",
            "ARRETE N°09-1067-MEF-SG DU 11 MAI 2009",
        );
        assert_eq!(uid("ML", &dashed_issuer, 2009), "ML/ARRETE-09-1067");
        assert_eq!(issuer(&dashed_issuer), "MEF-SG");
        let bis = act(
            JorsNature::Decret,
            "2025-0889bis",
            "2025-12-24",
            "DECRET N°2025-0889bis",
        );
        assert_eq!(uid("ML", &bis, 2025), "ML/DECRET-2025-0889BIS");
        let lettered = act(
            JorsNature::Decret,
            "136-D-83",
            "1983-11-13",
            "DÉCRET n° 136-D-83 du 13 novembre 1983",
        );
        assert_eq!(uid("MR", &lettered, 1983), "MR/DECRET-136-D-83");
        assert_eq!(
            named("Code de la nationalité (Mauritanie), loi n° 61.112"),
            Some((Kind::Law, "61-112".to_string()))
        );
    }

    #[test]
    fn an_act_a_curated_text_carries_writes_its_publication_under_that_text() {
        let mut held = base(
            &[
                ("ML/CODE-PENAL", "Code pénal (Mali)"),
                (
                    "ML/CODE-PROCEDURE-CIVILE-COMMERCIALE-SOCIALE",
                    "Code de procédure civile, commerciale et sociale (Mali), décret n°99-254 du 15 septembre 1999",
                ),
            ],
            &[
                ("ML/CODE-PENAL", "01-079"),
                ("ML/CODE-PROCEDURE-CIVILE-COMMERCIALE-SOCIALE", "99-254"),
            ],
        );
        let code = act(
            JorsNature::Loi,
            "01-79",
            "2001-08-20",
            "LOI N°01-79 DU 20 AOUT 2001 PORTANT CODE PENAL",
        );
        assert_eq!(
            held.plan(&code, 2001),
            ("ML/CODE-PENAL".to_string(), Write::Publication(Held::Twin))
        );
        let same_number = act(
            JorsNature::Decret,
            "01-079/P-RM",
            "2001-02-15",
            "DECRET N°01-079/P-RM DU 15 FEVRIER 2001 FIXANT LES TARIFS",
        );
        assert_eq!(
            held.plan(&same_number, 2001),
            ("ML/DECRET-01-079".to_string(), Write::Text)
        );
        let cpc = act(
            JorsNature::Decret,
            "99-254/P-RM",
            "1999-09-15",
            "DECRET N°99-254/P-RM DU 15 SEPTEMBRE 1999 PORTANT CODE DE PROCEDURE CIVILE",
        );
        assert_eq!(
            held.plan(&cpc, 1999).0,
            "ML/CODE-PROCEDURE-CIVILE-COMMERCIALE-SOCIALE"
        );
    }

    #[test]
    fn a_nomination_decree_writes_no_text_and_a_law_on_retirement_does() {
        let mut held = base(&[], &[]);
        let nomination = act(
            JorsNature::Decret,
            "2016-0722/P-RM",
            "2016-09-16",
            "DECRET N°2016-0722/P-RM DU 16 SEPTEMBRE 2016 PORTANT NOMINATION D'UN SOUS-CHEF D'ETAT-MAJOR",
        );
        assert_eq!(
            held.plan(&nomination, 2016),
            (
                "ML/DECRET-2016-0722".to_string(),
                Write::Publication(Held::Individual)
            )
        );
        let pensions = act(
            JorsNature::Loi,
            "2018-012",
            "2018-03-01",
            "LOI N°2018-012 DU 1ER MARS 2018 PORTANT REGIME DES PENSIONS DE RETRAITE",
        );
        assert_eq!(
            held.plan(&pensions, 2018),
            ("ML/LOI-2018-012".to_string(), Write::Text)
        );
    }
}
