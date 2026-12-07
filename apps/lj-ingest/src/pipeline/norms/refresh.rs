//! A province's pages kept whole in the cache, read again from its site.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{anyhow, Result};
use lj_sources::site_pages::SitePages;

/// A page's path on its site, and the file the cache keeps it in.
pub(super) struct Page {
    pub(super) path: String,
    pub(super) file: PathBuf,
}

impl Page {
    pub(super) fn new(path: String, file: PathBuf) -> Self {
        Self { path, file }
    }
}

/// Reads `page` into its file, `false` when the site answers 404.
pub(super) async fn keep(site: &SitePages, page: &Page) -> Result<bool> {
    let Some(body) = site
        .get(&page.path)
        .await
        .map_err(|e| anyhow!("{}: {e}", page.path))?
    else {
        return Ok(false);
    };
    store(&page.file, &body)?;
    Ok(true)
}

/// Writes `body` into `file`, whole or not at all.
pub(super) fn store(file: &Path, body: &[u8]) -> Result<()> {
    std::fs::create_dir_all(file.parent().expect("a cached page has a folder"))?;
    let partial = file.with_extension("part");
    std::fs::write(&partial, zstd::encode_all(body, 10)?)?;
    std::fs::rename(&partial, file)?;
    Ok(())
}

/// Reads the pages never kept, then those kept longest ago, none started past `minutes`.
pub(super) async fn refresh(
    publisher: &'static str,
    site: &SitePages,
    mut pages: Vec<Page>,
    minutes: u64,
) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(minutes * 60);
    let mut unique = HashSet::new();
    pages.retain(|p| unique.insert(p.file.clone()));
    let mut dated: Vec<(Option<SystemTime>, Page)> = pages
        .into_iter()
        .map(|p| {
            (
                std::fs::metadata(&p.file).and_then(|m| m.modified()).ok(),
                p,
            )
        })
        .collect();
    dated.sort_by_key(|(kept, _)| *kept);
    let listed = dated.len();
    let (mut new, mut again, mut missing) = (0usize, 0usize, 0usize);
    for (kept, page) in &dated {
        if Instant::now() >= until {
            break;
        }
        match (keep(site, page).await?, kept) {
            (false, _) => missing += 1,
            (true, None) => new += 1,
            (true, Some(_)) => again += 1,
        }
    }
    tracing::info!(
        publisher,
        listed,
        new,
        again,
        missing,
        left = listed - new - again - missing,
        "site pages read into the cache"
    );
    Ok(())
}
