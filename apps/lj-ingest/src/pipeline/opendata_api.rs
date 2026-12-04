//! A month of the tribunaux administratifs' decisions no archive carries, loaded one by one.

use anyhow::{anyhow, Result};
use chrono::{Months, NaiveDate};
use lj_parse::{opendata_decision, opendata_hits, OpendataHit, JURADM_COURTS};
use lj_sources::opendata_api::{OpendataApiClient, OPENDATA_KINDS};
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

fn candidate(hit: &OpendataHit, raw: &[u8]) -> Option<Candidate> {
    let served = match opendata_hits(raw) {
        Ok(served) => served,
        Err(e) => {
            tracing::warn!(uid = hit.source_uid, error = ?e, "opendata answer refused");
            return None;
        }
    };
    let Some(own) = served.iter().find(|s| s.source_uid == hit.source_uid) else {
        tracing::warn!(
            uid = hit.source_uid,
            served = served.len(),
            "opendata answer lacks the listed decision"
        );
        return None;
    };
    match opendata_decision(own) {
        Ok(parsed) => Some(Candidate {
            decision_id: None,
            public_id: generate_public_id(),
            content_checksum: content_checksum(raw),
            prebuilt_source_fields: Some(parsed.source_fields),
            prebuilt_extracted: None,
            decision: parsed.decision,
            raw_payload: Vec::new(),
            payload_format: "json".to_string(),
            write_mode: WriteMode::Full,
            passages: true,
            distinct: false,
        }),
        Err(e) => {
            tracing::warn!(uid = hit.source_uid, error = ?e, "opendata decision refused");
            None
        }
    }
}

/// Loads what the TAs read in `month` (`YYYY-MM`) under no archive uid the base holds.
pub async fn opendata_by_decision(month: &str, dry_run: bool) -> Result<()> {
    let first = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d")
        .map_err(|e| anyhow!("--month {month}: {e}"))?;
    let last = (first + Months::new(1))
        .pred_opt()
        .expect("a day before a month");
    let (from, to) = (first.to_string(), last.to_string());
    let settings = Settings::from_env()?;
    let client = OpendataApiClient::new(&settings.egress_proxy)?;

    let mut listed: Vec<OpendataHit> = Vec::new();
    for court in JURADM_COURTS
        .iter()
        .filter(|c| c.jurisdiction_type() == "TA")
    {
        for kind in OPENDATA_KINDS {
            let raw = client
                .listing(court.registry_code, kind, &from, &to)
                .await?;
            let hits = opendata_hits(&raw)
                .map_err(|e| anyhow!("{} {kind} {month}: {e:?}", court.registry_code))?;
            tracing::info!(
                court = court.registry_code,
                kind,
                listed = hits.len(),
                "opendata listing"
            );
            listed.extend(hits);
        }
    }

    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let uids: Vec<String> = listed.iter().map(|h| h.source_uid.clone()).collect();
    let held = repo.known_source_uids(&uids).await?;
    let missing: Vec<&OpendataHit> = listed
        .iter()
        .filter(|h| !held.contains(&h.source_uid))
        .collect();
    if dry_run {
        tracing::warn!(
            month,
            listed = listed.len(),
            held = held.len(),
            missing = missing.len(),
            "opendata by decision, dry run: nothing fetched"
        );
        return Ok(());
    }

    let (mut fetched, mut refused) = (0usize, 0usize);
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();
    for hit in &missing {
        let raw = client.decision(&hit.file).await?;
        fetched += 1;
        match candidate(hit, &raw) {
            Some(c) => batch.push(c),
            None => refused += 1,
        }
        if batch.len() >= BATCH_SIZE {
            let full = std::mem::take(&mut batch);
            drain_batch(&conn, full, IngestMode::MissingHash, &mut counts).await?;
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    tracing::warn!(
        month,
        listed = listed.len(),
        held = held.len(),
        fetched,
        refused,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "opendata by decision done"
    );
    Ok(())
}
