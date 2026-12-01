//! Manitoba's Acts and regulations, French and English, from the bilingual pages in the cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use lj_norm::text_aliases::TextAlias;
use lj_parse::{ConsolidatedArticle, MbLink};
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_doc, run_corpus_finishers, CorpusArticle, CorpusDoc};
use super::lims::hang_english;
use super::refresh::{self, Page};
use crate::config::Settings;

pub(super) const SOURCE: &str = "manitoba";
const SITE: &str = "https://web2.gov.mb.ca/laws";

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            String::from_utf8_lossy(&zstd::decode_all(&bytes[..])?).into_owned(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

/// The C.C.S.M. index and the regulations' index, then the pages each lists, for `minutes` at most.
async fn read_site(proxy: &str, cache: &Path, minutes: u64) -> Result<()> {
    let site = lj_sources::site_pages::SitePages::new(proxy, SOURCE, SITE)?;
    let mut pages = Vec::new();
    for (index, path) in [
        ("index_ccsm", "/statutes/index_ccsm.php"),
        ("regs_index", "/regs/index.php"),
    ] {
        let file = cache.join(format!("{index}.html.zst"));
        if !refresh::keep(&site, &Page::new(path.to_string(), file.clone())).await? {
            bail!("{SOURCE}: {path} answered 404");
        }
        let listed = read(&file)?.expect("an index just kept");
        pages.extend(
            lj_parse::manitoba_links(&listed)
                .into_iter()
                .filter_map(|link| match (link, index) {
                    (MbLink::Statute(name), "index_ccsm") => Some(Page::new(
                        format!("/statutes/ccsm/{name}.php?lang=en"),
                        cache.join("statutes").join(format!("{name}.html.zst")),
                    )),
                    (MbLink::Regulation(name), "regs_index") => Some(Page::new(
                        format!("/regs/current/{name}.php?lang=en"),
                        cache.join("regs").join(format!("{name}.html.zst")),
                    )),
                    _ => None,
                }),
        );
    }
    refresh::refresh(SOURCE, &site, pages, minutes).await
}

/// An Act keys on its chapter, `A2`; a regulation on its number, `73-2015`, `87-88R`.
fn key(text: &lj_parse::MbText) -> String {
    text.number.replace('/', "-").replace(' ', "")
}

fn citations(text: &lj_parse::MbText) -> (String, String) {
    match text.regulation {
        false => (
            format!("C.C.S.M. c. {}", text.number),
            format!("C.P.L.M. c. {}", text.number),
        ),
        true => (
            format!("Man. Reg. {}", text.number),
            format!("Règl. du Man. {}", text.number),
        ),
    }
}

fn clean(articles: Vec<(String, ConsolidatedArticle)>) -> Vec<(String, ConsolidatedArticle)> {
    articles
        .into_iter()
        .map(|(code, mut a)| {
            a.texte = lj_core::normalizer::normalize_chars(&a.texte);
            a.nota = a.nota.as_deref().map(lj_core::normalizer::normalize_chars);
            (code, a)
        })
        .collect()
}

fn english_under_french(
    french: &[(String, ConsolidatedArticle)],
    english: Vec<(String, ConsolidatedArticle)>,
) -> (Vec<ConsolidatedArticle>, usize) {
    let nums: HashMap<&str, &str> = french
        .iter()
        .map(|(code, a)| (code.as_str(), a.num.as_str()))
        .collect();
    let mut orphans = 0usize;
    let articles = english
        .into_iter()
        .filter_map(|(code, mut a)| match nums.get(code.as_str()) {
            Some(num) => {
                a.num = num.to_string();
                Some(a)
            }
            None => {
                orphans += 1;
                None
            }
        })
        .collect();
    (articles, orphans)
}

#[derive(Default, Debug)]
struct Counts {
    listed: usize,
    not_fetched: usize,
    unchanged: usize,
    failed: usize,
    twice: usize,
    empty: usize,
    written: usize,
    regulations: usize,
    english_only: usize,
    articles: usize,
    english: usize,
    english_orphans: usize,
}

pub(super) async fn sync(
    only: Option<&str>,
    limit: Option<usize>,
    fresh: bool,
    dry_run: bool,
    minutes: Option<u64>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let cache: PathBuf = settings.cache_dir().join(SOURCE);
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
    let mut pages = Vec::new();
    for (index, wanted) in [("index_ccsm", "statutes"), ("regs_index", "regs")] {
        let page = read(&cache.join(format!("{index}.html.zst")))?
            .ok_or_else(|| anyhow!("{SOURCE}: no {index} in the cache"))?;
        pages.extend(
            lj_parse::manitoba_links(&page)
                .into_iter()
                .map(|link| match link {
                    MbLink::Statute(name) => ("statutes", name),
                    MbLink::Regulation(name) => ("regs", name),
                })
                .filter(|(folder, _)| *folder == wanted),
        );
    }
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    for (folder, name) in pages {
        if limit.is_some_and(|l| counts.written >= l) {
            break;
        }
        counts.listed += 1;
        let Some(page) = read(&cache.join(folder).join(format!("{name}.html.zst")))? else {
            counts.not_fetched += 1;
            continue;
        };
        let text = match lj_parse::manitoba_text(&page) {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!(publisher = SOURCE, folder, name, error = %e, "manitoba text unread");
                counts.failed += 1;
                continue;
            }
        };
        let key = key(&text);
        if only.is_some_and(|o| o != key) {
            continue;
        }
        if let Some(other) = seen.insert(key.clone(), name.clone()) {
            tracing::warn!(
                publisher = SOURCE,
                key,
                name,
                first = other,
                "a text listed twice"
            );
            counts.twice += 1;
            continue;
        }
        let checksum = xxhash_rust::xxh3::xxh3_64(&[name.as_bytes(), page.as_bytes()].concat());
        if visits
            .get(&key)
            .is_some_and(|v| v.content_checksum == checksum)
        {
            counts.unchanged += 1;
            continue;
        }
        let (french, english) = (clean(text.french.clone()), clean(text.english.clone()));
        let english_only = french.is_empty();
        let (primary, hung) = match english_only {
            true => (
                english.into_iter().map(|(_, a)| a).collect::<Vec<_>>(),
                None,
            ),
            false => {
                let hung = (!english.is_empty()).then(|| english_under_french(&french, english));
                (french.into_iter().map(|(_, a)| a).collect(), hung)
            }
        };
        if primary.is_empty() {
            tracing::warn!(
                publisher = SOURCE,
                key,
                name,
                "manitoba text without a section"
            );
            counts.empty += 1;
            continue;
        }
        let uid = format!("CA-MB/{key}");
        let (citation, citation_fr) = citations(&text);
        let (name_shown, citation_shown) = match (&text.name_fr, english_only) {
            (Some(name_fr), false) => (name_fr.as_str(), citation_fr.as_str()),
            _ => (text.name.as_str(), citation.as_str()),
        };
        let place = match name_shown.contains("Manitoba") {
            true => "",
            false => " (Manitoba)",
        };
        let named = format!("{name_shown}{place}");
        let title = format!("{named}, {citation_shown}");
        let mut aliases = vec![
            TextAlias::number(&citation),
            TextAlias::number(&citation_fr),
        ];
        if !text.regulation {
            aliases.push(TextAlias::title("en", &text.name));
            aliases.extend(text.name_fr.as_deref().map(|n| TextAlias::title("fr", n)));
        }
        counts.articles += primary.len();
        counts.regulations += usize::from(text.regulation);
        counts.english_only += usize::from(english_only);
        counts.english += usize::from(hung.is_some());
        counts.english_orphans += hung.as_ref().map_or(0, |(_, orphans)| *orphans);
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid.as_str(),
            title = title.as_str(),
            articles = primary.len(),
            english = hung.as_ref().map(|(a, _)| a.len()),
            "manitoba text read"
        );
        let doc = CorpusDoc {
            text_uid: uid.clone(),
            source: SOURCE.to_string(),
            jurisdiction: "CA".to_string(),
            title,
            title_key: Some(named),
            nature: match text.regulation {
                false => "loi",
                true => "reglement",
            }
            .to_string(),
            translation: "officiel".to_string(),
            source_url: Some(match folder {
                "statutes" => format!("{SITE}/statutes/ccsm/{name}.php"),
                _ => format!("{SITE}/regs/current/{name}.php"),
            }),
            source_asof: Some(text.asof.clone().unwrap_or_else(|| read_on.to_string())),
            source_upstream_url: None,
            date_texte: None,
            effect_date: None,
            detect_abrogation: true,
            num_prefix_agnostic: false,
            articles: primary
                .into_iter()
                .map(|a| CorpusArticle {
                    num: a.num,
                    num_key: None,
                    texte: Some(a.texte),
                    texte_original: None,
                    lang_original: None,
                    translation: None,
                    nota: a.nota,
                    versions: None,
                    title_path: a.title_path,
                })
                .collect(),
            links: Vec::new(),
        };
        let Some(pool) = &pool else {
            counts.written += 1;
            continue;
        };
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        load_doc(&repo, &doc, read_on, SOURCE, &mut publie_targets).await?;
        let rows: Vec<(&str, &TextAlias)> = aliases.iter().map(|a| (uid.as_str(), a)).collect();
        repo.put_text_aliases(&[&uid], &rows)
            .await
            .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
        if let Some((articles, _)) = hung {
            hang_english(&repo, &uid, articles, checksum).await?;
        }
        repo.put_norm_visits(SOURCE, &[(key.clone(), checksum)])
            .await
            .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
        counts.written += 1;
    }
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "manitoba cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}
