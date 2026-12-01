//! The CADA's avis, conseils and sanctions: its data.gouv file, then the cada.fr pages it lacks.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use lj_core::decision::Decision;
use lj_parse::{
    cada_listing, cada_page_record, cada_record_number, cada_source_fields, cada_text,
    FromSourceFields,
};
use lj_pg::db::Connection;
use lj_sources::cada::{fetch_latest, for_each_record, prune_older, written_marker, CadaClient};
use lj_store::repository::DecisionRepository;
use serde_json::Value;

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, BATCH_SIZE,
};

/// The shortest avis of the file holds 327 characters; below this a row is a withdrawal note.
const MIN_TEXT_CHARS: usize = 200;

/// Five listing pages held 50 avis over nine months of séances on 30/11/2026, the reach a page
/// published late is still caught at.
const DAILY_PAGES: usize = 5;

/// The file if new, then the site newest first to a listing page held whole past the first
/// five, all with `full`.
pub async fn sync_cada(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let mut counts = IngestCounts::default();
    sync_file(&settings, &conn, &mut counts).await?;
    sync_site(&settings, &conn, full, &mut counts).await?;
    tracing::info!(
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        "cada"
    );
    Ok(())
}

async fn sync_file(
    settings: &Settings,
    conn: &Connection,
    counts: &mut IngestCounts,
) -> Result<()> {
    let dir = settings.paths().cada();
    let proxy = settings.egress_proxy.clone();
    let publication = {
        let dir = dir.clone();
        tokio::task::spawn_blocking(move || fetch_latest(&dir, &proxy)).await??
    };
    let marker = written_marker(&publication);
    if marker.exists() {
        tracing::info!(file = %publication.display(), "cada: publication already written");
        return Ok(());
    }
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(BATCH_SIZE);
    let reader = {
        let publication = publication.clone();
        tokio::task::spawn_blocking(move || {
            for_each_record(&publication, |record| {
                tx.blocking_send(record).map_err(|_| {
                    lj_sources::error::SourceError::Invalid("cada: the writer stopped".into())
                })
            })
        })
    };
    let mut batch = Vec::new();
    let (mut rows, mut without_text) = (0usize, 0usize);
    while let Some(record) = rx.recv().await {
        rows += 1;
        let number = cada_record_number(&record)
            .ok_or_else(|| anyhow!("cada row without a number: {}", record["Numéro de dossier"]))?;
        if !holds_an_avis(&record) {
            without_text += 1;
            continue;
        }
        batch.push(candidate(&number, &record)?);
        if batch.len() >= BATCH_SIZE {
            drain_batch(
                conn,
                std::mem::take(&mut batch),
                IngestMode::MissingHash,
                counts,
            )
            .await?;
        }
    }
    reader.await??;
    drain_batch(conn, batch, IngestMode::MissingHash, counts).await?;
    std::fs::write(&marker, "")?;
    prune_older(&dir, &publication)?;
    tracing::info!(file = %publication.display(), rows, without_text, "cada: file written");
    Ok(())
}

async fn sync_site(
    settings: &Settings,
    conn: &Connection,
    full: bool,
    counts: &mut IngestCounts,
) -> Result<()> {
    let client = CadaClient::new(&settings.egress_proxy)?;
    let repo = DecisionRepository::new(conn);
    let mut seen = HashSet::new();
    let mut batch = Vec::new();
    let (mut pages, mut listed, mut read, mut without_text) = (0usize, 0usize, 0usize, 0usize);
    for page in 1.. {
        let listing = cada_listing(&client.listing(page).await?);
        pages = page;
        let numbers: Vec<String> = listing
            .numbers
            .into_iter()
            .filter(|n| seen.insert(n.clone()))
            .collect();
        listed += numbers.len();
        let uids: Vec<String> = numbers.iter().map(|n| format!("cada/{n}")).collect();
        let known = repo.known_source_uids(&uids).await?;
        let fresh: Vec<&String> = numbers
            .iter()
            .zip(&uids)
            .filter(|(_, uid)| !known.contains(*uid))
            .map(|(n, _)| n)
            .collect();
        let last = (fresh.is_empty() && !full && page >= DAILY_PAGES)
            || listing.total.is_none_or(|total| page * 10 >= total);
        for number in fresh {
            let Some(html) = client.page(number).await? else {
                tracing::warn!(number, "cada: a listed avis has no page");
                continue;
            };
            read += 1;
            match cada_page_record(&html) {
                Some(record) if holds_an_avis(&record) => batch.push(candidate(number, &record)?),
                _ => {
                    without_text += 1;
                    tracing::warn!(number, "cada: a page without an avis");
                }
            }
        }
        if batch.len() >= BATCH_SIZE {
            drain_batch(
                conn,
                std::mem::take(&mut batch),
                IngestMode::MissingHash,
                counts,
            )
            .await?;
        }
        if last {
            break;
        }
    }
    drain_batch(conn, batch, IngestMode::MissingHash, counts).await?;
    tracing::info!(pages, listed, read, without_text, "cada: site read");
    Ok(())
}

fn holds_an_avis(record: &Value) -> bool {
    cada_text(record).is_some_and(|t| t.chars().count() >= MIN_TEXT_CHARS)
}

fn candidate(number: &str, record: &Value) -> Result<Candidate> {
    let uid = format!("cada/{number}");
    let source_fields = cada_source_fields(record);
    let text = cada_text(record).unwrap_or_default();
    Ok(Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(&serde_json::to_vec(record)?),
        decision: Decision::from_source_fields(text, &source_fields, &uid),
        prebuilt_source_fields: Some(source_fields),
        prebuilt_extracted: None,
        raw_payload: Vec::new(),
        payload_format: "json".to_string(),
        write_mode: super::WriteMode::Full,
        passages: true,
        distinct: false,
    })
}
