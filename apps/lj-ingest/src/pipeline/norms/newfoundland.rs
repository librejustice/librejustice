//! Newfoundland and Labrador's Acts and regulations, from the House of Assembly pages in the cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use lj_norm::text_aliases::TextAlias;
use lj_parse::NlLink;
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_doc, run_corpus_finishers, CorpusArticle, CorpusDoc};
use super::refresh::{self, Page};
use crate::config::Settings;

pub(super) const SOURCE: &str = "newfoundland";
const SITE: &str = "https://www.assembly.nl.ca/Legislation/sr";

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(zstd::decode_all(&bytes[..])?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

/// The title index, then the Acts and the regulation pages it lists and the regulations those
/// list, for `minutes` at most.
async fn read_site(proxy: &str, cache: &Path, minutes: u64) -> Result<()> {
    let site = lj_sources::site_pages::SitePages::new(proxy, SOURCE, SITE)?;
    let index = cache.join("titleindex.htm.zst");
    if !refresh::keep(
        &site,
        &Page::new("/titleindex.htm".to_string(), index.clone()),
    )
    .await?
    {
        bail!("{SOURCE}: the title index answered 404");
    }
    let mut pages = Vec::new();
    for link in lj_parse::newfoundland_links(&read(&index)?.expect("an index just kept")) {
        match link {
            NlLink::Statute(name) => pages.push(Page::new(
                format!("/statutes/{name}.htm"),
                cache.join("statutes").join(format!("{name}.htm.zst")),
            )),
            NlLink::RegulationPage(n) => {
                let file = cache.join("reg").join(format!("{n}.htm.zst"));
                if let Some(listed) = read(&file)? {
                    pages.extend(
                        lj_parse::newfoundland_links(&listed)
                            .into_iter()
                            .filter_map(|link| match link {
                                NlLink::Regulation(name) => Some(Page::new(
                                    format!("/regulations/{name}.htm"),
                                    cache.join("regulations").join(format!("{name}.htm.zst")),
                                )),
                                _ => None,
                            }),
                    );
                }
                pages.push(Page::new(format!("/reg_{n}.htm"), file));
            }
            NlLink::Regulation(_) => {}
        }
    }
    refresh::refresh(SOURCE, &site, pages, minutes).await
}

/// An Act keys on its chapter, `A-14` or `1961-c51`; a regulation on its citation, `NLR-79-16`.
fn key(text: &lj_parse::NlText) -> String {
    match (text.regulation, &text.citation) {
        (true, Some(citation)) => citation.replace([' ', '/'], "-"),
        _ => text.number.replace(' ', "-"),
    }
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
    articles: usize,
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
    let index = read(&cache.join("titleindex.htm.zst"))?
        .ok_or_else(|| anyhow!("{SOURCE}: no title index in the cache"))?;
    let mut pages = Vec::new();
    let mut reg_pages = Vec::new();
    for link in lj_parse::newfoundland_links(&index) {
        match link {
            NlLink::Statute(name) => pages.push(("statutes", name)),
            NlLink::RegulationPage(n) => reg_pages.push(n),
            NlLink::Regulation(_) => {}
        }
    }
    for n in reg_pages {
        let Some(page) = read(&cache.join("reg").join(format!("{n}.htm.zst")))? else {
            continue;
        };
        pages.extend(lj_parse::newfoundland_links(&page).into_iter().filter_map(
            |link| match link {
                NlLink::Regulation(name) => Some(("regulations", name)),
                _ => None,
            },
        ));
    }
    let mut unique = HashSet::new();
    pages.retain(|p| unique.insert(p.clone()));
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    for (folder, name) in pages {
        if limit.is_some_and(|l| counts.written >= l) {
            break;
        }
        counts.listed += 1;
        let Some(page) = read(&cache.join(folder).join(format!("{name}.htm.zst")))? else {
            counts.not_fetched += 1;
            continue;
        };
        let text = match lj_parse::newfoundland_text(&page) {
            Ok(text) => text,
            Err(e) => {
                tracing::warn!(publisher = SOURCE, folder, name, error = %e, "newfoundland text unread");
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
        let checksum = xxhash_rust::xxh3::xxh3_64(&[name.as_bytes(), &page].concat());
        if visits
            .get(&key)
            .is_some_and(|v| v.content_checksum == checksum)
        {
            counts.unchanged += 1;
            continue;
        }
        if text.articles.is_empty() {
            tracing::warn!(
                publisher = SOURCE,
                key,
                name,
                "newfoundland text without a section"
            );
            counts.empty += 1;
            continue;
        }
        let articles: Vec<CorpusArticle> = text
            .articles
            .into_iter()
            .map(|a| CorpusArticle {
                num: a.num,
                num_key: None,
                texte: Some(lj_core::normalizer::normalize_chars(&a.texte)),
                texte_original: None,
                lang_original: None,
                translation: None,
                nota: a.nota.as_deref().map(lj_core::normalizer::normalize_chars),
                versions: None,
                title_path: a.title_path,
            })
            .collect();
        let uid = format!("CA-NL/{key}");
        let place = match text.name.contains("Newfoundland and Labrador") {
            true => "",
            false => " (Newfoundland and Labrador)",
        };
        let named = format!("{}{place}", text.name);
        let title = match &text.citation {
            Some(citation) => format!("{named}, {citation}"),
            None => named.clone(),
        };
        let mut aliases: Vec<TextAlias> =
            text.citation.iter().map(|c| TextAlias::number(c)).collect();
        if !text.regulation {
            aliases.push(TextAlias::title("en", &text.name));
        }
        counts.articles += articles.len();
        counts.regulations += usize::from(text.regulation);
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid.as_str(),
            title = title.as_str(),
            articles = articles.len(),
            "newfoundland text read"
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
            source_url: Some(format!("{SITE}/{folder}/{name}.htm")),
            source_asof: Some(read_on.to_string()),
            source_upstream_url: None,
            date_texte: None,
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
        let rows: Vec<(&str, &TextAlias)> = aliases.iter().map(|a| (uid.as_str(), a)).collect();
        repo.put_text_aliases(&[&uid], &rows)
            .await
            .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
        repo.put_norm_visits(SOURCE, &[(key.clone(), checksum)])
            .await
            .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
        counts.written += 1;
    }
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "newfoundland cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}
