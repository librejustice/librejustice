//! New Caledonia's codes, lois du pays, délibérations and arrêtés on Leginova, each consolidation read a state.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, bail, Result};
use chrono::{Datelike, NaiveDate, Utc};
use lj_norm::text_aliases::TextAlias;
use lj_parse::{ConsolidatedArticle, JoncRef, LeginovaArticle, LeginovaChange, LeginovaDocument};
use lj_sources::leginova;
use lj_sources::site_pages::SitePages;
use lj_store::repository::{DecisionRepository, Edition, PublicationRow};
use regex::Regex;
use serde_json::{json, Value};

use super::super::legal_corpus::{load_docs, run_corpus_finishers, CorpusDoc, CorpusLink};
use super::article_versions;
use super::publications::first_per_text;
use super::refresh::{self, Page};
use crate::config::Settings;

pub(super) const SOURCE: &str = "leginova";
const JONC: Edition = Edition {
    language: "fr",
    status: "authentic",
};
const LISTING_HOURS: u64 = 20;
/// The articles a batch of texts written in one transaction reaches before it is written.
const BATCH_ARTICLES: usize = 2_000;
/// The issuer of the State's acts, which are LEGI's.
const STATE: &str = "etat";
/// Codes curated before the lane: they move to it after the address freeze.
const CURATED: [&str; 2] = ["FR-NC/CODE-IMPOTS", "FR-NC/CODE-TRAVAIL"];
/// A version kept with no day in force.
const UNDATED: &str = "undated";
/// The issuers whose bare numbers name their acts: the Congress, the territorial assembly before it.
const BARE: [&str; 2] = ["cnc", "at"];

static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:(?:la|le|l['’])\s*)?(?i:(arrêté|délibération|lois? du pays|décision))\s+(?:n\s*°\s*(\S+)\s+)?(?:du|des)\s+(?:\d{1,2}(?:er)?(?:\s*\p{L}+)?\s*(?:et|,)\s*)*(\d{1,2}(?:er)?\s*\p{L}+\s+\d{4})")
        .expect("regex")
});
static STATE_ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:(?:la|le|l['’])\s*)?(?i:(loi organique|loi|ordonnance|décret))\s+n\s*°\s*(\S+)\s+du\s+(\d{1,2}(?:er)?\s*\p{L}+\s+\d{4})")
        .expect("regex")
});
static CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:(?:la|le|l['’]|un)\s*)?(?i:erratum|rectificatif)").expect("regex")
});
static RULING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?i:(?:la|le|l['’])\s*)?(?i:jugement|arrêt\b|ordonnance du juge|décision\s+n\s*°\s*\S+\s+(?:QPC|DC|L)\b|décision\s+n\s*°\s*\S+\s+du\s+(?:tribunal|conseil d['’]état|cour)|décision du conseil (?:constitutionnel|d['’]état))")
        .expect("regex")
});

/// An act of New Caledonia named by its kind, number and day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Act {
    uid: String,
    nature: &'static str,
    day: NaiveDate,
}

/// `Délibération` n° `051/CP` of 2000 is `FR-NC/DELIBERATION-51-CP-2000`: the year added to a number lacking it, the issuer to a bare number outside [`BARE`].
fn act(kind: &str, number: Option<&str>, day: NaiveDate, issuer: Option<&str>) -> Option<Act> {
    let folded = lj_fold::fold(kind).to_lowercase();
    let (word, nature) = match folded.as_str() {
        "arrete" => ("ARRETE", "ARRETE"),
        "deliberation" => ("DELIBERATION", "DELIBERATION"),
        "loi du pays" | "lois du pays" => ("LP", "LOI_PAYS"),
        "decision" => ("DECISION", "DECISION"),
        _ => return None,
    };
    let year = day.year().to_string();
    let mut parts = vec![word.to_string()];
    match number {
        Some(number) => {
            let raw: Vec<String> = lj_fold::fold(number)
                .to_uppercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
            let dated = raw.contains(&year)
                || (raw.len() > 1 && raw[0] == year[2..] && number.contains('-'));
            parts.extend(raw.into_iter().map(|w| {
                match (
                    w.bytes().all(|b| b.is_ascii_digit()),
                    w.trim_start_matches('0'),
                ) {
                    (true, "") => "0".to_string(),
                    (true, digits) => digits.to_string(),
                    (false, _) => w,
                }
            }));
            let bare = !number.bytes().any(|b| b.is_ascii_alphabetic());
            if let Some(issuer) = issuer.filter(|i| bare && word != "LP" && !BARE.contains(i)) {
                parts.push(issuer.to_uppercase());
            }
            if !dated {
                parts.push(year);
            }
        }
        None => parts.push(day.to_string()),
    }
    Some(Act {
        uid: format!("FR-NC/{}", parts.join("-")),
        nature,
        day,
    })
}

fn day_fr(s: &str) -> Option<NaiveDate> {
    let d = lj_core::dates::parse_date_fr(s)?;
    NaiveDate::from_ymd_opt(d.year().into(), d.month() as u32, d.day() as u32)
}

/// `30 décembre 2020`, `1er juillet 2021`.
fn written_day(day: NaiveDate) -> String {
    let written = lj_core::titles::format_fr_date(&day.to_string());
    match written.strip_prefix("1 ") {
        Some(rest) => format!("1er {rest}"),
        None => written,
    }
}

/// What a line of a history names.
#[derive(Debug, PartialEq, Eq)]
enum Named {
    Act(Act),
    /// An act of the State, by its instrument key.
    State(String),
    /// An erratum or a rectificatif, which corrects an act rather than amends a text.
    Correction,
    /// A court's decision annulling articles.
    Ruling,
    Unnamed,
}

fn named(change: &str, title: &str) -> Named {
    let title = title.trim();
    if change.starts_with("Erratum") || change.starts_with("Rectifi") || CORRECTION.is_match(title)
    {
        return Named::Correction;
    }
    if RULING.is_match(title) {
        return Named::Ruling;
    }
    if let Some(a) = ACT
        .captures(title)
        .and_then(|c| act(&c[1], c.get(2).map(|n| n.as_str()), day_fr(&c[3])?, None))
    {
        return Named::Act(a);
    }
    STATE_ACT
        .captures(title)
        .and_then(|c| {
            let nature = lj_fold::fold(&c[1]).replace(' ', "_").to_uppercase();
            lj_extract::instrument_key::instrument_key(
                &nature,
                Some(&day_fr(&c[3])?.to_string()),
                Some(&c[2]),
            )
        })
        .map_or(Named::Unnamed, Named::State)
}

/// `Code des impôts de Nouvelle-Calédonie` is `IMPOTS`, from its slug.
fn code_key(slug: &str) -> String {
    const LEFT: [&str; 15] = [
        "code",
        "de",
        "du",
        "des",
        "la",
        "le",
        "les",
        "l",
        "d",
        "a",
        "et",
        "en",
        "entre",
        "nouvelle",
        "caledonie",
    ];
    slug.split('-')
        .filter(|w| !w.is_empty() && !LEFT.contains(w))
        .map(str::to_uppercase)
        .collect::<Vec<_>>()
        .join("-")
}

/// `deliberation-cnc-119-du-30-12-2020` is issued by `cnc`.
fn issuer(slug: &str) -> &str {
    let rest = match slug.strip_prefix("lois-du-pays-") {
        Some(rest) => rest,
        None => slug.split_once('-').map_or("", |(_, rest)| rest),
    };
    rest.split('-').next().unwrap_or_default()
}

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            String::from_utf8(zstd::decode_all(&bytes[..])?)
                .map_err(|e| anyhow!("{}: {e}", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Code,
    Text,
}

impl Kind {
    fn dir(self) -> &'static str {
        match self {
            Kind::Code => "code",
            Kind::Text => "text",
        }
    }

    fn path(self, slug: &str) -> String {
        match self {
            Kind::Code => leginova::code_path(slug),
            Kind::Text => leginova::text_path(slug),
        }
    }

    fn page(self, slug: &str) -> String {
        match self {
            Kind::Code => leginova::code_page(slug),
            Kind::Text => leginova::text_page(slug),
        }
    }

    fn parse(self, json: &str) -> Result<LeginovaDocument, String> {
        match self {
            Kind::Code => lj_parse::leginova_code(json),
            Kind::Text => lj_parse::leginova_text(json),
        }
    }
}

struct Cache(PathBuf);

impl Cache {
    fn codes(&self) -> PathBuf {
        self.0.join("codes.json.zst")
    }

    fn texts(&self) -> PathBuf {
        self.0.join("texts.json.zst")
    }

    /// The latest answer for a code or a text: its age orders the next reads.
    fn latest(&self, kind: Kind, slug: &str) -> PathBuf {
        self.0.join(kind.dir()).join(format!("{slug}.json.zst"))
    }

    /// The answers kept one per day in force, from the first read on.
    fn versions(&self, kind: Kind, slug: &str) -> PathBuf {
        self.0.join("version").join(kind.dir()).join(slug)
    }

    fn listed(&self) -> Result<Vec<(Kind, String, Option<lj_parse::LeginovaListed>)>> {
        let codes = read(&self.codes())?
            .ok_or_else(|| anyhow!("{SOURCE}: no list of codes in {}", self.0.display()))?;
        let texts = read(&self.texts())?
            .ok_or_else(|| anyhow!("{SOURCE}: no list of texts in {}", self.0.display()))?;
        let codes = lj_parse::leginova_codes(&codes).map_err(|e| anyhow!("{SOURCE}: {e}"))?;
        let texts = lj_parse::leginova_texts(&texts).map_err(|e| anyhow!("{SOURCE}: {e}"))?;
        Ok(codes
            .into_iter()
            .map(|c| (Kind::Code, c.slug, None))
            .chain(
                texts
                    .into_iter()
                    .filter(|t| issuer(&t.slug) != STATE)
                    .map(|t| (Kind::Text, t.slug.clone(), Some(t))),
            )
            .collect())
    }

    /// Links the latest answer under its day in force; `true` when that day was not kept.
    fn keep_version(&self, kind: Kind, slug: &str) -> Result<bool> {
        let latest = self.latest(kind, slug);
        let body = read(&latest)?.ok_or_else(|| anyhow!("{SOURCE}: {slug} not kept"))?;
        let v: Value = serde_json::from_str(&body).map_err(|e| anyhow!("{SOURCE} {slug}: {e}"))?;
        let day = ["dateVigueur", "dateConsolidation"]
            .iter()
            .find_map(|k| v.get(k).and_then(Value::as_str))
            .unwrap_or(UNDATED);
        let folder = self.versions(kind, slug);
        std::fs::create_dir_all(&folder)?;
        let version = folder.join(format!("{day}.json.zst"));
        let new = !version.exists();
        if !new {
            std::fs::remove_file(&version)?;
        }
        std::fs::hard_link(&latest, &version)?;
        Ok(new)
    }

    /// Every version kept, oldest first, with its day in force.
    fn versions_read(
        &self,
        kind: Kind,
        slug: &str,
        hash: &mut xxhash_rust::xxh3::Xxh3,
    ) -> Result<Vec<(Option<NaiveDate>, LeginovaDocument)>> {
        let folder = self.versions(kind, slug);
        let mut files: Vec<PathBuf> = match std::fs::read_dir(&folder) {
            Ok(entries) => entries
                .map(|e| e.map(|e| e.path()))
                .collect::<std::io::Result<_>>()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => bail!("{}: {e}", folder.display()),
        };
        files.sort();
        let mut out = Vec::new();
        for file in files {
            let name = file
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json.zst"))
                .ok_or_else(|| anyhow!("{}: not a version", file.display()))?;
            let day = match name {
                UNDATED => None,
                _ => Some(
                    NaiveDate::parse_from_str(name, "%Y-%m-%d")
                        .map_err(|e| anyhow!("{}: {e}", file.display()))?,
                ),
            };
            let body = read(&file)?.ok_or_else(|| anyhow!("{}: gone", file.display()))?;
            hash.update(body.as_bytes());
            let doc = kind
                .parse(&body)
                .map_err(|e| anyhow!("{SOURCE} {slug}@{name}: {e}"))?;
            out.push((day, doc));
        }
        // An undated version sorts after the dated ones, as the latest read.
        out.sort_by_key(|(day, _)| day.unwrap_or(NaiveDate::MAX));
        Ok(out)
    }
}

/// Reads the lists once a day, then the pages never read, then those read longest ago, until `minutes`.
async fn read_site(proxy: &str, cache: &Cache, minutes: u64) -> Result<()> {
    let site = SitePages::new(proxy, SOURCE, leginova::SITE)?;
    let until = Instant::now() + Duration::from_secs(minutes * 60);
    for (path, file) in [
        (leginova::CODES_PATH, cache.codes()),
        (leginova::TEXTS_PATH, cache.texts()),
    ] {
        let fresh = modified(&file)
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < Duration::from_secs(LISTING_HOURS * 3600));
        if !fresh && !refresh::keep(&site, &Page::new(path.to_string(), file)).await? {
            bail!("{SOURCE}: {path} answers 404");
        }
    }
    let mut pages: Vec<(Option<SystemTime>, Kind, String)> = cache
        .listed()?
        .into_iter()
        .map(|(kind, slug, _)| (modified(&cache.latest(kind, &slug)), kind, slug))
        .collect();
    pages.sort_by_key(|(kept, _, _)| *kept);
    let listed = pages.len();
    let (mut new, mut again, mut missing, mut versions) = (0usize, 0usize, 0usize, 0usize);
    for (kept, kind, slug) in &pages {
        if Instant::now() >= until {
            break;
        }
        let page = Page::new(kind.path(slug), cache.latest(*kind, slug));
        if !refresh::keep(&site, &page).await? {
            missing += 1;
            continue;
        }
        match kept {
            None => new += 1,
            Some(_) => again += 1,
        }
        versions += usize::from(cache.keep_version(*kind, slug)?);
    }
    tracing::info!(
        publisher = SOURCE,
        listed,
        new,
        again,
        missing,
        versions,
        left = listed - new - again - missing,
        "leginova pages read into the cache"
    );
    Ok(())
}

fn consolidated(
    articles: Vec<LeginovaArticle>,
    unnumbered: &mut usize,
    twice: &mut usize,
) -> Vec<ConsolidatedArticle> {
    let mut seen = HashSet::new();
    articles
        .into_iter()
        .filter(|a| {
            if a.num.is_empty() {
                *unnumbered += 1;
                return false;
            }
            let first = seen.insert(a.num.clone());
            *twice += usize::from(!first);
            first
        })
        .map(|a| ConsolidatedArticle {
            texte: lj_core::normalizer::normalize_chars(&a.texte),
            num: a.num,
            title_path: a.title_path,
            nota: a.nota,
        })
        .collect()
}

/// Whether each number, its prefix dropped, still names one article: `Lp. 111-1` and `R. 111-1` do not.
fn cores_unique<'a>(nums: impl IntoIterator<Item = &'a str>) -> bool {
    let mut cores = HashSet::new();
    nums.into_iter().all(|num| {
        let key = lj_norm::article_key::identity_key(num);
        match key.find(|c: char| c.is_ascii_digit()) {
            Some(i) => cores.insert(key[i..].to_string()),
            None => true,
        }
    })
}

fn publication(
    uid: &str,
    nature: &str,
    title: &str,
    day: Option<NaiveDate>,
    published: &JoncRef,
    url: String,
) -> Result<(PublicationRow, Value)> {
    let date_publi = NaiveDate::parse_from_str(&published.day, "%Y-%m-%d")
        .map_err(|e| anyhow!("{uid}: JONC day {}: {e}", published.day))?;
    Ok((
        PublicationRow {
            text_uid: uid.to_string(),
            journal_code: "JONC".to_string(),
            nature: Some(nature.to_string()),
            nor: None,
            title: title.to_string(),
            date_texte: day,
            date_publi: Some(date_publi),
            url,
            body: None,
        },
        json!({
            "text_uid": uid,
            "nature": nature,
            "num_parution": published.number,
            "date_publi": date_publi,
            "page_deb": published.page,
            "title": title,
            "keywords": [],
            "blocks": {},
        }),
    ))
}

#[derive(Default, Debug)]
struct Counts {
    listed: usize,
    kind_left: usize,
    curated: usize,
    twice_uid: usize,
    not_fetched: usize,
    unchanged: usize,
    no_article: usize,
    held: usize,
    written: usize,
    partial: usize,
    states: usize,
    articles: usize,
    unnumbered: usize,
    twice_num: usize,
    prefix_agnostic: usize,
    acts_unnamed: usize,
    corrections: usize,
    rulings: usize,
    state_acts: usize,
    state_linked: usize,
    links: usize,
    publications: usize,
}

/// A text read and checked, waiting for its batch to be written.
struct Pending {
    doc: CorpusDoc,
    alias: Option<TextAlias>,
    publications: Vec<(PublicationRow, Value)>,
    visit: (String, u64),
}

pub(super) async fn sync(
    only: Option<&str>,
    limit: Option<usize>,
    fresh: bool,
    dry_run: bool,
    minutes: Option<u64>,
    pace: Option<u64>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let cache = Cache(settings.cache_dir().join(SOURCE));
    if let Some(minutes) = minutes {
        read_site(&settings.egress_proxy, &cache, minutes).await?;
    }
    let read_on = Utc::now().date_naive();
    let pool = match dry_run {
        true => None,
        false => Some(
            lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?,
        ),
    };
    let visits = match &pool {
        Some(pool) => {
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            lj_store::migrator::apply_migrations(
                &conn,
                lj_store::migrator::MigrationIntent::Verify,
            )
            .await
            .map_err(|e| anyhow!("migrations: {e}"))?;
            match fresh {
                true => Default::default(),
                false => DecisionRepository::new(&conn)
                    .norm_visits(SOURCE)
                    .await
                    .map_err(|e| anyhow!("norm_visits {SOURCE}: {e}"))?,
            }
        }
        None => Default::default(),
    };
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut batch: Vec<Pending> = Vec::new();
    let mut batch_articles = 0;
    for (kind, slug, listed) in cache.listed()? {
        if limit.is_some_and(|l| counts.written + batch.len() >= l) {
            break;
        }
        counts.listed += 1;
        let own = match &listed {
            None => None,
            Some(t) => {
                let named = t.day.as_deref().and_then(|d| {
                    let day = NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()?;
                    act(&t.nature, t.number.as_deref(), day, Some(issuer(&t.slug)))
                });
                match named {
                    Some(a) => Some(a),
                    None => {
                        counts.kind_left += 1;
                        continue;
                    }
                }
            }
        };
        let (uid, nature) = match &own {
            Some(a) => (a.uid.clone(), a.nature),
            None => (format!("FR-NC/CODE-{}", code_key(&slug)), "CODE"),
        };
        if CURATED.contains(&uid.as_str()) {
            counts.curated += 1;
            continue;
        }
        if only.is_some_and(|o| o != uid && o != slug) {
            continue;
        }
        if let Some(other) = seen.insert(uid.clone(), slug.clone()) {
            tracing::warn!(
                publisher = SOURCE,
                uid,
                slug,
                first = other,
                "two leginova texts under one uid"
            );
            counts.twice_uid += 1;
            continue;
        }
        let mut hash = xxhash_rust::xxh3::Xxh3::new();
        let versions = cache.versions_read(kind, &slug, &mut hash)?;
        let Some((_, latest)) = versions.last() else {
            counts.not_fetched += 1;
            continue;
        };
        let checksum = hash.digest();
        if visits
            .get(&slug)
            .is_some_and(|v| v.content_checksum == checksum)
        {
            counts.unchanged += 1;
            continue;
        }
        let history: Vec<LeginovaChange> = latest
            .history
            .iter()
            .chain(latest.articles.iter().flat_map(|a| &a.history))
            .cloned()
            .collect();
        let own_history = latest.history.clone();
        let latest_number = latest.number.clone();
        let latest_nature = latest.nature.clone();
        let latest_object = latest.object.clone();
        let whole = history.iter().all(|h| h.change.starts_with("Créé"));
        let (mut unnumbered, mut twice) = (0usize, 0usize);
        let states: Vec<(NaiveDate, Vec<ConsolidatedArticle>)> = versions
            .into_iter()
            .enumerate()
            .map(|(i, (day, doc))| {
                let day = match (i, whole, day) {
                    (0, false, _) | (_, _, None) => NaiveDate::MIN,
                    (_, _, Some(day)) => day,
                };
                (day, consolidated(doc.articles, &mut unnumbered, &mut twice))
            })
            .collect();
        let mut articles = article_versions(&states);
        if articles.is_empty() {
            tracing::warn!(publisher = SOURCE, uid, "leginova text numbers no article");
            counts.no_article += 1;
            continue;
        }
        let open = NaiveDate::MIN.to_string();
        for v in articles
            .iter_mut()
            .flat_map(|a| a.versions.iter_mut().flatten())
        {
            if v.date_debut.as_deref() == Some(open.as_str()) {
                v.date_debut = None;
            }
        }
        let prefix_agnostic = cores_unique(articles.iter().map(|a| a.num.as_str()));
        let url = kind.page(&slug);
        let (title, head) = match &own {
            None => (latest_object, None),
            Some(a) => {
                let number = latest_number.map_or(String::new(), |n| format!(" n° {n}"));
                let head = format!("{latest_nature}{number} du {}", written_day(a.day));
                (
                    format!("{head} {latest_object}").trim().to_string(),
                    Some(head),
                )
            }
        };
        let mut publications = Vec::new();
        let mut links: Vec<CorpusLink> = Vec::new();
        let mut state: Vec<(&str, String, String)> = Vec::new();
        for h in &history {
            let verb = match own_history.contains(h) && h.change.starts_with("Abrog") {
                true => "abroge",
                false => "modifie",
            };
            let a = match named(&h.change, &h.act) {
                Named::Act(a) => a,
                Named::State(key) => {
                    if !state.iter().any(|(_, k, _)| *k == key) {
                        state.push((verb, key, h.act.clone()));
                    }
                    continue;
                }
                Named::Correction => {
                    counts.corrections += 1;
                    continue;
                }
                Named::Ruling => {
                    counts.rulings += 1;
                    continue;
                }
                Named::Unnamed => {
                    counts.acts_unnamed += 1;
                    continue;
                }
            };
            if a.uid == uid {
                if let (Some(published), true) = (&h.published, publications.is_empty()) {
                    publications.push(publication(
                        &uid,
                        nature,
                        &title,
                        Some(a.day),
                        published,
                        url.clone(),
                    )?);
                }
                continue;
            }
            if links
                .iter()
                .any(|l| l.verb == verb && l.target_text_uid == a.uid)
            {
                continue;
            }
            if let Some(published) = &h.published {
                publications.push(publication(
                    &a.uid,
                    a.nature,
                    &h.act,
                    Some(a.day),
                    published,
                    url.clone(),
                )?);
            }
            links.push(CorpusLink {
                verb: verb.to_string(),
                direction: "incoming".to_string(),
                target_text_uid: a.uid,
                target_label: h.act.clone(),
                date: Some(a.day.to_string()),
            });
        }
        counts.partial += usize::from(!whole);
        counts.states += states.len();
        counts.articles += articles.len();
        counts.unnumbered += unnumbered;
        counts.twice_num += twice;
        counts.prefix_agnostic += usize::from(prefix_agnostic);
        counts.links += links.len();
        counts.state_acts += state.len();
        counts.publications += publications.len();
        if twice > 0 {
            tracing::warn!(
                publisher = SOURCE,
                uid,
                twice,
                "leginova article numbers given twice, the first kept"
            );
        }
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid.as_str(),
            title = title.as_str(),
            articles = articles.len(),
            states = states.len(),
            whole,
            links = links.len(),
            "leginova text read"
        );
        let doc = CorpusDoc {
            text_uid: uid.clone(),
            source: SOURCE.to_string(),
            jurisdiction: "NC".to_string(),
            title_key: head,
            title: title.clone(),
            nature: nature.to_string(),
            translation: "officiel".to_string(),
            source_url: Some(url),
            source_asof: Some(read_on.to_string()),
            source_upstream_url: None,
            date_texte: own.as_ref().map(|a| a.day.to_string()),
            effect_date: None,
            detect_abrogation: true,
            num_prefix_agnostic: prefix_agnostic,
            articles,
            links,
        };
        let Some(pool) = &pool else {
            counts.written += 1;
            continue;
        };
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let read: HashSet<String> = doc
            .articles
            .iter()
            .map(|a| {
                a.num_key
                    .clone()
                    .unwrap_or_else(|| lj_norm::article_key::identity_key(&a.num))
            })
            .collect();
        let lost: Vec<String> = repo
            .text_article_keys(&uid)
            .await
            .map_err(|e| anyhow!("text_article_keys {uid}: {e}"))?
            .into_iter()
            .filter(|k| !read.contains(k))
            .collect();
        if !lost.is_empty() {
            tracing::warn!(
                publisher = SOURCE,
                uid,
                lost = lost.join(" "),
                "leginova text held, its read versions lack articles the base serves"
            );
            counts.held += 1;
            continue;
        }
        let mut doc = doc;
        for (verb, key, label) in state {
            let Some(target) = repo
                .text_of_instrument(&key)
                .await
                .map_err(|e| anyhow!("text_of_instrument {key}: {e}"))?
            else {
                continue;
            };
            if doc.links.iter().any(|l| l.target_text_uid == target) {
                continue;
            }
            counts.state_linked += 1;
            doc.links.push(CorpusLink {
                verb: verb.to_string(),
                direction: "incoming".to_string(),
                target_label: label,
                date: key.split('|').nth(1).map(str::to_string),
                target_text_uid: target,
            });
        }
        batch_articles += doc.articles.len();
        batch.push(Pending {
            doc,
            alias: (nature == "CODE").then(|| TextAlias::title("fr", &title)),
            publications,
            visit: (slug, checksum),
        });
        if batch_articles >= BATCH_ARTICLES {
            counts.written += flush(&repo, &mut batch, read_on, &mut publie_targets).await?;
            batch_articles = 0;
            if let Some(pace) = pace {
                tokio::time::sleep(Duration::from_secs(pace)).await;
            }
        }
    }
    if let (Some(pool), false) = (&pool, batch.is_empty()) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        counts.written += flush(
            &DecisionRepository::new(&conn),
            &mut batch,
            read_on,
            &mut publie_targets,
        )
        .await?;
    }
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "leginova cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}

/// Writes `batch` in one transaction, then its aliases, publications and visits; returns how many.
async fn flush(
    repo: &DecisionRepository<'_>,
    batch: &mut Vec<Pending>,
    read_on: NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<usize> {
    let pending = std::mem::take(batch);
    let docs: Vec<&CorpusDoc> = pending.iter().map(|p| &p.doc).collect();
    load_docs(repo, &docs, read_on, SOURCE, publie_targets).await?;
    let (mut own, mut named, mut visits) = (Vec::new(), Vec::new(), Vec::new());
    for p in pending {
        let uid = p.doc.text_uid.as_str();
        if let Some(alias) = &p.alias {
            repo.put_text_aliases(&[uid], &[(uid, alias)])
                .await
                .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
        }
        for publication in p.publications {
            match publication.0.text_uid == uid {
                true => own.push(publication),
                false => named.push(publication),
            }
        }
        visits.push(p.visit);
    }
    // A text's own publication wins over another text's history line naming it.
    let (rows, facts) = first_per_text(own.into_iter().chain(named));
    repo.upsert_publications(JONC, &rows)
        .await
        .map_err(|e| anyhow!("upsert_publications: {e}"))?;
    repo.upsert_publication_facts(JONC, &facts)
        .await
        .map_err(|e| anyhow!("upsert_publication_facts: {e}"))?;
    repo.put_norm_visits(SOURCE, &visits)
        .await
        .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
    Ok(visits.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn an_act_keys_on_its_kind_and_number_and_takes_its_year_when_the_number_lacks_it() {
        let uid = |kind: &str, number: Option<&str>, day: NaiveDate| {
            act(kind, number, day, Some("cnc")).map(|a| a.uid)
        };
        assert_eq!(
            uid("Délibération", Some("119"), on(2020, 12, 30)).as_deref(),
            Some("FR-NC/DELIBERATION-119-2020")
        );
        assert_eq!(
            uid("Délibération", Some("051/CP"), on(2000, 10, 23)),
            uid("délibération", Some("51/CP"), on(2000, 10, 23))
        );
        assert_eq!(
            uid("Délibération", Some("20/CP"), on(2020, 3, 4)).as_deref(),
            Some("FR-NC/DELIBERATION-20-CP-2020")
        );
        assert_eq!(
            uid("Arrêté", Some("2000-1817/GNC-Pr"), on(2000, 9, 21)).as_deref(),
            Some("FR-NC/ARRETE-2000-1817-GNC-PR")
        );
        assert_eq!(
            uid("Délibération", Some("95-215/AT"), on(1995, 12, 13)).as_deref(),
            Some("FR-NC/DELIBERATION-95-215-AT")
        );
        assert_eq!(
            uid("Loi du pays", Some("2000-005"), on(2000, 12, 22)).as_deref(),
            Some("FR-NC/LP-2000-5")
        );
        assert_eq!(
            uid("Arrêté", None, on(2025, 12, 11)).as_deref(),
            Some("FR-NC/ARRETE-2025-12-11")
        );
        assert_eq!(uid("Loi", Some("2016-1547"), on(2016, 11, 18)), None);
        let of = |issuer: &str, number: &str| {
            act("Délibération", Some(number), on(2025, 3, 31), Some(issuer)).map(|a| a.uid)
        };
        assert_eq!(
            of("iancp", "01-2025").as_deref(),
            Some("FR-NC/DELIBERATION-1-2025-IANCP")
        );
        assert_eq!(
            of("sc", "01-2025/SC").as_deref(),
            Some("FR-NC/DELIBERATION-1-2025-SC")
        );
        assert_eq!(
            of("at", "133").as_deref(),
            Some("FR-NC/DELIBERATION-133-2025")
        );
    }

    #[test]
    fn a_history_line_names_an_act_of_the_territory_one_of_the_state_a_correction_or_a_ruling() {
        let uid = |change: &str, title: &str| match named(change, title) {
            Named::Act(a) => a.uid,
            other => format!("{other:?}"),
        };
        assert_eq!(
            uid("Modifiée par", "Délibération n° 074/CP du 15 février 2002 portant modification de la délibération n° 051/CP du 23 octobre 2000"),
            "FR-NC/DELIBERATION-74-CP-2002"
        );
        assert_eq!(
            uid("Créé par", "la loi du pays n° 2014-4 du 12 février 2014"),
            "FR-NC/LP-2014-4"
        );
        assert_eq!(
            uid(
                "Modifié par",
                "la délibération n°417/CP du 1er décembre 2004"
            ),
            "FR-NC/DELIBERATION-417-CP-2004"
        );
        assert_eq!(
            uid("Modifiée par", "Jugement du tribunal administratif de Nouvelle-Calédonie n° 0079 du 31 juillet 2008."),
            "Ruling"
        );
        assert_eq!(
            uid("Abrogé par", "la décision n° 2012-258 QPC du 22 juin 2012"),
            "Ruling"
        );
        assert_eq!(
            uid(
                "Modifié par",
                "la délibération n° 157 des 11 août et 22 septembre 2016"
            ),
            "FR-NC/DELIBERATION-157-2016"
        );
        assert_eq!(
            uid("Annulé par", "la décision n° 0779 du Tribunal administratif de Nouvelle-Calédonie, en date du 31 juillet 2008."),
            "Ruling"
        );
        assert_eq!(
            uid(
                "Erratum",
                "erratum à la délibération n° 64/CP du 10 mai 1989"
            ),
            "Correction"
        );
        assert_eq!(
            uid("Modifiée par", "Décision du conseil coutumier Paici Camuki"),
            "Unnamed"
        );
        assert_eq!(
            uid("Modifié par", "la loi n° 2016-1547 du 18 novembre 2016"),
            "State(\"loi|2016-11-18|2016-1547\")"
        );
    }

    #[test]
    fn a_code_keys_on_its_slug_and_a_text_on_its_issuer() {
        assert_eq!(code_key("code-des-impots-de-nouvelle-caledonie"), "IMPOTS");
        assert_eq!(
            code_key("code-civil-applicable-en-nouvelle-caledonie"),
            "CIVIL-APPLICABLE"
        );
        assert_eq!(
            code_key("code-des-aides-a-l-habitat-de-la-province-sud"),
            "AIDES-HABITAT-PROVINCE-SUD"
        );
        assert_eq!(issuer("deliberation-cnc-119-du-30-12-2020"), "cnc");
        assert_eq!(issuer("lois-du-pays-cnc-2000-005-du-22-12-2000"), "cnc");
        assert_eq!(issuer("loi-etat-2000-321-du-12-04-2000"), "etat");
    }
}
