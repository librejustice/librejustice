//! `load-lebon`: the Recueil des arrêts du Conseil d'État of 1848 to 1954, cut from Gallica's OCR.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::json;

use lj_core::decision::Decision;
use lj_parse::{
    lebon_decisions, lebon_description, lebon_is_tables, lebon_pagination, lebon_source_fields,
    lebon_source_uid, lebon_views, FromSourceFields, LebonCourt,
};

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// A head the Recueil prints without its text, as the espèces of a group decided alike: 194 of the
/// 96,356 heads of 1848-1954 hold under 100 characters past their bracket.
const MIN_BODY_CHARS: usize = 100;

#[derive(Deserialize)]
struct Volume {
    year: i16,
    ark: String,
    views: usize,
    first: u32,
    last: u32,
}

/// The volumes another scan of the same tome holds: of two with one description and overlapping
/// pages, the one with fewer views.
fn rescanned(dir: &Path, volumes: &[Volume]) -> Result<HashSet<String>> {
    let mut by_description: BTreeMap<String, Vec<&Volume>> = BTreeMap::new();
    for v in volumes {
        let Ok(file) = fs::File::open(dir.join(format!("texte/{}.texteBrut.html", v.ark))) else {
            continue;
        };
        let mut head = Vec::new();
        file.take(1 << 16).read_to_end(&mut head)?;
        if let Some(d) = lebon_description(&String::from_utf8_lossy(&head)) {
            by_description.entry(d).or_default().push(v);
        }
    }
    Ok(by_description
        .values()
        .flat_map(|group| {
            group.iter().filter(|a| {
                group.iter().any(|b| {
                    a.ark != b.ark
                        && a.first <= b.last
                        && b.first <= a.last
                        && (a.views, &a.ark) < (b.views, &b.ark)
                })
            })
        })
        .map(|v| v.ark.clone())
        .collect())
}

/// Cuts the listed volumes, or `arks` alone, and writes their decisions; a dry run writes `cut/<ark>.jsonl`.
pub async fn load_lebon(dir: &Path, arks: &[String], dry_run: bool) -> Result<()> {
    let listing = dir.join("listing/volumes.json");
    let volumes: Vec<Volume> = serde_json::from_slice(
        &fs::read(&listing).with_context(|| listing.display().to_string())?,
    )?;
    let volumes: Vec<Volume> = volumes
        .into_iter()
        .filter(|v| arks.is_empty() || arks.contains(&v.ark))
        .collect();
    if volumes.is_empty() {
        bail!("no volume under {}", listing.display());
    }
    let rescanned = rescanned(dir, &volumes)?;
    if dry_run {
        fs::create_dir_all(dir.join("cut"))?;
    }
    let pool = if dry_run {
        None
    } else {
        Some(europe_pool().await?)
    };
    let conn = match &pool {
        Some(p) => Some(p.get().await.map_err(|e| anyhow!("pool.get: {e}"))?),
        None => None,
    };
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    let mut counts = IngestCounts::default();
    let mut total = 0usize;
    for volume in &volumes {
        if rescanned.contains(&volume.ark) {
            *skipped.entry("rescanned").or_default() += 1;
            continue;
        }
        let texte = dir.join(format!("texte/{}.texteBrut.html", volume.ark));
        let Ok(html) = fs::read_to_string(&texte) else {
            *skipped.entry("not_fetched").or_default() += 1;
            continue;
        };
        let description = lebon_description(&html).unwrap_or_default();
        if lebon_is_tables(&description) {
            *skipped.entry("tables").or_default() += 1;
            continue;
        }
        let xml =
            fs::read_to_string(dir.join(format!("pagination/{}.pagination.xml", volume.ark)))?;
        let pages = lebon_pagination(&xml).map_err(|e| anyhow!("{}: {e}", volume.ark))?;
        let views = lebon_views(&html, &pages);
        let year = description
            .get(..4)
            .and_then(|y| y.parse().ok())
            .unwrap_or(volume.year);
        let mut decisions = lebon_decisions(&views, year);
        let heads = decisions.len();
        decisions.retain(|d| {
            d.text
                .get(d.head_len..)
                .is_some_and(|body| body.trim().chars().count() >= MIN_BODY_CHARS)
        });
        *skipped.entry("head_only").or_default() += heads - decisions.len();
        if decisions.is_empty() {
            tracing::warn!(
                ark = volume.ark,
                description,
                "lebon: a volume without a decision"
            );
            *skipped.entry("no_decision").or_default() += 1;
            continue;
        }
        let mut uids = HashSet::new();
        let mut unnumbered_on_view: BTreeMap<usize, usize> = BTreeMap::new();
        let mut candidates = Vec::with_capacity(decisions.len());
        for d in &decisions {
            let rank = unnumbered_on_view.entry(d.view).or_default();
            if d.numbers.is_empty() {
                *rank += 1;
            }
            let base = lebon_source_uid(&volume.ark, d, *rank);
            let mut uid = base.clone();
            let mut n = 1;
            while !uids.insert(uid.clone()) {
                n += 1;
                uid = format!("{base}-{n}");
            }
            candidates.push((uid, lebon_source_fields(&volume.ark, d), d));
        }
        let tc = decisions
            .iter()
            .filter(|d| d.court == LebonCourt::Tc)
            .count();
        let numbered = decisions.iter().filter(|d| !d.numbers.is_empty()).count();
        let named = decisions.iter().filter(|d| d.name.is_some()).count();
        tracing::warn!(
            ark = volume.ark,
            year,
            description,
            decisions = decisions.len(),
            tc,
            numbered,
            named,
            "lebon: volume cut"
        );
        total += decisions.len();

        if dry_run {
            let mut out = fs::File::create(dir.join(format!("cut/{}.jsonl", volume.ark)))?;
            for (uid, fields, d) in &candidates {
                serde_json::to_writer(
                    &mut out,
                    &json!({"uid": uid, "fields": fields, "text": d.text}),
                )?;
                out.write_all(b"\n")?;
            }
            continue;
        }
        let conn = conn.as_ref().expect("a connection outside a dry run");
        let mut batch = Vec::with_capacity(BATCH_SIZE);
        for (uid, source_fields, d) in candidates {
            let checksum = content_checksum(&serde_json::to_vec(
                &json!({"fields": source_fields, "text": d.text}),
            )?);
            batch.push(Candidate {
                decision_id: None,
                public_id: generate_public_id(),
                content_checksum: checksum,
                decision: Decision::from_source_fields(&d.text, &source_fields, &uid),
                prebuilt_source_fields: Some(source_fields),
                prebuilt_extracted: None,
                raw_payload: Vec::new(),
                payload_format: "text".to_string(),
                write_mode: WriteMode::Full,
                passages: true,
                distinct: false,
            });
            if batch.len() >= BATCH_SIZE {
                drain_batch(
                    conn,
                    std::mem::take(&mut batch),
                    IngestMode::MissingHash,
                    &mut counts,
                )
                .await?;
            }
        }
        drain_batch(conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    tracing::warn!(
        volumes = volumes.len(),
        decisions = total,
        skipped = ?skipped,
        created = counts.created,
        updated = counts.updated,
        unchanged = counts.skipped,
        held = counts.held,
        copies = counts.copies,
        errors = counts.errors,
        "lebon: done"
    );
    Ok(())
}
