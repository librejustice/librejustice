//! HUDOC ESC: the European Committee of Social Rights' decisions on collective complaints.

use std::path::PathBuf;

use anyhow::{anyhow, Result};

use lj_parse::{esc_listing, esc_source_uid, parse_esc_decision, EscDecision, EscText};
use lj_sources::cedh::HudocClient;
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::{europe_pool, write_europe_names};
use super::legilux_rulings::{read_visited, write_visited};
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

fn visited_path(settings: &Settings) -> PathBuf {
    settings.state_dir.join("ingest/hudoc-esc/visited.json")
}

/// What a visit read: the documents of a text and the day HUDOC dates it.
fn stamp(decision: &EscDecision, text: &EscText) -> String {
    let mut ids = vec![text.id()];
    ids.extend(text.opinions.iter().map(String::as_str));
    format!(
        "{}|{}",
        ids.join(","),
        decision.date.as_deref().unwrap_or_default()
    )
}

#[derive(Default)]
struct Tally {
    texts: usize,
    read: usize,
    refused: usize,
    deferred: usize,
}

/// The bodies of a text's document and opinions, `None` while HUDOC serves one of them empty.
async fn bodies(client: &HudocClient, text: &EscText) -> Result<Option<(String, Vec<String>)>> {
    let body = client.body_text(text.id()).await?;
    if body.trim().is_empty() {
        return Ok(None);
    }
    let mut opinions = Vec::with_capacity(text.opinions.len());
    for id in &text.opinions {
        let opinion = client.body_text(id).await?;
        if opinion.trim().is_empty() {
            return Ok(None);
        }
        opinions.push(opinion);
    }
    Ok(Some((body, opinions)))
}

fn candidate(
    decision: &EscDecision,
    text: &EscText,
    body: &str,
    opinions: &[String],
) -> Result<Candidate> {
    let parsed = parse_esc_decision(decision, text, body, opinions)?;
    let mut payload = serde_json::to_vec(&text.document)?;
    payload.extend_from_slice(parsed.decision.texte_integral_raw.as_bytes());
    Ok(Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(&payload),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: None,
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: "html".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    })
}

/// Reads the texts never visited and those whose documents changed since, every one with `full`.
pub async fn sync_ceds(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = HudocClient::esc(&settings.egress_proxy)?.with_body_cache(settings.cache_dir());
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn)
        .court_site_lock("hudoc-esc")
        .await?
    {
        tracing::info!("hudoc esc: another run holds the lock");
        return Ok(());
    }
    let rows = client.esc_documents().await?;
    let listing = esc_listing(&rows);
    let path = visited_path(&settings);
    let mut visited = read_visited(&path)?;
    let mut tally = Tally::default();
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();

    for decision in &listing.decisions {
        for text in &decision.texts {
            tally.texts += 1;
            let uid = esc_source_uid(&decision.key, text.lang);
            let seen = stamp(decision, text);
            if !full && visited.get(&uid) == Some(&seen) {
                continue;
            }
            let Some((body, opinions)) = bodies(&client, text).await? else {
                tally.deferred += 1;
                continue;
            };
            match candidate(decision, text, &body, &opinions) {
                Ok(candidate) => {
                    tally.read += 1;
                    batch.push(candidate);
                }
                Err(e) => {
                    tracing::warn!(uid, error = %e, "hudoc esc text refused");
                    tally.refused += 1;
                }
            }
            visited.insert(uid, seen);
            if batch.len() >= BATCH_SIZE {
                let full_batch = std::mem::take(&mut batch);
                drain_batch(&conn, full_batch, IngestMode::MissingHash, &mut counts).await?;
                write_visited(&path, &visited)?;
            }
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    write_visited(&path, &visited)?;
    write_europe_names().await?;
    tracing::warn!(
        documents = rows.len(),
        decisions = listing.decisions.len(),
        texts = tally.texts,
        copies = listing.copies,
        loose_opinions = listing.loose_opinions,
        others = ?listing.others,
        read = tally.read,
        refused = tally.refused,
        deferred = tally.deferred,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "hudoc esc sync done"
    );
    Ok(())
}
