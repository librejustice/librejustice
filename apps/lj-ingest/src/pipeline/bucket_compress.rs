//! Every object neither zstd nor a format that compresses itself, put again by zstd at
//! `<key>.zst` and renamed in the rows naming it; a page served in place of a PDF, deleted.

use std::collections::{BTreeMap, HashSet};

use anyhow::{anyhow, bail, Result};
use futures::{stream, StreamExt, TryStreamExt};
use lj_bucket::Bucket;
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

const HEADS: usize = 64;
const REWRITES: usize = 8;

#[derive(Default)]
struct Tally {
    objects: usize,
    before: usize,
    after: usize,
}

pub async fn bucket_compress(apply: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.archive()?;
    let keys = bucket.keys("").await?;
    let held: HashSet<&str> = keys.iter().map(String::as_str).collect();
    let unread: Vec<&String> = keys.iter().filter(|k| !k.ends_with(".zst")).collect();
    let read = unread.len();
    let mut found: Vec<String> = stream::iter(unread)
        .map(|key| {
            let bucket = &bucket;
            async move {
                let head = bucket.get_head(key, 8).await?;
                Ok::<_, anyhow::Error>((!lj_bucket::compressed(&head)).then(|| key.clone()))
            }
        })
        .buffer_unordered(HEADS)
        .try_filter_map(|key| async move { Ok(key) })
        .try_collect()
        .await?;
    found.sort();
    let (pages, found): (Vec<String>, Vec<String>) =
        found.into_iter().partition(|k| k.ends_with(".pdf"));
    for key in &pages {
        let bytes = bucket
            .get(key)
            .await?
            .ok_or_else(|| anyhow!("{key}: gone from the bucket"))?;
        let Ok(text) = std::str::from_utf8(&bytes) else {
            bail!("{key}: neither a PDF nor text");
        };
        let text: String = text.trim().chars().take(80).collect();
        tracing::warn!(
            key,
            text,
            "bucket-compress: a page its source served in place of a PDF"
        );
    }
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for key in &found {
        *by_kind.entry(kind(key)).or_default() += 1;
    }
    tracing::info!(
        objects = keys.len(),
        read,
        uncompressed = found.len(),
        ?by_kind,
        pages = pages.len(),
        apply,
        "bucket-compress: the objects neither zstd nor a format that compresses itself"
    );
    if !apply {
        return Ok(());
    }
    for key in &pages {
        bucket.delete(key).await?;
    }
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let (repo, held) = (&repo, &held);
    let (tally, beside, renamed) = stream::iter(&found)
        .map(|key| {
            let bucket = &bucket;
            async move {
                let to = format!("{key}.zst");
                let sizes = match held.contains(to.as_str()) {
                    true => None,
                    false => Some(rewrite(bucket, key, &to).await?),
                };
                let renamed = match key.starts_with("juradm/") {
                    true => repo.rename_juradm_site_file(key, &to).await?,
                    false => 0,
                };
                bucket.delete(key).await?;
                Ok::<_, anyhow::Error>((kind(key), sizes, renamed))
            }
        })
        .buffer_unordered(REWRITES)
        .try_fold(
            (BTreeMap::<String, Tally>::new(), 0, 0),
            |(mut tally, mut beside, renamed), (kind, sizes, rows)| async move {
                match sizes {
                    Some((before, after)) => {
                        let t = tally.entry(kind).or_default();
                        t.objects += 1;
                        t.before += before;
                        t.after += after;
                    }
                    None => beside += 1,
                }
                Ok((tally, beside, renamed + rows))
            },
        )
        .await?;
    for (kind, t) in &tally {
        tracing::info!(
            kind,
            objects = t.objects,
            mb_before = t.before / 1_000_000,
            mb_after = t.after / 1_000_000,
            "bucket-compress: put again by zstd"
        );
    }
    tracing::info!(
        objects = found.len(),
        already_beside = beside,
        rows_renamed = renamed,
        pages_deleted = pages.len(),
        "bucket-compress: done, each original deleted"
    );
    Ok(())
}

/// Puts the object at `from` by zstd at `to` and reads it back; its size before and after.
async fn rewrite(bucket: &Bucket, from: &str, to: &str) -> Result<(usize, usize)> {
    let bytes = bucket
        .get(from)
        .await?
        .ok_or_else(|| anyhow!("{from}: gone from the bucket"))?;
    bucket.put_zstd(to, &bytes).await?;
    let packed = bucket
        .get(to)
        .await?
        .ok_or_else(|| anyhow!("{to}: absent from the bucket after its put"))?;
    if zstd::decode_all(&*packed)? != bytes {
        bail!("{to}: does not read back as {from}");
    }
    Ok((bytes.len(), packed.len()))
}

/// The top folder and the extension, `jort/*.md`.
fn kind(key: &str) -> String {
    let top = key.split('/').next().unwrap_or_default();
    let name = key.rsplit('/').next().unwrap_or_default();
    match name.split_once('.') {
        Some((_, ext)) => format!("{top}/*.{ext}"),
        None => format!("{top}/*"),
    }
}
