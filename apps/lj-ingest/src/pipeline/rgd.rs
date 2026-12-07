//! `load-rgd`: the Conseil d'État's and the Tribunal des conflits' decisions of the Revue générale
//! du droit, from the posts kept under the state dir; `merge-rgd-twins`: the decisions a second post
//! of one decision created apart, and the posts carrying another decision's text.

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
use lj_store::repository::{DecisionRepository, ElectedCaseName, SOURCE_TWIN_CONTAINMENT};

use crate::case_names::add_short_keys;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// A post under 200 characters holds a file's link and no text; the shortest decision holds 456.
const MIN_TEXT_CHARS: usize = 200;

/// The share a `day` pair's loser must hold in its keeper, below the 0.8 of a docket pair: of the
/// six docketless pairs read by hand, an anonymised post holds its named twin at 0.745.
const DAY_TWIN_CONTAINMENT: f64 = 0.7;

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

/// Merges each decision the Revue générale du droit alone holds into the decision the reviewed
/// `pairs` file names beside it, `<keeper> <loser>` a line, when both share court, day and a
/// docket key and the loser's text is held in the keeper's; retires each post a
/// `retire <source_uid> <holder>` line names, whose text is the holder's decision, until the post
/// changes. A pair an earlier run merged has its keeper's fields fused again, so a run stopped
/// before its end is replayed whole. Writes nothing unless `apply`.
pub async fn merge_rgd_twins(pairs: &Path, apply: bool) -> Result<()> {
    let listed = fs::read_to_string(pairs).with_context(|| format!("{}", pairs.display()))?;
    let (mut twins, mut misplaced) = (Vec::new(), Vec::new());
    for line in listed.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let id = |f: &str| {
            f.parse::<i64>()
                .with_context(|| format!("pairs line {line:?}"))
        };
        match fields[..] {
            ["day", keeper, loser] => twins.push((id(keeper)?, id(loser)?, true)),
            ["retire", uid, holder] => misplaced.push((
                uid.to_string(),
                id(holder)?,
            )),
            [keeper, loser] => twins.push((id(keeper)?, id(loser)?, false)),
            _ => bail!("pairs line {line:?}: `<keeper> <loser>`, `day <keeper> <loser>` or `retire <source_uid> <holder>` expected"),
        }
    }
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let (mut merged, mut merged_before, mut retired, mut refused) =
        (0usize, 0usize, 0usize, 0usize);
    let mut keepers = Vec::new();
    for (keeper, loser, by_day) in twins {
        let floor = if by_day {
            DAY_TWIN_CONTAINMENT
        } else {
            SOURCE_TWIN_CONTAINMENT
        };
        match repo.twin_containment(keeper, loser, "rgd", by_day).await? {
            Some(c) if c >= floor => {
                if apply {
                    repo.absorb_into(loser, keeper).await?;
                    keepers.push(keeper);
                }
                tracing::info!(
                    keeper,
                    loser,
                    containment = c,
                    by_day,
                    apply,
                    "merge-rgd-twins: merged"
                );
                merged += 1;
            }
            None if repo.absorbed(keeper, loser, "rgd").await? => {
                if apply {
                    keepers.push(keeper);
                }
                tracing::info!(
                    keeper,
                    loser,
                    by_day,
                    apply,
                    "merge-rgd-twins: merged before"
                );
                merged_before += 1;
            }
            c => {
                tracing::warn!(keeper, loser, containment = ?c, by_day, "merge-rgd-twins: refused");
                refused += 1;
            }
        }
    }
    for (uid, holder) in misplaced {
        if !repo.held_elsewhere(&uid, holder, "rgd").await? {
            tracing::warn!(uid, holder, "merge-rgd-twins: retirement refused");
            refused += 1;
            continue;
        }
        if apply {
            repo.expire_provenance(&uid).await?;
        }
        tracing::info!(uid, holder, apply, "merge-rgd-twins: retired");
        retired += 1;
    }
    super::reextract::fuse_written(&repo, &keepers).await?;
    tracing::warn!(
        merged,
        merged_before,
        retired,
        refused,
        apply,
        "merge-rgd-twins: done"
    );
    Ok(())
}
