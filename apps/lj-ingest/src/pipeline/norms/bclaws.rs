//! British Columbia's Acts and regulations, from the CiviX documents and point-in-time documents in the cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use chrono::{NaiveDate, Utc};
use lj_norm::text_aliases::TextAlias;
use lj_parse::{BcListed, ConsolidatedArticle};
use lj_store::repository::DecisionRepository;
use regex::Regex;

use super::super::legal_corpus::{load_doc, run_corpus_finishers, CorpusDoc};
use super::article_versions;
use crate::config::Settings;

pub(super) const SOURCE: &str = "bclaws";
const PLACE: &str = "Colombie-Britannique";

/// `Marriage Act [RSBC 1996] c. 282` cites `RSBC 1996, c. 282`.
static ACT_CITATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[((?:R?S)?BC) (\d{4})\] c\. ?(\S+)").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Act,
    Regulation,
}

struct Text {
    kind: Kind,
    id: String,
    name: String,
    citation: Option<String>,
    pit: Option<String>,
}

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8(zstd::decode_all(&bytes[..])?)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

fn folder(cache: &Path, id: &str) -> Result<Option<Vec<BcListed>>> {
    let path = cache.join("tree").join(format!("{id}.xml.zst"));
    read(&path)?
        .map(|xml| lj_parse::bclaws_listing(&xml).map_err(|e| anyhow!("{}: {e}", path.display())))
        .transpose()
}

/// `96001_pit` stands for `96001_01`, `36_2016_pit` for `36_2016`.
fn pit_of(doc: &str, pits: &[String]) -> Option<String> {
    let base = match doc.rsplit_once('_') {
        Some((head, tail)) if tail.len() == 2 && tail.chars().all(|c| c.is_ascii_digit()) => head,
        _ => doc,
    };
    pits.iter()
        .find(|p| {
            p.strip_suffix("_pit")
                .is_some_and(|b| b == doc || b == base)
        })
        .cloned()
}

fn documents(entries: &[BcListed]) -> impl Iterator<Item = &BcListed> {
    entries.iter().filter(|e| !e.dir)
}

fn regulations(cache: &Path, id: &str, depth: usize, out: &mut Vec<BcListed>) -> Result<()> {
    let Some(entries) = folder(cache, id)? else {
        return Ok(());
    };
    for e in entries {
        match e.dir {
            false => out.push(e),
            true if depth < 2 && !e.title.contains("Not in Force") => {
                regulations(cache, &e.id, depth + 1, out)?;
            }
            true => {}
        }
    }
    Ok(())
}

fn act_texts(cache: &Path, title: &str, entries: &[BcListed]) -> Result<Vec<Text>> {
    let (mut pits, mut regs) = (Vec::new(), Vec::new());
    for e in entries.iter().filter(|e| e.dir) {
        match e.title.as_str() {
            "Act Point in Time" | "Regulations Point in Time" => {
                if let Some(inner) = folder(cache, &e.id)? {
                    pits.extend(documents(&inner).map(|d| d.id.clone()));
                }
            }
            "Regulations" => regulations(cache, &e.id, 0, &mut regs)?,
            _ => {}
        }
    }
    let citation = ACT_CITATION
        .captures(title)
        .map(|c| format!("{} {}, c. {}", &c[1], &c[2], &c[3]));
    let mut texts: Vec<Text> = documents(entries)
        .map(|d| Text {
            kind: Kind::Act,
            id: d.id.clone(),
            name: d.title.clone(),
            citation: citation.clone(),
            pit: pit_of(&d.id, &pits),
        })
        .collect();
    texts.extend(regs.into_iter().map(|r| {
        let (name, number) = match r.title.rsplit_once(" - ") {
            Some((name, number)) if number.contains('/') => (name.to_string(), Some(number)),
            _ => (r.title.clone(), None),
        };
        Text {
            kind: Kind::Regulation,
            pit: pit_of(&r.id, &pits),
            citation: number.map(|n| format!("B.C. Reg. {n}")),
            id: r.id,
            name,
        }
    }));
    Ok(texts)
}

fn key(id: &str) -> String {
    id.strip_suffix("_01").unwrap_or(id).replace('_', "-")
}

fn clean(articles: Vec<ConsolidatedArticle>) -> Vec<ConsolidatedArticle> {
    articles
        .into_iter()
        .map(|mut a| {
            a.texte = lj_core::normalizer::normalize_chars(&a.texte);
            a.nota = a.nota.as_deref().map(lj_core::normalizer::normalize_chars);
            a
        })
        .collect()
}

#[derive(Default, Debug)]
struct Counts {
    folders: usize,
    not_fetched: usize,
    listed: usize,
    no_document: usize,
    unchanged: usize,
    failed: usize,
    repealed: usize,
    written: usize,
    with_history: usize,
    states: usize,
    articles: usize,
    unplaced: usize,
}

pub(super) async fn sync(
    only: Option<&str>,
    limit: Option<usize>,
    fresh: bool,
    dry_run: bool,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let cache: PathBuf = settings.cache_dir().join(SOURCE);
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
    let letters = folder(&cache, "root")?
        .ok_or_else(|| anyhow!("{}: no root listing in the cache", cache.display()))?;
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    'folders: for letter in letters.iter().filter(|l| l.dir) {
        let Some(acts) = folder(&cache, &letter.id)? else {
            continue;
        };
        for act in acts.iter().filter(|a| a.dir && !a.id.ends_with("rep")) {
            counts.folders += 1;
            let Some(entries) = folder(&cache, &act.id)? else {
                counts.not_fetched += 1;
                continue;
            };
            for text in act_texts(&cache, &act.title, &entries)? {
                if limit.is_some_and(|l| counts.written >= l) {
                    break 'folders;
                }
                let key = key(&text.id);
                if only.is_some_and(|o| o != key) {
                    continue;
                }
                if let Some(other) = seen.insert(key.clone(), act.title.clone()) {
                    tracing::warn!(
                        publisher = SOURCE,
                        key,
                        first = other,
                        "a text listed twice"
                    );
                    continue;
                }
                counts.listed += 1;
                let docs = cache.join("doc");
                let Some(document) = read(&docs.join(format!("{}.xml.zst", text.id)))? else {
                    counts.no_document += 1;
                    continue;
                };
                let pit = match &text.pit {
                    Some(id) => read(&docs.join(format!("{id}.xml.zst")))?,
                    None => None,
                };
                let checksum = xxhash_rust::xxh3::xxh3_64(
                    &[
                        document.as_bytes(),
                        pit.as_deref().unwrap_or_default().as_bytes(),
                    ]
                    .concat(),
                );
                if visits
                    .get(&key)
                    .is_some_and(|v| v.content_checksum == checksum)
                {
                    counts.unchanged += 1;
                    continue;
                }
                let parsed = match lj_parse::bclaws_text(&document, pit.as_deref()) {
                    Ok(parsed) => parsed,
                    Err(e) => {
                        tracing::error!(publisher = SOURCE, key, error = %e, "bc text unread");
                        counts.failed += 1;
                        continue;
                    }
                };
                if parsed.repealed {
                    counts.repealed += 1;
                    continue;
                }
                let states: Vec<(NaiveDate, Vec<ConsolidatedArticle>)> = parsed
                    .states
                    .into_iter()
                    .map(|(start, arts)| {
                        let day = start
                            .as_deref()
                            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                            .unwrap_or(NaiveDate::MIN);
                        (day, clean(arts))
                    })
                    .collect();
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
                let uid = format!("CA-BC/{key}");
                let citation = text.citation.clone().or(parsed.citation);
                let place = match text.name.contains("British Columbia") {
                    true => String::new(),
                    false => format!(" ({PLACE})"),
                };
                let named = format!("{}{place}", parsed.title);
                let title = match &citation {
                    Some(c) => format!("{named}, {c}"),
                    None => named.clone(),
                };
                let mut aliases: Vec<TextAlias> =
                    citation.iter().map(|c| TextAlias::number(c)).collect();
                if text.kind == Kind::Act {
                    aliases.push(TextAlias::title("en", &parsed.title));
                }
                counts.with_history += usize::from(states.len() > 1);
                counts.states += states.len();
                counts.articles += articles.len();
                counts.unplaced += parsed.unplaced.len();
                if let Some(first) = parsed.unplaced.first() {
                    tracing::warn!(
                        publisher = SOURCE,
                        key,
                        unplaced = parsed.unplaced.len(),
                        first = first.as_str(),
                        "point-in-time changes no element took"
                    );
                }
                tracing::info!(
                    publisher = SOURCE,
                    text_uid = uid.as_str(),
                    title = title.as_str(),
                    articles = articles.len(),
                    states = states.len(),
                    "bc text read"
                );
                let doc = CorpusDoc {
                    text_uid: uid.clone(),
                    source: SOURCE.to_string(),
                    jurisdiction: "CA".to_string(),
                    title,
                    title_key: Some(named),
                    nature: match text.kind {
                        Kind::Act if parsed.title.starts_with("Code ") => "code",
                        Kind::Act => "loi",
                        Kind::Regulation => "reglement",
                    }
                    .to_string(),
                    translation: "officiel".to_string(),
                    source_url: Some(format!(
                        "https://www.bclaws.gov.bc.ca/civix/document/id/complete/statreg/{}",
                        text.id
                    )),
                    source_asof: Some(read_on.to_string()),
                    source_upstream_url: None,
                    date_texte: parsed.enacted,
                    effect_date: None,
                    detect_abrogation: true,
                    num_prefix_agnostic: false,
                    articles,
                    links: Vec::new(),
                };
                let Some(pool) = &pool else {
                    counts.written += 1;
                    continue;
                };
                let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
                let repo = DecisionRepository::new(&conn);
                load_doc(&repo, &doc, read_on, SOURCE, &mut publie_targets).await?;
                let rows: Vec<(&str, &TextAlias)> =
                    aliases.iter().map(|a| (uid.as_str(), a)).collect();
                repo.put_text_aliases(&[&uid], &rows)
                    .await
                    .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
                repo.put_norm_visits(SOURCE, &[(key.clone(), checksum)])
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
                counts.written += 1;
            }
        }
    }
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "bc cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_finds_its_point_in_time_and_keys_on_its_civix_id() {
        let pits = vec!["96001_pit".to_string(), "36_2016_pit".to_string()];
        assert_eq!(pit_of("96001_01", &pits).as_deref(), Some("96001_pit"));
        assert_eq!(pit_of("36_2016", &pits).as_deref(), Some("36_2016_pit"));
        assert_eq!(pit_of("240_2015a", &pits), None);
        assert_eq!(key("96001_01"), "96001");
        assert_eq!(key("36_2016"), "36-2016");
        assert_eq!(key("14015"), "14015");
        let c = ACT_CITATION
            .captures("Marriage Act [RSBC 1996] c. 282")
            .unwrap();
        assert_eq!(
            format!("{} {}, c. {}", &c[1], &c[2], &c[3]),
            "RSBC 1996, c. 282"
        );
    }
}
