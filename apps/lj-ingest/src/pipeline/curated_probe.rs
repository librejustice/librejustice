//! The sources curated texts were cut from, fetched again each night: a page or PDF whose bytes
//! changed since the last probe holds texts to curate again.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use lj_sources::curated::CuratedClient;
use tracing::{info, warn};
use xxhash_rust::xxh3::xxh3_64;

use crate::config::Settings;

const SOURCES: &str = include_str!("../../data/curated_sources.tsv");

pub async fn probe_curated() -> Result<()> {
    let settings = Settings::from_env()?;
    let client = CuratedClient::new(&settings.egress_proxy)?;
    let path = settings.state_dir.join("ingest").join("curated-probe.tsv");
    let mut seen: HashMap<String, String> = match std::fs::read_to_string(&path) {
        Ok(s) => s
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(url, hash)| (url.to_string(), hash.to_string()))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(e) => return Err(e).with_context(|| path.display().to_string()),
    };
    let mut texts: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for line in SOURCES.lines() {
        let (uid, url) = line
            .split_once('\t')
            .with_context(|| format!("curated_sources.tsv: {line:?}"))?;
        texts.entry(url).or_default().push(uid);
    }
    let mut kept = BTreeMap::new();
    let (mut unchanged, mut moved, mut first, mut missing, mut failed) = (0, 0, 0, 0, 0);
    for (url, uids) in &texts {
        match client.body(url).await {
            Ok(Some(body)) => {
                let hash = format!("{:016x}", xxh3_64(&body));
                match seen.remove(*url) {
                    None => first += 1,
                    Some(old) if old == hash => unchanged += 1,
                    Some(_) => {
                        moved += 1;
                        warn!(url, texts = ?uids, "curated source moved: curate its texts again");
                    }
                }
                kept.insert(*url, hash);
            }
            Ok(None) => {
                missing += 1;
                warn!(url, texts = ?uids, "curated source answers 404");
            }
            Err(e) => {
                failed += 1;
                warn!(url, texts = ?uids, error = %e, "curated source unreachable");
            }
        }
        if let Some(old) = seen.remove(*url) {
            kept.entry(url).or_insert(old);
        }
    }
    let tmp = path.with_extension("tsv.tmp");
    std::fs::create_dir_all(path.parent().context("state dir")?)?;
    std::fs::write(
        &tmp,
        kept.iter()
            .map(|(url, hash)| format!("{url}\t{hash}\n"))
            .collect::<String>(),
    )?;
    std::fs::rename(&tmp, &path)?;
    info!(
        sources = texts.len(),
        unchanged, moved, first, missing, failed, "curated sources probed"
    );
    Ok(())
}
