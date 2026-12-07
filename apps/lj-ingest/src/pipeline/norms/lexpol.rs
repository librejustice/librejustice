//! French Polynesia's lois du pays, délibérations, arrêtés and codes, each Lexpol version a state.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, bail, Result};
use chrono::{NaiveDate, Utc};
use lj_norm::text_aliases::TextAlias;
use lj_parse::{
    ConsolidatedArticle, JopfRef, LexpolArticle, LexpolDocument, LexpolEdition, LexpolListed,
    LexpolPage,
};
use lj_sources::lexpol::{self, LISTING_ROWS};
use lj_sources::site_pages::SitePages;
use lj_store::repository::{DecisionRepository, Edition, PublicationRow};
use regex::Regex;
use serde_json::{json, Value};

use super::super::legal_corpus::{load_docs, run_corpus_finishers, CorpusDoc, CorpusLink};
use super::article_versions;
use super::publications::first_per_text;
use super::refresh::{self, Page};
use crate::config::Settings;

pub(super) const SOURCE: &str = "lexpol";
const PLACE: &str = "Polynésie française";
const JOPF: Edition = Edition {
    language: "fr",
    status: "authentic",
};
/// The State's acts are LEGI's; conventions and the decisions of public bodies are left.
const KINDS: [&str; 4] = ["CODE", "LP", "DEL", "AR"];
/// The labour code asked whole outlasts the request's timeout; its parts of 150 articles answer.
const PART_ARTICLES: usize = 150;
/// How Lexpol marks a State code it holds beside the territory's.
const STATE_MARK: &str = "[Etat]";
const LISTING_HOURS: u64 = 20;
/// A file the site did not serve is asked again after a week.
const UNSERVED_AGAIN: Duration = Duration::from_secs(7 * 86_400);
/// The articles a batch of texts written in one transaction reaches before it is written.
const BATCH_ARTICLES: usize = 2_000;

static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(Arrêté HC|Arrêté conjoint Etat/territoire|Arrêté municipal|Arrêté|ARRETE|Délibération|Décision|Lois? du [Pp]ays)\s+(?:(?:n\s*[°º]\s*)?((?:(?:HC|A)\s*)?\d+(?:-\s?\d+)?(?:\s+(?:bis|ter|quater)|\s*\((?:BIS|TER)\))?)(?:[\s/-]*([A-Z][\p{L}0-9.]*(?:[/-][\p{L}0-9.]+|\s+\p{Lu}[\p{L}0-9.]*)*))?\s*)?du\s+(\d{1,2}(?:er)?\s*\p{L}+\s+\d{4}|\d{2}/\d{2}/\d{4})")
        .expect("regex")
});
/// `Annexes à l'arrêté n° 1275 CM du 28 août 2014` is a text of its own beside the arrêté.
static ANNEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(Annexes?)\s+à\s+(?:la\s+|l['’]|le\s+)(\w)").expect("regex"));
/// `15octobre 1998` is `15 octobre 1998`.
static GLUED_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{1,2})(janvier|février|mars|avril|mai|juin|juillet|août|septembre|octobre|novembre|décembre)")
        .expect("regex")
});
static STATE_ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(Loi|Ordonnance|Décret)\s+n°\s*(\S+)\s+du\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4}|\d{2}/\d{2}/\d{4})")
        .expect("regex")
});
static CORRECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:Erratum|Rectificatif)\b").expect("regex"));
static RULING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Tribunal administratif|Conseil d['’][EÉ]tat|Décisions? du Conseil|Arrêt n°)")
        .expect("regex")
});

/// An act's identity read off the head of its title.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Act {
    uid: String,
    nature: &'static str,
    head: String,
    day: Option<NaiveDate>,
}

/// `Prés.APF/SG` is `PRES-APF-SG`.
fn token(s: &str) -> String {
    lj_fold::fold(s)
        .to_uppercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// `Arrêté n° 1118 CM du 17 septembre 1987` is `FR-PF/ARRETE-1118-CM-1987`, the year after a number without it.
fn act(title: &str) -> Option<Act> {
    let title = title.trim();
    if let Some(c) = ANNEX.captures(title) {
        let (at, first) = (c.get(2).expect("group").end(), c[2].to_uppercase());
        let annexed = act(&format!("{first}{}", &title[at..]))?;
        return Some(Act {
            uid: format!("{}-{}", annexed.uid, token(&c[1])),
            head: format!("{}{}", &title[..at], &annexed.head[first.len()..]),
            ..annexed
        });
    }
    let c = ACT.captures(title)?;
    let (word, nature) = match &c[1] {
        "Arrêté HC" => ("ARRETE-HC", "ARRETE"),
        "Arrêté conjoint Etat/territoire" => ("ARRETE-CONJOINT", "ARRETE"),
        "Arrêté municipal" => ("ARRETE-MUNICIPAL", "ARRETE"),
        "Arrêté" | "ARRETE" => ("ARRETE", "ARRETE"),
        "Délibération" => ("DELIBERATION", "DELIBERATION"),
        "Décision" => ("DECISION", "DECISION"),
        _ => ("LP", "LOI_PAYS"),
    };
    let day = day(&c[4]);
    let year = c[4].rsplit([' ', '/']).next().unwrap_or_default();
    let mut parts = vec![word.to_string()];
    match c.get(2) {
        Some(number) => {
            let number = number.as_str();
            let first = number.split('-').next().unwrap_or_default().trim();
            parts.push(token(number));
            parts.extend(c.get(3).map(|s| token(s.as_str())));
            if !number.contains('-') || (first != year && Some(first) != year.get(2..)) {
                parts.push(year.to_string());
            }
        }
        None => parts.push(day?.to_string()),
    }
    Some(Act {
        uid: format!("FR-PF/{}", parts.join("-")),
        nature,
        head: c[0].to_string(),
        day,
    })
}

/// `15 octobre 1998`, `15octobre 1998` or `15/10/1998`.
fn day(s: &str) -> Option<NaiveDate> {
    let d = lj_core::dates::parse_date_fr(&GLUED_DAY.replace(s, "$1 $2"))?;
    NaiveDate::from_ymd_opt(d.year().into(), d.month() as u32, d.day() as u32)
}

/// What a line of a text's history names when it names no act of the territory.
#[derive(Debug, PartialEq, Eq)]
enum Other {
    /// An act of the State, by its instrument key.
    State(String),
    /// An erratum or a rectificatif, which corrects an act rather than amends a text.
    Correction,
    /// A court's decision annulling articles.
    Ruling,
    Unnamed,
}

fn other(title: &str) -> Other {
    let title = title.trim();
    if CORRECTION.is_match(title) {
        return Other::Correction;
    }
    if RULING.is_match(title) {
        return Other::Ruling;
    }
    STATE_ACT
        .captures(title)
        .and_then(|c| {
            lj_extract::instrument_key::instrument_key(
                &c[1],
                Some(&day(&c[3])?.to_string()),
                Some(&c[2]),
            )
        })
        .map_or(Other::Unnamed, Other::State)
}

/// `Code polynésien des marchés publics` is `MARCHES-PUBLICS`.
fn code_key(title: &str) -> String {
    const LEFT: [&str; 13] = [
        "code",
        "de",
        "du",
        "des",
        "la",
        "le",
        "les",
        "l",
        "d",
        "polynesie",
        "francaise",
        "polynesien",
        "polynesienne",
    ];
    lj_fold::fold(title)
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty() && !LEFT.contains(w))
        .map(str::to_uppercase)
        .collect::<Vec<_>>()
        .join("-")
}

fn read(path: &Path) -> Result<Option<String>> {
    read_bytes(path)?
        .map(|b| String::from_utf8(b).map_err(|e| anyhow!("{}: {e}", path.display())))
        .transpose()
}

fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(zstd::decode_all(&bytes[..])?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

/// The mark of a file the site did not serve, the day it was asked.
fn unserved(file: &Path) -> PathBuf {
    file.with_extension("unserved")
}

/// `path` exists and was written less than `age` ago.
fn younger(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|a| a < age)
}

struct Cache(PathBuf);

impl Cache {
    fn listing(&self, offset: usize) -> PathBuf {
        self.0.join("listing").join(format!("{offset:05}.json.zst"))
    }

    fn page(&self, id: u64) -> PathBuf {
        self.0.join("page").join(format!("{id}.html.zst"))
    }

    /// The days the listing named for a text when its page was last asked.
    fn page_listed(&self, id: u64) -> PathBuf {
        self.0.join("page").join(format!("{id}.listed"))
    }

    /// The days the listing named when the page was asked within the listing's life, `None` before.
    fn listed_at_read(&self, id: u64) -> Result<Option<BTreeSet<String>>> {
        let fresh = std::fs::metadata(self.page_listed(id))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age < Duration::from_secs(LISTING_HOURS * 3600));
        match fresh {
            true => self.listed_when_read(id),
            false => Ok(None),
        }
    }

    /// The days the listing named when the page was last asked.
    fn listed_when_read(&self, id: u64) -> Result<Option<BTreeSet<String>>> {
        let file = self.page_listed(id);
        match std::fs::read_to_string(&file) {
            Ok(days) => Ok(Some(days.lines().map(str::to_owned).collect())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(anyhow!("{}: {e}", file.display())),
        }
    }

    /// A file a page links, as the site served it.
    fn file(&self, id: u64, document: u64) -> PathBuf {
        self.0
            .join("file")
            .join(id.to_string())
            .join(format!("{document}.zst"))
    }

    fn version(&self, id: u64, version: u64) -> PathBuf {
        self.0
            .join("version")
            .join(id.to_string())
            .join(format!("{version}.json.zst"))
    }

    fn part(&self, id: u64, version: u64, node: u64) -> PathBuf {
        self.0
            .join("part")
            .join(id.to_string())
            .join(version.to_string())
            .join(format!("{node}.json.zst"))
    }

    fn listed(&self) -> Result<Vec<LexpolListed>> {
        let first = read(&self.listing(0))?
            .ok_or_else(|| anyhow!("{SOURCE}: no listing in {}", self.0.display()))?;
        let (count, mut rows) =
            lj_parse::lexpol_listing(&first).map_err(|e| anyhow!("{SOURCE}: {e}"))?;
        for offset in (LISTING_ROWS..count).step_by(LISTING_ROWS) {
            let body = read(&self.listing(offset))?
                .ok_or_else(|| anyhow!("{SOURCE}: no listing at {offset}"))?;
            let (_, more) = lj_parse::lexpol_listing(&body)
                .map_err(|e| anyhow!("{SOURCE} at {offset}: {e}"))?;
            rows.extend(more);
        }
        Ok(rows)
    }

    fn page_of(&self, id: u64) -> Result<Option<LexpolPage>> {
        Ok(read(&self.page(id))?.and_then(|html| lj_parse::lexpol_page(&html).ok()))
    }

    /// A code's version whose table of contents is kept and one of whose parts is not.
    fn code_incomplete(&self, id: u64, version: u64) -> Result<bool> {
        let Some(body) = read(&self.version(id, version))? else {
            return Ok(true);
        };
        let doc = lj_parse::lexpol_document(&body)
            .map_err(|e| anyhow!("{SOURCE} {id}@{version}: {e}"))?;
        Ok(doc.kind == "CODE"
            && lj_parse::lexpol_parts(&doc.toc, PART_ARTICLES)
                .into_iter()
                .any(|node| !self.part(id, version, node).exists()))
    }

    /// A version's document and articles, `None` while one of its files is not kept.
    fn version_read(
        &self,
        id: u64,
        version: u64,
        hash: &mut xxhash_rust::xxh3::Xxh3,
    ) -> Result<Option<(LexpolDocument, Vec<LexpolArticle>)>> {
        let Some(body) = read(&self.version(id, version))? else {
            return Ok(None);
        };
        hash.update(body.as_bytes());
        let mut doc = lj_parse::lexpol_document(&body)
            .map_err(|e| anyhow!("{SOURCE} {id}@{version}: {e}"))?;
        if doc.kind != "CODE" {
            let articles = std::mem::take(&mut doc.articles);
            return Ok(Some((doc, articles)));
        }
        let mut articles = Vec::new();
        for node in lj_parse::lexpol_parts(&doc.toc, PART_ARTICLES) {
            let Some(body) = read(&self.part(id, version, node))? else {
                return Ok(None);
            };
            hash.update(body.as_bytes());
            articles.extend(
                lj_parse::lexpol_part(&body, &doc.toc)
                    .map_err(|e| anyhow!("{SOURCE} {id}@{version} part {node}: {e}"))?,
            );
        }
        Ok(Some((doc, articles)))
    }
}

/// A text the listing names, with the days of its versions.
struct Text {
    id: u64,
    kind: String,
    title: String,
    day: Option<String>,
    versions: BTreeSet<String>,
    repealed: bool,
}

/// Each text once, codes first, then the latest consolidated first.
fn texts(rows: Vec<LexpolListed>) -> Vec<Text> {
    let mut at: HashMap<u64, usize> = HashMap::new();
    let mut texts: Vec<Text> = Vec::new();
    for row in rows
        .into_iter()
        .filter(|r| KINDS.contains(&r.kind.as_str()) && !r.title.contains(STATE_MARK))
    {
        let i = *at.entry(row.id).or_insert_with(|| {
            texts.push(Text {
                id: row.id,
                kind: row.kind.clone(),
                title: row.title.clone(),
                day: row.day.clone(),
                versions: BTreeSet::new(),
                repealed: false,
            });
            texts.len() - 1
        });
        texts[i].repealed |= row.repealed;
        texts[i].versions.extend(row.consolidated);
    }
    texts.sort_by_key(|t| t.kind != "CODE");
    texts
}

struct Reader<'a> {
    site: SitePages,
    cache: &'a Cache,
    until: Instant,
    kept: usize,
    dropped: usize,
}

impl Reader<'_> {
    fn spent(&self) -> bool {
        Instant::now() >= self.until
    }

    /// `file` as kept, else asked; an answer that does not parse is set aside as `.unread`, asked again next run.
    async fn keep<T>(
        &mut self,
        path: String,
        file: PathBuf,
        parse: impl Fn(&str) -> Result<T, String>,
    ) -> Result<Option<T>> {
        if !file.exists() {
            if !refresh::keep(&self.site, &Page::new(path, file.clone())).await? {
                return Ok(None);
            }
            self.kept += 1;
        }
        let body = read(&file)?.expect("a file kept");
        match parse(&body) {
            Ok(v) => Ok(Some(v)),
            Err(e) => {
                tracing::warn!(publisher = SOURCE, file = %file.display(), error = %e, "lexpol answer unread, dropped");
                std::fs::rename(&file, file.with_extension("unread"))?;
                self.dropped += 1;
                Ok(None)
            }
        }
    }

    async fn listing(&mut self) -> Result<()> {
        let first = self.cache.listing(0);
        let age = std::fs::metadata(&first)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok());
        if age.is_some_and(|a| a < Duration::from_secs(LISTING_HOURS * 3600)) {
            return Ok(());
        }
        let mut offset = 0;
        let mut count = 1;
        while offset < count {
            let file = self.cache.listing(offset);
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
            let Some(n) = self
                .keep(lexpol::listing_path(offset), file, |b| {
                    lj_parse::lexpol_listing(b).map(|(n, _)| n)
                })
                .await?
            else {
                bail!("{SOURCE}: the listing at {offset} is not served");
            };
            count = n;
            offset += LISTING_ROWS;
        }
        Ok(())
    }

    /// A file a page links, as served; marked unserved when the site lacks it or fails on it alone.
    async fn file(&mut self, path: String, file: PathBuf) -> Result<()> {
        let body = match self.site.answer(&path).await {
            Ok((200, body)) => Some(body),
            Ok((404, _)) => None,
            Ok(_) => self
                .site
                .get(&path)
                .await
                .map_err(|e| anyhow!("{path}: {e}"))?,
            Err(e) => {
                let error = format!("{:#}", anyhow::Error::from(e));
                tracing::warn!(
                    publisher = SOURCE,
                    path = %path,
                    error = %error,
                    "lexpol file failed, asking the home page"
                );
                self.site
                    .get("/")
                    .await
                    .map_err(|e| anyhow!("{SOURCE} home page: {e}"))?;
                None
            }
        };
        let mark = unserved(&file);
        // A document the site lacks redirects to its home page.
        match body.filter(|b| !b.windows(14).any(|w| w == b"<title>Lexpol ")) {
            Some(body) => {
                refresh::store(&file, &body)?;
                if mark.exists() {
                    std::fs::remove_file(&mark)?;
                }
                self.kept += 1;
            }
            None => {
                tracing::warn!(publisher = SOURCE, file = %file.display(), "lexpol file not served");
                std::fs::create_dir_all(mark.parent().expect("a cached file has a folder"))?;
                std::fs::write(&mark, b"")?;
                self.dropped += 1;
            }
        }
        Ok(())
    }

    async fn version(&mut self, id: u64, editor: u64, version: u64) -> Result<()> {
        let file = self.cache.version(id, version);
        let Some(doc) = self
            .keep(lexpol::version_path(editor, version, id), file, |b| {
                lj_parse::lexpol_document(b)
            })
            .await?
        else {
            return Ok(());
        };
        if doc.kind != "CODE" {
            return Ok(());
        }
        for node in lj_parse::lexpol_parts(&doc.toc, PART_ARTICLES) {
            if self.spent() {
                return Ok(());
            }
            let file = self.cache.part(id, version, node);
            self.keep(lexpol::part_path(editor, version, id, node), file, |b| {
                lj_parse::lexpol_part(b, &doc.toc).map(|_| ())
            })
            .await?;
        }
        Ok(())
    }
}

/// The listing, the pages lacking a version it names, then the latest versions in force, the texts' older ones, the codes'.
async fn read_site(proxy: &str, cache: &Cache, minutes: u64) -> Result<()> {
    let mut reader = Reader {
        site: SitePages::without_keep_alive(proxy, SOURCE, lexpol::SITE)?,
        cache,
        until: Instant::now() + Duration::from_secs(minutes * 60),
        kept: 0,
        dropped: 0,
    };
    reader.listing().await?;
    let texts = texts(cache.listed()?);
    let mut pages = Vec::new();
    for t in &texts {
        // A page asked under the listing's present days waits for the next listing: some never show a
        // day the listing names, some show « nouvelle consolidation en préparation » and no version.
        // A page of files names no day: it holds until the listing names another.
        let asked = cache.listed_at_read(t.id)?.as_ref() == Some(&t.versions);
        let page = match cache.page_of(t.id)? {
            Some(p)
                if asked
                    || match &p.edition {
                        LexpolEdition::Versions { versions, .. } => t
                            .versions
                            .iter()
                            .all(|d| versions.iter().any(|v| &v.day == d)),
                        LexpolEdition::Files { .. } => {
                            cache.listed_when_read(t.id)?.as_ref() == Some(&t.versions)
                        }
                    } =>
            {
                Some(p)
            }
            _ if asked || reader.spent() => None,
            _ => {
                let file = cache.page(t.id);
                if file.exists() {
                    std::fs::remove_file(&file)?;
                }
                let page = reader
                    .keep(lexpol::page_path(t.id), file, lj_parse::lexpol_page)
                    .await?;
                let days: Vec<&str> = t.versions.iter().map(String::as_str).collect();
                std::fs::write(cache.page_listed(t.id), days.join("\n"))?;
                page
            }
        };
        pages.extend(
            page.filter(|p| !p.repealed || matches!(p.edition, LexpolEdition::Files { .. }))
                .map(|p| (t, p)),
        );
    }
    let versions = |code: Option<bool>, older: bool| {
        pages
            .iter()
            .filter(move |(t, _)| code.is_none_or(|c| (t.kind == "CODE") == c))
            .flat_map(move |(t, p)| match &p.edition {
                LexpolEdition::Versions { editor, versions } => versions
                    .iter()
                    .enumerate()
                    .filter(move |(i, _)| (*i > 0) == older)
                    .map(|(_, v)| (t.id, *editor, v.id))
                    .collect(),
                LexpolEdition::Files { .. } => Vec::new(),
            })
    };
    // The Word files the write reads first, then the scans it keeps.
    let files: Vec<(u64, &lj_parse::LexpolFile)> = [true, false]
        .into_iter()
        .flat_map(|word| {
            pages.iter().filter_map(move |(t, p)| match &p.edition {
                LexpolEdition::Files {
                    consolidated,
                    initial,
                    ..
                } => match word {
                    true => Some((t.id, consolidated)),
                    false => initial.as_ref().map(|f| (t.id, f)),
                },
                LexpolEdition::Versions { .. } => None,
            })
        })
        .collect();
    let latest: Vec<(u64, u64, u64)> = versions(None, false).collect();
    let older: Vec<(u64, u64, u64)> = versions(Some(false), true)
        .chain(versions(Some(true), true))
        .collect();
    let mut asked = 0usize;
    for &(id, editor, version) in &latest {
        if reader.spent() {
            break;
        }
        if cache.code_incomplete(id, version)? {
            reader.version(id, editor, version).await?;
            asked += 1;
        }
    }
    for &(id, file) in &files {
        if reader.spent() {
            break;
        }
        let kept = cache.file(id, file.document);
        if !kept.exists() && !younger(&unserved(&kept), UNSERVED_AGAIN) {
            reader.file(file.path.clone(), kept).await?;
            asked += 1;
        }
    }
    for &(id, editor, version) in &older {
        if reader.spent() {
            break;
        }
        if cache.code_incomplete(id, version)? {
            reader.version(id, editor, version).await?;
            asked += 1;
        }
    }
    tracing::info!(
        publisher = SOURCE,
        texts = texts.len(),
        texts_read = pages.len(),
        versions = latest.len() + older.len(),
        files = files.len(),
        asked,
        kept = reader.kept,
        dropped = reader.dropped,
        "lexpol pages read into the cache"
    );
    Ok(())
}

fn consolidated(articles: Vec<LexpolArticle>, twice: &mut usize) -> Vec<ConsolidatedArticle> {
    let articles = articles
        .into_iter()
        .map(|a| ConsolidatedArticle {
            texte: lj_core::normalizer::normalize_chars(&a.texte),
            nota: a.from.map(|f| format!("Rédaction issue de {f}")),
            num: a.num,
            title_path: a.title_path,
        })
        .collect();
    once_each(articles, twice)
}

/// Each number once, the first kept: `twice` counts the others.
fn once_each(articles: Vec<ConsolidatedArticle>, twice: &mut usize) -> Vec<ConsolidatedArticle> {
    let mut seen = HashSet::new();
    articles
        .into_iter()
        .filter(|a| {
            let first = seen.insert(a.num.clone());
            *twice += usize::from(!first);
            first
        })
        .collect()
}

/// Whether each number, its prefix dropped, still names one article: `LP. 1111-1` and `A. 1111-1` do not.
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
    published: &JopfRef,
    url: String,
) -> Result<(PublicationRow, Value)> {
    let date_publi = NaiveDate::parse_from_str(&published.day, "%Y-%m-%d")
        .map_err(|e| anyhow!("{uid}: JOPF day {}: {e}", published.day))?;
    Ok((
        PublicationRow {
            text_uid: uid.to_string(),
            journal_code: "JOPF".to_string(),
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
    unnamed: usize,
    twice_uid: usize,
    not_fetched: usize,
    repealed: usize,
    no_version: usize,
    unchanged: usize,
    files: usize,
    unreadable: usize,
    no_article: usize,
    repealed_read: usize,
    held: usize,
    written: usize,
    partial: usize,
    states: usize,
    articles: usize,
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
    let bucket = match dry_run {
        true => None,
        false => Some(settings.archive()?),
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
    let mut seen: HashMap<String, u64> = HashMap::new();
    let mut batch: Vec<Pending> = Vec::new();
    let mut batch_articles = 0;
    for t in texts(cache.listed()?) {
        if limit.is_some_and(|l| counts.written + batch.len() >= l) {
            break;
        }
        counts.listed += 1;
        let (uid, nature, head) = match t.kind.as_str() {
            "CODE" => (format!("FR-PF/CODE-{}", code_key(&t.title)), "CODE", None),
            _ => match act(&t.title) {
                Some(a) => (a.uid, a.nature, Some(a.head)),
                None => {
                    tracing::warn!(
                        publisher = SOURCE,
                        id = t.id,
                        title = t.title,
                        "lexpol title names no act"
                    );
                    counts.unnamed += 1;
                    continue;
                }
            },
        };
        let key = t.id.to_string();
        if only.is_some_and(|o| o != uid && o != key) {
            continue;
        }
        let Some(page) = cache.page_of(t.id)? else {
            counts.not_fetched += 1;
            continue;
        };
        let files = matches!(page.edition, LexpolEdition::Files { .. });
        if page.repealed && !files {
            counts.repealed += 1;
            continue;
        }
        if let Some(other) = seen.insert(uid.clone(), t.id) {
            tracing::warn!(
                publisher = SOURCE,
                uid,
                id = t.id,
                first = other,
                "two lexpol texts under one uid"
            );
            counts.twice_uid += 1;
            continue;
        }
        let mut hash = xxhash_rust::xxh3::Xxh3::new();
        let mut twice = 0usize;
        let (states, whole, history, related) = match &page.edition {
            LexpolEdition::Versions { versions, .. } => {
                let mut kept: Vec<(NaiveDate, LexpolDocument, Vec<LexpolArticle>)> = Vec::new();
                for v in versions {
                    let Some((doc, articles)) = cache.version_read(t.id, v.id, &mut hash)? else {
                        break;
                    };
                    let day = NaiveDate::parse_from_str(&v.day, "%Y-%m-%d")
                        .map_err(|e| anyhow!("{uid}: version day {}: {e}", v.day))?;
                    kept.push((day, doc, articles));
                }
                let Some((_, latest, _)) = kept.first() else {
                    counts.no_version += 1;
                    continue;
                };
                let history = latest.history.clone();
                if visits
                    .get(&key)
                    .is_some_and(|v| v.content_checksum == hash.digest())
                {
                    counts.unchanged += 1;
                    continue;
                }
                let whole = kept.len() == versions.len();
                let states: Vec<(NaiveDate, Vec<ConsolidatedArticle>)> = kept
                    .into_iter()
                    .rev()
                    .enumerate()
                    .map(|(i, (day, _, articles))| {
                        let day = match (i, whole) {
                            (0, false) => NaiveDate::MIN,
                            _ => day,
                        };
                        (day, consolidated(articles, &mut twice))
                    })
                    .collect();
                (states, whole, history, Vec::new())
            }
            LexpolEdition::Files {
                consolidated: file,
                initial,
                related,
            } => {
                let Some(bytes) = read_bytes(&cache.file(t.id, file.document))? else {
                    counts.no_version += 1;
                    continue;
                };
                hash.update(&bytes);
                // The scan arriving after the text was written writes it again, which puts the scan in the bucket.
                if let Some(scan) = initial
                    .as_ref()
                    .map(|f| read_bytes(&cache.file(t.id, f.document)))
                    .transpose()?
                    .flatten()
                {
                    hash.update(&scan);
                }
                if visits
                    .get(&key)
                    .is_some_and(|v| v.content_checksum == hash.digest())
                {
                    counts.unchanged += 1;
                    continue;
                }
                let read =
                    tokio::task::spawn_blocking(move || lj_office::open(&bytes).map(|d| d.text()))
                        .await
                        .map_err(|e| anyhow!("word task: {e}"))?;
                let articles = match read {
                    Ok(text) => lj_parse::lexpol_file_articles(&text),
                    Err(e) => {
                        tracing::warn!(publisher = SOURCE, uid, error = %e, "lexpol word file unreadable");
                        counts.unreadable += 1;
                        continue;
                    }
                };
                if articles.is_empty() {
                    tracing::warn!(
                        publisher = SOURCE,
                        uid,
                        "lexpol word file numbers no article"
                    );
                    counts.no_article += 1;
                    continue;
                }
                let articles = articles
                    .into_iter()
                    .map(|a| ConsolidatedArticle {
                        texte: lj_core::normalizer::normalize_chars(&a.texte),
                        ..a
                    })
                    .collect();
                let history = related
                    .iter()
                    .filter(|r| r.relation == "Modifié par")
                    .map(|r| lj_parse::LexpolAct {
                        id: Some(r.id),
                        title: r.title.clone(),
                        published: None,
                    })
                    .collect();
                counts.files += 1;
                (
                    vec![(NaiveDate::MIN, once_each(articles, &mut twice))],
                    false,
                    history,
                    related.clone(),
                )
            }
        };
        let checksum = hash.digest();
        let mut articles = article_versions(&states);
        let open = NaiveDate::MIN.to_string();
        for v in articles
            .iter_mut()
            .flat_map(|a| a.versions.iter_mut().flatten())
        {
            if v.date_debut.as_deref() == Some(open.as_str()) {
                v.date_debut = None;
            }
        }
        let repealing: Vec<(&str, Option<Act>)> = related
            .iter()
            .filter(|r| {
                r.relation.starts_with("Abrogé par") || r.relation.starts_with("Abrogé et remplacé")
            })
            .map(|r| (r.title.as_str(), act(&r.title)))
            .collect();
        // A repealed text of files closes on the day of the latest act its page says repeals it.
        if t.repealed && files {
            let on = repealing
                .iter()
                .filter_map(|(_, a)| a.as_ref()?.day)
                .max()
                .map(|d| d.to_string());
            for v in articles
                .iter_mut()
                .filter_map(|a| a.versions.as_mut()?.last_mut())
                .filter(|v| v.date_fin.is_none())
            {
                v.status = "ABROGE".to_string();
                v.date_fin = on.clone();
            }
            counts.repealed_read += 1;
        }
        let prefix_agnostic = cores_unique(articles.iter().map(|a| a.num.as_str()));
        let url = format!("{}{}", lexpol::SITE, lexpol::page_path(t.id));
        let title = match nature == "CODE"
            && !lj_fold::fold(&t.title).to_lowercase().contains("polynesi")
        {
            true => format!("{} de la {PLACE}", t.title),
            false => t.title.clone(),
        };
        let day = t
            .day
            .as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        let mut publications = Vec::new();
        let own = page.published.as_ref().or(history
            .first()
            .filter(|h| h.id == Some(t.id))
            .and_then(|h| h.published.as_ref()));
        if let Some(published) = own {
            publications.push(publication(
                &uid,
                nature,
                &title,
                day,
                published,
                url.clone(),
            )?);
        }
        let mut links: Vec<CorpusLink> = Vec::new();
        let mut state: Vec<(&str, String, String)> = Vec::new();
        let mut unnamed = |verb: &'static str, title: &str| match other(title) {
            Other::State(key) => state.push((verb, key, title.to_string())),
            Other::Correction => counts.corrections += 1,
            Other::Ruling => counts.rulings += 1,
            Other::Unnamed => counts.acts_unnamed += 1,
        };
        for h in history.iter().filter(|h| h.id != Some(t.id)) {
            let Some(a) = act(&h.title) else {
                unnamed("modifie", h.title.as_str());
                continue;
            };
            if a.uid == uid || links.iter().any(|l| l.target_text_uid == a.uid) {
                continue;
            }
            if let (Some(published), Some(id)) = (&h.published, h.id) {
                publications.push(publication(
                    &a.uid,
                    a.nature,
                    &h.title,
                    a.day,
                    published,
                    format!("{}{}", lexpol::SITE, lexpol::page_path(id)),
                )?);
            }
            links.push(CorpusLink {
                verb: "modifie".to_string(),
                direction: "incoming".to_string(),
                target_text_uid: a.uid,
                target_label: h.title.clone(),
                date: a.day.map(|d| d.to_string()),
            });
        }
        for (title, a) in repealing {
            let Some(a) = a else {
                unnamed("abroge", title);
                continue;
            };
            if links
                .iter()
                .any(|l| l.verb == "abroge" && l.target_text_uid == a.uid)
            {
                continue;
            }
            links.push(CorpusLink {
                verb: "abroge".to_string(),
                direction: "incoming".to_string(),
                target_label: title.to_string(),
                date: a.day.map(|d| d.to_string()),
                target_text_uid: a.uid,
            });
        }
        counts.partial += usize::from(!whole);
        counts.states += states.len();
        counts.articles += articles.len();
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
                "lexpol article numbers given twice, the first kept"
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
            "lexpol text read"
        );
        let doc = CorpusDoc {
            text_uid: uid.clone(),
            source: SOURCE.to_string(),
            jurisdiction: "PF".to_string(),
            title_key: Some(head.unwrap_or_else(|| title.clone())),
            title,
            nature: nature.to_string(),
            translation: "officiel".to_string(),
            source_url: Some(url),
            source_asof: Some(read_on.to_string()),
            source_upstream_url: None,
            date_texte: t.day.clone(),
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
                "lexpol text held, its read versions lack articles the base serves"
            );
            counts.held += 1;
            continue;
        }
        let mut doc = doc;
        for (verb, key, title) in state {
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
                target_label: title,
                date: key.split('|').nth(1).map(str::to_string),
                target_text_uid: target,
            });
        }
        let files = match &page.edition {
            LexpolEdition::Files {
                consolidated,
                initial,
                ..
            } => std::iter::once(consolidated)
                .chain(initial)
                .map(|f| (t.id, f.document))
                .collect(),
            LexpolEdition::Versions { .. } => Vec::new(),
        };
        batch_articles += doc.articles.len();
        batch.push(Pending {
            doc,
            alias: (nature == "CODE").then(|| TextAlias::title("fr", &t.title)),
            files,
            publications,
            visit: (key, checksum),
        });
        if batch_articles >= BATCH_ARTICLES {
            counts.written += flush(
                &repo,
                &mut batch,
                &cache,
                bucket.as_ref().expect("a run with the base has its bucket"),
                read_on,
                &mut publie_targets,
            )
            .await?;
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
            &cache,
            bucket.as_ref().expect("a run with the base has its bucket"),
            read_on,
            &mut publie_targets,
        )
        .await?;
    }
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "lexpol cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}

/// A text read and checked, waiting for its batch to be written.
struct Pending {
    doc: CorpusDoc,
    alias: Option<TextAlias>,
    /// The Lexpol text id and document id of each file its page serves.
    files: Vec<(u64, u64)>,
    publications: Vec<(PublicationRow, Value)>,
    visit: (String, u64),
}

/// Writes the texts of `batch` in one transaction, then their files, aliases, publications and
/// visits; returns how many were written.
async fn flush(
    repo: &DecisionRepository<'_>,
    batch: &mut Vec<Pending>,
    cache: &Cache,
    bucket: &lj_bucket::Bucket,
    read_on: NaiveDate,
    publie_targets: &mut HashSet<String>,
) -> Result<usize> {
    let pending = std::mem::take(batch);
    let docs: Vec<&CorpusDoc> = pending.iter().map(|p| &p.doc).collect();
    load_docs(repo, &docs, read_on, SOURCE, publie_targets).await?;
    let (mut own, mut named, mut visits) = (Vec::new(), Vec::new(), Vec::new());
    for p in pending {
        let uid = p.doc.text_uid.as_str();
        for &(id, document) in &p.files {
            let Some(bytes) = read_bytes(&cache.file(id, document))? else {
                continue;
            };
            let extension = match lj_office::Format::of(&bytes) {
                Ok(lj_office::Format::Doc) => "doc",
                Ok(lj_office::Format::Docx) => "docx",
                Ok(lj_office::Format::Odt) => "odt",
                _ if bytes.starts_with(b"%PDF") => "pdf",
                _ => "bin",
            };
            bucket
                .put_compressed(&lj_bucket::key::lexpol(id, document, extension), &bytes)
                .await
                .map_err(|e| anyhow!("bucket {uid}: {e}"))?;
        }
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
    repo.upsert_publications(JOPF, &rows)
        .await
        .map_err(|e| anyhow!("upsert_publications: {e}"))?;
    repo.upsert_publication_facts(JOPF, &facts)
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

    #[test]
    fn an_act_keys_on_its_kind_number_and_issuer_and_takes_its_year_when_the_number_lacks_it() {
        let uid = |t: &str| act(t).map(|a| a.uid);
        assert_eq!(
            uid("Délibération n° 95-215 AT du 13 décembre 1995 portant code des impôts").as_deref(),
            Some("FR-PF/DELIBERATION-95-215-AT")
        );
        assert_eq!(
            uid("Arrêté n° 1118 CM du 17 septembre 1987 relatif aux ports").as_deref(),
            Some("FR-PF/ARRETE-1118-CM-1987")
        );
        assert_eq!(
            uid("Loi du Pays n° 2020-34 du 8 octobre 2020 relative à la protection sociale")
                .as_deref(),
            Some("FR-PF/LP-2020-34")
        );
        assert_eq!(
            uid("Délibération n° 74-22 du 14 février 1974 instituant un régime").as_deref(),
            Some("FR-PF/DELIBERATION-74-22")
        );
        assert_eq!(
            uid("Arrêté n° 123 MEF/DBF du 1er mars 2024 fixant").as_deref(),
            Some("FR-PF/ARRETE-123-MEF-DBF-2024")
        );
        assert_eq!(
            uid("Arrêté n° 8786/PR du 9 décembre 2019 portant").as_deref(),
            Some("FR-PF/ARRETE-8786-PR-2019")
        );
        assert_eq!(
            uid("Délibération n° 95-15 AT du 2 janvier 1996 portant").as_deref(),
            Some("FR-PF/DELIBERATION-95-15-AT-1996")
        );
        assert_eq!(
            uid("Délibération du 3 mars 1960 portant").as_deref(),
            Some("FR-PF/DELIBERATION-1960-03-03")
        );
        assert_eq!(
            uid("Arrêté n° HC 119843 SAIA du 5 octobre 2023 portant création").as_deref(),
            Some("FR-PF/ARRETE-HC-119843-SAIA-2023")
        );
        assert_eq!(
            uid("Arrêté nº 529 B.DEF du 23 août 2004 relatif").as_deref(),
            Some("FR-PF/ARRETE-529-B-DEF-2004")
        );
        assert_eq!(
            uid("Arrêté n° 6-2005 Prés.APF/SG du 18 janvier 2005 portant").as_deref(),
            Some("FR-PF/ARRETE-6-2005-PRES-APF-SG-2005")
        );
        assert_eq!(
            uid("Délibération n° 76-183 ter du 30 décembre 1976 modifiant").as_deref(),
            Some("FR-PF/DELIBERATION-76-183-TER")
        );
        assert_eq!(
            uid("Décision n° 5934 MFT/TRAV du 3 juillet 2025 portant").as_deref(),
            Some("FR-PF/DECISION-5934-MFT-TRAV-2025")
        );
        assert_eq!(
            uid("Arrêté n° 757 PR du 06/03/2007").as_deref(),
            Some("FR-PF/ARRETE-757-PR-2007")
        );
        assert_eq!(uid("Décret n° 76-667 du 16 juillet 1976"), None);
        let a =
            act("Loi du pays n° 2013-3 du 14 janvier 2013 relative au code du travail").unwrap();
        assert_eq!(a.head, "Loi du pays n° 2013-3 du 14 janvier 2013");
        assert_eq!(a.day, NaiveDate::from_ymd_opt(2013, 1, 14));
        assert_eq!(a.nature, "LOI_PAYS");
    }

    #[test]
    fn an_act_keys_the_same_through_the_slips_of_its_title() {
        let uid = |t: &str| act(t).map(|a| a.uid);
        for (title, key) in [
            (
                "Délibération n ° 96-160 APF du 12 décembre 1996",
                "DELIBERATION-96-160-APF",
            ),
            (
                "Délibération n° 99-34 APFdu 4 mars 1999",
                "DELIBERATION-99-34-APF",
            ),
            (
                "Délibération n° 66-103 (BIS) du 31/08/1966",
                "DELIBERATION-66-103-BIS",
            ),
            (
                "Délibération 2022-24/APF du 21 mars 2022",
                "DELIBERATION-2022-24-APF",
            ),
            ("Lois du Pays n° 2006-2 du 20 janvier 2006", "LP-2006-2"),
            (
                "Arrêté n° 10 Prés. APF du 03/02/2006",
                "ARRETE-10-PRES-APF-2006",
            ),
            (
                "ARRETE n° 2887 VP/CDE du 3 mars 2020 accordant",
                "ARRETE-2887-VP-CDE-2020",
            ),
            (
                "Arrêté HC n° 4235 CAB du 16 novembre 2020 modifiant",
                "ARRETE-HC-4235-CAB-2020",
            ),
            (
                "Arrêté n° A 47-2006 APF/SG du 20 septembre 2006",
                "ARRETE-A-47-2006-APF-SG-2006",
            ),
            (
                "Arrêté conjoint Etat/territoire n° 235 du 9 mars 1989",
                "ARRETE-CONJOINT-235-1989",
            ),
            (
                "Arrêté municipal n° 2009-2 DGS du 1er janvier 2009",
                "ARRETE-MUNICIPAL-2009-2-DGS",
            ),
        ] {
            assert_eq!(uid(title), Some(format!("FR-PF/{key}")), "{title}");
        }
        let a = act("Délibération n° 96-37 AT du 29février 1996 portant").unwrap();
        assert_eq!(a.day, NaiveDate::from_ymd_opt(1996, 2, 29));
        let a = act("Annexes à l'arrêté n° 1275 CM du 28 août 2014 portant application").unwrap();
        assert_eq!(a.uid, "FR-PF/ARRETE-1275-CM-2014-ANNEXES");
        assert_eq!(a.head, "Annexes à l'arrêté n° 1275 CM du 28 août 2014");
        assert_eq!(a.nature, "ARRETE");
    }

    #[test]
    fn a_history_line_naming_no_act_of_the_territory_is_a_state_act_a_correction_or_a_ruling() {
        assert_eq!(
            other("Loi n° 2003-721 du 1er août 2003"),
            Other::State("loi|2003-08-01|2003-721".to_string())
        );
        assert_eq!(
            other("Décret n° 2015-1145 du 15/09/2015"),
            Other::State("decret|2015-09-15|2015-1145".to_string())
        );
        assert_eq!(
            other("Erratum à l'arrêté n° 548 CM du 24 mars 2004"),
            Other::Correction
        );
        assert_eq!(
            other("Rectificatif n° 143 IT à l'arrêté n° 1336 IT du 28 septembre 1956"),
            Other::Correction
        );
        assert_eq!(
            other("Tribunal administratif du 10 juin 2025"),
            Other::Ruling
        );
        assert_eq!(
            other("Décision du Conseil constitutionnel n° 2015-487 QPC du 7 octobre 2015"),
            Other::Ruling
        );
        assert_eq!(other("Arrêt n° 22PA02955 du 7 août 2024"), Other::Ruling);
        assert_eq!(other("Décret du 15 juin 1984"), Other::Unnamed);
        assert_eq!(other("Avis n° 688 AA du 28/03/1961"), Other::Unnamed);
    }

    #[test]
    fn a_code_keys_on_its_name_without_the_territory() {
        assert_eq!(code_key("Code des impôts"), "IMPOTS");
        assert_eq!(
            code_key("Code de l'aménagement de la Polynésie française"),
            "AMENAGEMENT"
        );
        assert_eq!(
            code_key("Code polynésien des marchés publics"),
            "MARCHES-PUBLICS"
        );
        assert_eq!(code_key("Code du travail"), "TRAVAIL");
    }

    #[test]
    fn a_prefix_dropped_must_leave_each_number_alone() {
        assert!(cores_unique(["LP. 1111-1", "A. 1111-2", "1111-3"]));
        assert!(!cores_unique(["LP. 1111-1", "A. 1111-1"]));
        assert!(cores_unique(["1er", "2", "annexe"]));
    }
}
