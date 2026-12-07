//! A DILA archive once applied leaves the disk for the cache bucket, and comes back for a replay.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use lj_sources::dila::{cached_dila_tarballs, tarballs_dir, DilaFond, DilaManifest};

use crate::config::Settings;

/// Moves to the cache bucket each archive of `fond` its manifest says applied.
pub async fn stash(settings: &Settings, fond: DilaFond) -> Result<()> {
    let manifest = DilaManifest::load(
        &tarballs_dir(&settings.cache_dir(), fond).with_file_name("manifest.json"),
    )?;
    let bucket = settings.cache()?;
    let (mut moved, mut bytes) = (0usize, 0u64);
    for path in cached_dila_tarballs(&settings.cache_dir(), fond)? {
        let name = file_name(&path)?;
        if !manifest.applied(fond, name) {
            continue;
        }
        let size = std::fs::metadata(&path)?.len();
        let key = lj_bucket::key::dila(fond.stock_infix(), name);
        if bucket.size(&key).await? != Some(size) {
            bucket
                .put_file(&key, &path)
                .await
                .map_err(|e| anyhow!("put {key}: {e}"))?;
        }
        std::fs::remove_file(&path)?;
        moved += 1;
        bytes += size;
    }
    if moved > 0 {
        tracing::info!(
            fond = fond.segment(),
            moved,
            bytes,
            "dila: applied archives moved to the cache bucket"
        );
    }
    Ok(())
}

/// A fund's archives in replay order. Those the cache bucket held are written back to the disk,
/// and removed from it again when the replay drops.
pub struct Replay {
    pub paths: Vec<PathBuf>,
    fetched: Vec<PathBuf>,
}

impl Drop for Replay {
    fn drop(&mut self) {
        for path in &self.fetched {
            if let Err(e) = std::fs::remove_file(path) {
                tracing::warn!(path = %path.display(), error = %e, "dila: an archive brought back stays on disk");
            }
        }
    }
}

pub async fn replay(settings: &Settings, fond: DilaFond) -> Result<Replay> {
    replay_where(settings, fond, |_| true).await
}

/// The archives of `fond` whose name `wanted` keeps, in replay order.
pub async fn replay_where(
    settings: &Settings,
    fond: DilaFond,
    wanted: impl Fn(&str) -> bool,
) -> Result<Replay> {
    let bucket = settings.cache()?;
    let mut fetched = Vec::new();
    for (key, path) in missing(settings, fond, &wanted).await? {
        bucket
            .get_file(&key, &path)
            .await
            .map_err(|e| anyhow!("get {key}: {e}"))?;
        fetched.push(path);
    }
    if !fetched.is_empty() {
        tracing::info!(
            fond = fond.segment(),
            fetched = fetched.len(),
            "dila: archives brought back from the cache bucket"
        );
    }
    let paths = cached_dila_tarballs(&settings.cache_dir(), fond)?
        .into_iter()
        .filter(|path| file_name(path).is_ok_and(&wanted))
        .collect();
    Ok(Replay { paths, fetched })
}

/// The cache bucket's keys of the archives of `fond` whose name `wanted` keeps and the disk lacks,
/// each with the path a replay writes it to.
pub async fn missing(
    settings: &Settings,
    fond: DilaFond,
    wanted: impl Fn(&str) -> bool,
) -> Result<Vec<(String, PathBuf)>> {
    let dir = tarballs_dir(&settings.cache_dir(), fond);
    std::fs::create_dir_all(&dir)?;
    let prefix = lj_bucket::key::dila(fond.stock_infix(), "");
    Ok(settings
        .cache()?
        .keys(&prefix)
        .await?
        .into_iter()
        .filter(|key| wanted(&key[prefix.len()..]))
        .map(|key| {
            let path = dir.join(&key[prefix.len()..]);
            (key, path)
        })
        .filter(|(_, path)| !path.exists())
        .collect())
}

fn file_name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("{}: no file name", path.display()))
}
