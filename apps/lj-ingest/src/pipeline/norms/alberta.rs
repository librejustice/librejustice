//! Alberta's Acts and regulations, from the King's Printer product pages and HTML in the cache.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use chrono::Utc;
use lj_norm::text_aliases::TextAlias;
use lj_store::repository::DecisionRepository;
use regex::Regex;

use super::super::legal_corpus::{load_doc, run_corpus_finishers, CorpusArticle, CorpusDoc};
use crate::config::Settings;

pub(super) const SOURCE: &str = "alberta";
const SITE: &str = "https://kings-printer.alberta.ca";

static PRODUCT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"href="570\.cfm\?frm_isbn=([0-9X]+)&search_by=link""#).unwrap());
static ACT_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Z]-\d+(?:\.\d+)*) (RSA )?(\d{4})$").unwrap());
static REGULATION_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)/(\d{4})$").unwrap());

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(
            String::from_utf8_lossy(&zstd::decode_all(&bytes[..])?).into_owned(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

/// `A-6 RSA 2000` keys `A-6` and cites `RSA 2000, c A-6`; `230/1999` keys `230-1999` and cites `Alta Reg 230/1999`.
fn identity(number: &str, regulation: bool) -> Option<(String, String)> {
    if regulation {
        let c = REGULATION_NUMBER.captures(number)?;
        return Some((format!("{}-{}", &c[1], &c[2]), format!("Alta Reg {number}")));
    }
    let c = ACT_NUMBER.captures(number)?;
    let book = if c.get(2).is_some() { "RSA" } else { "SA" };
    Some((c[1].to_string(), format!("{book} {}, c {}", &c[3], &c[1])))
}

#[derive(Default, Debug)]
struct Counts {
    products: usize,
    not_fetched: usize,
    no_html: usize,
    not_in_force: usize,
    no_number: usize,
    listed: usize,
    html_not_fetched: usize,
    unchanged: usize,
    failed: usize,
    empty: usize,
    written: usize,
    articles: usize,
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
    let mut isbns = Vec::new();
    for letter in 'A'..='Z' {
        if let Some(listing) = read(&cache.join("listing").join(format!("{letter}.html.zst")))? {
            isbns.extend(PRODUCT.captures_iter(&listing).map(|c| c[1].to_string()));
        }
    }
    let mut unique = HashSet::new();
    isbns.retain(|i| unique.insert(i.clone()));
    let mut counts = Counts::default();
    let mut publie_targets = HashSet::new();
    let mut seen: HashMap<String, String> = HashMap::new();
    for isbn in isbns {
        if limit.is_some_and(|l| counts.written >= l) {
            break;
        }
        counts.products += 1;
        let Some(page) = read(&cache.join("product").join(format!("{isbn}.html.zst")))? else {
            counts.not_fetched += 1;
            continue;
        };
        let Some(product) = lj_parse::alberta_product(&page, &isbn) else {
            counts.no_html += 1;
            continue;
        };
        if product.status.as_deref() == Some("Not Yet in Force") {
            counts.not_in_force += 1;
            continue;
        }
        let Some((key, citation)) = product
            .number
            .as_deref()
            .and_then(|n| identity(n, product.regulation))
        else {
            tracing::warn!(publisher = SOURCE, isbn, number = ?product.number, "a product without a number");
            counts.no_number += 1;
            continue;
        };
        if only.is_some_and(|o| o != key) {
            continue;
        }
        if let Some(other) = seen.insert(key.clone(), isbn.clone()) {
            tracing::warn!(
                publisher = SOURCE,
                key,
                isbn,
                first = other,
                "a text listed twice"
            );
            continue;
        }
        counts.listed += 1;
        let Some(html) = read(&cache.join("html").join(format!("{isbn}.html.zst")))? else {
            counts.html_not_fetched += 1;
            continue;
        };
        let checksum = xxhash_rust::xxh3::xxh3_64(html.as_bytes());
        if visits
            .get(&key)
            .is_some_and(|v| v.content_checksum == checksum)
        {
            counts.unchanged += 1;
            continue;
        }
        let parsed = match lj_parse::alberta_text(&html) {
            Ok(parsed) => parsed,
            Err(e) => {
                tracing::error!(publisher = SOURCE, key, error = %e, "alberta text unread");
                counts.failed += 1;
                continue;
            }
        };
        if parsed.articles.is_empty() {
            tracing::warn!(publisher = SOURCE, key, "alberta text without a section");
            counts.empty += 1;
            continue;
        }
        let articles: Vec<CorpusArticle> = parsed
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
        let uid = format!("CA-AB/{key}");
        let place = match product.name.contains("Alberta") {
            true => "",
            false => " (Alberta)",
        };
        let named = format!("{}{place}", product.name);
        let title = format!("{named}, {citation}");
        let mut aliases = vec![TextAlias::number(&citation)];
        match (product.regulation, &parsed.regulation) {
            (true, Some(n)) => aliases.push(TextAlias::number(&format!("AR {n}"))),
            (false, _) => aliases.push(TextAlias::title("en", &product.name)),
            (true, None) => {}
        }
        counts.articles += articles.len();
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid.as_str(),
            title = title.as_str(),
            articles = articles.len(),
            "alberta text read"
        );
        let doc = CorpusDoc {
            text_uid: uid.clone(),
            source: SOURCE.to_string(),
            jurisdiction: "CA".to_string(),
            title,
            title_key: Some(named),
            nature: match product.regulation {
                false if product.name.starts_with("Code ") => "code",
                false => "loi",
                true => "reglement",
            }
            .to_string(),
            translation: "officiel".to_string(),
            source_url: Some(format!("{SITE}/{}", product.html)),
            source_asof: Some(
                parsed
                    .asof
                    .or(product.current_to)
                    .unwrap_or_else(|| read_on.to_string()),
            ),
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
    tracing::info!(publisher = SOURCE, dry_run, counts = ?counts, "alberta cache loaded");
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
    fn an_act_keys_on_its_chapter_and_a_regulation_on_its_number_and_year() {
        assert_eq!(
            identity("A-6 RSA 2000", false),
            Some(("A-6".into(), "RSA 2000, c A-6".into()))
        );
        assert_eq!(
            identity("A-13.7 2005", false),
            Some(("A-13.7".into(), "SA 2005, c A-13.7".into()))
        );
        assert_eq!(
            identity("230/1999", true),
            Some(("230-1999".into(), "Alta Reg 230/1999".into()))
        );
        assert_eq!(identity("230/1999", false), None);
    }
}
