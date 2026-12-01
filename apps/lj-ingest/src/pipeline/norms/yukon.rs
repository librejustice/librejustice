//! Yukon's Acts and regulations, from the listing and the bilingual consolidations in the cache.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::Utc;
use lj_norm::text_aliases::TextAlias;
use lj_parse::ConsolidatedArticle;
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_doc, run_corpus_finishers, CorpusArticle, CorpusDoc};
use super::lims::hang_english;
use crate::config::Settings;

pub(super) const SOURCE: &str = "yukon";
const SITE: &str = "https://laws.yukon.ca/cms/images/LEGISLATION";

fn listing(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            String::from_utf8_lossy(&zstd::decode_all(&bytes[..])?).into_owned(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

/// An Act keys on its legislation number, `2002-0133`; a regulation, numbered in the same series, on `R-1980-0303`.
fn key(listed: &lj_parse::YkListed) -> String {
    match listed.regulation {
        true => format!("R-{}", listed.number),
        false => listed.number.clone(),
    }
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
    listed: usize,
    not_fetched: usize,
    unchanged: usize,
    failed: usize,
    empty: usize,
    written: usize,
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
    let mut listed = Vec::new();
    for letter in 'A'..='Z' {
        if let Some(page) = listing(&cache.join("listing").join(format!("{letter}.html.zst")))? {
            listed.extend(lj_parse::yukon_listing(&page));
        }
    }
    let mut seen = HashSet::new();
    listed.retain(|l| seen.insert(key(l)));
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    for text in listed {
        if limit.is_some_and(|l| counts.written >= l) {
            break;
        }
        let key = key(&text);
        if only.is_some_and(|o| o != key) {
            continue;
        }
        counts.listed += 1;
        let Ok(pdf) = std::fs::read(cache.join("pdf").join(&text.path)) else {
            counts.not_fetched += 1;
            continue;
        };
        let checksum = xxhash_rust::xxh3::xxh3_64(&[text.path.as_bytes(), &pdf].concat());
        if visits
            .get(&key)
            .is_some_and(|v| v.content_checksum == checksum)
        {
            counts.unchanged += 1;
            continue;
        }
        let xml = tokio::task::spawn_blocking(move || {
            let xml = lj_sources::pdf::pdftohtml_xml_extract(&pdf)?;
            match xml.contains("<text ") {
                true => Ok(xml),
                false => lj_sources::pdf::pdftohtml_xml_hidden_extract(&pdf),
            }
        })
        .await
        .map_err(|e| anyhow!("{key}: pdftohtml: {e}"))??;
        let read = match lj_parse::yukon_text(&xml) {
            Ok(read) => read,
            Err(e) => {
                tracing::warn!(publisher = SOURCE, key, path = text.path, error = %e, "yukon text unread");
                counts.failed += 1;
                continue;
            }
        };
        let (french, english) = (clean(read.french), clean(read.english));
        let english_only = french.is_empty();
        let (primary, hung) = match english_only {
            true => (english, None),
            false => (french, Some(english).filter(|e| !e.is_empty())),
        };
        if primary.is_empty() {
            tracing::warn!(
                publisher = SOURCE,
                key,
                path = text.path,
                "yukon text without a section"
            );
            counts.empty += 1;
            continue;
        }
        let hung = hung.map(|english| {
            let nums: HashSet<&str> = primary.iter().map(|a| a.num.as_str()).collect();
            let (kept, orphans): (Vec<_>, Vec<_>) = english
                .into_iter()
                .partition(|a| nums.contains(a.num.as_str()));
            if !orphans.is_empty() {
                let named: Vec<&str> = orphans.iter().map(|a| a.num.as_str()).collect();
                tracing::warn!(
                    publisher = SOURCE,
                    key,
                    orphans = orphans.len(),
                    nums = named.join(" | "),
                    "english sections no french section matches"
                );
            }
            (kept, orphans.len())
        });
        let uid = format!("CA-YT/{key}");
        let place = match text.english.contains("Yukon") {
            true => "",
            false => " (Yukon)",
        };
        let named = format!("{}{place}", text.english);
        let title = match &text.citation {
            Some(citation) => format!("{named}, {citation}"),
            None => named.clone(),
        };
        let mut aliases: Vec<TextAlias> = [&text.citation, &text.citation_fr]
            .into_iter()
            .flatten()
            .map(|c| TextAlias::number(c))
            .collect();
        if !text.regulation {
            aliases.push(TextAlias::title("en", &text.english));
            aliases.extend(
                read.title_fr
                    .as_deref()
                    .filter(|t| t.chars().any(char::is_lowercase))
                    .map(|t| TextAlias::title("fr", t)),
            );
        }
        counts.articles += primary.len();
        counts.english_only += usize::from(english_only);
        counts.english += usize::from(hung.is_some());
        counts.english_orphans += hung.as_ref().map_or(0, |(_, orphans)| *orphans);
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid.as_str(),
            title = title.as_str(),
            articles = primary.len(),
            english = hung.as_ref().map(|(a, _)| a.len()),
            "yukon text read"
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
            source_url: Some(format!("{SITE}/{}", text.path)),
            source_asof: Some(
                text.commenced
                    .clone()
                    .unwrap_or_else(|| read_on.to_string()),
            ),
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
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "yukon cache loaded");
    if let (Some(pool), true) = (&pool, counts.written > 0) {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), publie_targets).await?;
    }
    Ok(())
}
