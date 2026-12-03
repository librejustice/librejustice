//! Joined STJ Diário da Justiça deliveries, produced by overlay/ingest/judiciary/replay.py.
use std::io::{BufRead, BufReader};
use std::path::Path;

use anyhow::{ensure, Context, Result};
use lj_core::decision::Decision;
use lj_parse::{FromSourceFields, SiteParsed};
use serde::Deserialize;
use serde_json::{json, Value};

use super::batch::drain_batch;
use super::court_sites::parsed_candidate;
use super::europe::europe_pool;
use super::{Candidate, IngestCounts, IngestMode, BATCH_SIZE};

#[derive(Deserialize)]
struct Record {
    metadata: Value,
    html: String,
    archive_url: String,
    member_sha256: String,
}

fn candidate(record: Record) -> Result<Candidate> {
    let metadata = &record.metadata;
    let id = metadata["SeqDocumento"].as_u64().context("SeqDocumento")?;
    let docket = metadata["processo"].as_str().context("processo")?;
    let published = metadata["dataPublicacao"]
        .as_str()
        .context("dataPublicacao")?;
    chrono::NaiveDate::parse_from_str(published, "%Y-%m-%d")?;
    ensure!(
        record
            .archive_url
            .starts_with("https://dadosabertos.web.stj.jus.br/dataset/"),
        "expected an STJ dataset URL"
    );
    let text = lj_parse::html_text(&record.html);
    ensure!(
        !text.is_empty() && !docket.trim().is_empty(),
        "missing decision text or docket"
    );
    let court = lj_parse::site_court("stj-br").expect("STJ court registered");
    let fields = json!({
        "court": court.code, "lang": "por", "id": id.to_string(), "numbers": [docket],
        "url_site": record.archive_url, "member": format!("{id}.txt"),
        "member_sha256": record.member_sha256, "listing": metadata,
    });
    let decision = Decision::from_source_fields(&text, &fields, &format!("stj-br/{id}"));
    parsed_candidate(
        SiteParsed {
            decision,
            source_fields: fields,
            court,
        },
        false,
    )
}

pub async fn load_stj(path: &Path, dry_run: bool) -> Result<()> {
    let conn = if dry_run {
        None
    } else {
        Some(europe_pool().await?.get().await?)
    };
    let mut batch = Vec::new();
    let mut counts = IngestCounts::default();
    let mut read = 0;
    for line in BufReader::new(std::fs::File::open(path)?).lines() {
        let row = candidate(serde_json::from_str(&line?)?)
            .with_context(|| format!("{} line {}", path.display(), read + 1))?;
        read += 1;
        if let Some(conn) = &conn {
            batch.push(row);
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
    }
    if let Some(conn) = &conn {
        if !batch.is_empty() {
            drain_batch(conn, batch, IngestMode::MissingHash, &mut counts).await?;
        }
    }
    ensure!(counts.errors == 0, "STJ import errors: {counts:?}");
    tracing::info!(read, dry_run, ?counts, "STJ delivery processed");
    Ok(())
}
