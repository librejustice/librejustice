//! `load-rgd`: the Conseil d'État's and the Tribunal des conflits' decisions of the Revue générale
//! du droit, from the posts kept under the state dir.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use lj_core::case_names::case_name_key;
use lj_core::decision::Decision;
use lj_parse::{
    rgd_head, rgd_post, rgd_source_fields, rgd_source_uid, rgd_text, FromSourceFields, RgdRefused,
};
use lj_store::repository::{DecisionRepository, ElectedCaseName};

use crate::case_names::add_short_keys;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// A post under 200 characters holds a file's link and no text; the shortest decision holds 456.
const MIN_TEXT_CHARS: usize = 200;

/// Every `<prefix>*.json` under `dir/<sub>`, in name order.
fn pages(dir: &Path, sub: &str, prefix: &str) -> Result<Vec<Vec<Value>>> {
    let mut paths: Vec<_> = fs::read_dir(dir.join(sub))
        .with_context(|| format!("{}/{sub}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".json"))
        })
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| serde_json::from_slice(&fs::read(p)?).with_context(|| format!("{}", p.display())))
        .collect()
}

/// Writes the Conseil d'État and Tribunal des conflits decisions of the pull under `dir`, then
/// names the decisions they fall on under the writer `rgd`.
pub async fn load_rgd(dir: &Path, dry_run: bool) -> Result<()> {
    let slugs: HashMap<i64, String> = pages(dir, "api/taxonomies", "juridiction-p")?
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t["id"].as_i64()?, t["slug"].as_str()?.to_string())))
        .collect();
    let rows: Vec<Value> = pages(dir, "api/decisions", "p")?
        .into_iter()
        .flatten()
        .collect();
    if rows.is_empty() {
        bail!("no post under {}", dir.display());
    }
    let mut refused: BTreeMap<&str, usize> = BTreeMap::new();
    let mut candidates = Vec::new();
    let mut names: Vec<(String, String)> = Vec::new();
    for row in &rows {
        let post = rgd_post(row, |id| slugs.get(&id).cloned()).map_err(|e| anyhow!(e))?;
        let head = match rgd_head(&post.title, &post.terms) {
            Ok(head) => head,
            Err(RgdRefused::OtherCourt) => {
                *refused.entry("other_court").or_default() += 1;
                continue;
            }
            Err(RgdRefused::NoDate) => {
                tracing::warn!(
                    post = post.id,
                    title = post.title,
                    "rgd: a title without a day"
                );
                *refused.entry("no_date").or_default() += 1;
                continue;
            }
        };
        let text = rgd_text(&post.html);
        if text.chars().count() < MIN_TEXT_CHARS {
            *refused.entry("no_text").or_default() += 1;
            continue;
        }
        let uid = rgd_source_uid(post.id);
        if let Some(name) = &head.name {
            names.push((uid.clone(), name.clone()));
        }
        let source_fields = rgd_source_fields(&post, &head);
        candidates.push(Candidate {
            decision_id: None,
            public_id: generate_public_id(),
            content_checksum: content_checksum(&serde_json::to_vec(
                &json!({"fields": source_fields, "text": text}),
            )?),
            decision: Decision::from_source_fields(&text, &source_fields, &uid),
            prebuilt_source_fields: Some(source_fields),
            prebuilt_extracted: None,
            raw_payload: Vec::new(),
            payload_format: "html".to_string(),
            write_mode: WriteMode::Full,
            passages: true,
            distinct: false,
        });
    }
    tracing::warn!(
        posts = rows.len(),
        decisions = candidates.len(),
        named = names.len(),
        refused = ?refused,
        "rgd: pull read"
    );
    if dry_run {
        return Ok(());
    }

    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let mut counts = IngestCounts::default();
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    for candidate in candidates {
        batch.push(candidate);
        if batch.len() >= BATCH_SIZE {
            drain_batch(
                &conn,
                std::mem::take(&mut batch),
                IngestMode::MissingHash,
                &mut counts,
            )
            .await?;
        }
    }
    drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;

    let repo = DecisionRepository::new(&conn);
    let uids: Vec<String> = names.iter().map(|(uid, _)| uid.clone()).collect();
    let states = repo.find_ingest_states(&uids).await?;
    let mut by_decision: BTreeMap<i64, ElectedCaseName> = BTreeMap::new();
    for (uid, name) in &names {
        let Some(state) = states.get(uid) else {
            continue;
        };
        let key = case_name_key(name);
        if key.is_empty() {
            continue;
        }
        let entry = by_decision
            .entry(state.id)
            .or_insert_with(|| ElectedCaseName {
                decision_id: state.id,
                name: Some(name.clone()),
                keys: Vec::new(),
                source: "rgd",
            });
        if !entry.keys.contains(&key) {
            entry.keys.push(key);
        }
    }
    let short_refused = add_short_keys(&repo, &mut by_decision).await?;
    let elected: Vec<ElectedCaseName> = by_decision.into_values().collect();
    let changed = repo.put_case_names(&elected).await?;
    tracing::warn!(
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        held = counts.held,
        copies = counts.copies,
        errors = counts.errors,
        named = elected.len(),
        names_changed = changed,
        short_keys_refused = short_refused,
        "rgd: loaded"
    );
    Ok(())
}
