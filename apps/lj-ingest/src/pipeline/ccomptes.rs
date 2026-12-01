//! The financial courts' rulings: the ccomptes.fr pages its sitemap dates anew, each ruling's PDF.

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use lj_core::decision::Decision;
use lj_parse::{
    ccomptes_docket, ccomptes_document_pdf, ccomptes_page, ccomptes_sitemap,
    ccomptes_source_fields, ccomptes_url, financial_court, reflow_page_text, FromSourceFields,
};
use lj_sources::ccomptes::CcomptesClient;
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

use super::batch::drain_batch;
use super::cnda::pdf_has_text_layer;
use super::europe::europe_pool;
use super::visits;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// The sitemap dated about ten pages a day in November 2026; two weeks of them cover a missed run.
const DAILY_DAYS: i64 = 14;

/// Pages visited between two writes of the visits, about four minutes of reading.
const CHECKPOINT: usize = 200;

/// Pages failing in a row that stop the run: one page the site answers 500 for does not.
const FAILED_IN_A_ROW: usize = 10;

fn visited_path(settings: &Settings) -> PathBuf {
    settings.state_dir.join("ingest/ccomptes/visited.json")
}

enum Visit {
    Ruling(Box<Candidate>),
    Other,
    Gone,
    Unplaced,
    NoFile,
    Scan,
}

#[derive(Default)]
struct Tally {
    rulings: usize,
    other: usize,
    gone: usize,
    unplaced: usize,
    no_file: usize,
    scans: usize,
    failed: usize,
}

impl Tally {
    fn count(&mut self, visit: &Visit) {
        match visit {
            Visit::Ruling(_) => self.rulings += 1,
            Visit::Other => self.other += 1,
            Visit::Gone => self.gone += 1,
            Visit::Unplaced => self.unplaced += 1,
            Visit::NoFile => self.no_file += 1,
            Visit::Scan => self.scans += 1,
        }
    }
}

async fn visit(client: &CcomptesClient, url: &str) -> Result<Visit> {
    let Some(html) = client.page(url).await? else {
        return Ok(Visit::Gone);
    };
    let Some(page) = ccomptes_page(&html) else {
        return Ok(Visit::Other);
    };
    let Some(document) = page.ruling() else {
        return Ok(Visit::Other);
    };
    if financial_court(&page.issuer).is_none() {
        tracing::warn!(
            url,
            issuer = page.issuer,
            "ccomptes: a ruling of no known court"
        );
        return Ok(Visit::Unplaced);
    }
    let pdf = if document.href.ends_with(".pdf") {
        Some(document.href.clone())
    } else {
        client
            .page(&ccomptes_url(&document.href))
            .await?
            .and_then(|html| ccomptes_document_pdf(&html))
    };
    let Some(pdf) = pdf else {
        tracing::warn!(
            url,
            document = document.href,
            "ccomptes: a ruling without its file"
        );
        return Ok(Visit::NoFile);
    };
    let Some(bytes) = client
        .file(&ccomptes_url(&pdf))
        .await?
        .and_then(|bytes| lj_sources::pdf::served(&pdf, bytes))
    else {
        return Ok(Visit::NoFile);
    };
    let raw = {
        let bytes = bytes.clone();
        tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&bytes)).await??
    };
    if !pdf_has_text_layer(&raw) {
        return Ok(Visit::Scan);
    }
    let text = reflow_page_text(&raw);
    let docket = ccomptes_docket(document, &text);
    let source_fields = ccomptes_source_fields(&page, document, url, &pdf, docket.as_deref());
    let uid = format!("ccomptes/{}", page.node);
    Ok(Visit::Ruling(Box::new(Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(&bytes),
        decision: Decision::from_source_fields(&text, &source_fields, &uid),
        prebuilt_source_fields: Some(source_fields),
        prebuilt_extracted: None,
        raw_payload: Vec::new(),
        payload_format: "pdf".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    })))
}

/// Visits the pages the sitemap dated in the last two weeks (ever with `full`) and not visited since.
pub async fn sync_ccomptes(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = CcomptesClient::new(&settings.egress_proxy)?;
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn)
        .court_site_lock("ccomptes")
        .await?
    {
        tracing::info!("ccomptes: another run holds the lock");
        return Ok(());
    }
    let listed = ccomptes_sitemap(&client.sitemap().await?);
    let path = visited_path(&settings);
    let mut visited = visits::read(&path)?;
    let since = (chrono::Utc::now() - chrono::Duration::days(DAILY_DAYS))
        .format("%Y-%m-%d")
        .to_string();
    let due: Vec<&(String, String)> = listed
        .iter()
        .filter(|(url, lastmod)| {
            visited.get(url) != Some(lastmod) && (full || lastmod.as_str() >= since.as_str())
        })
        .collect();
    tracing::info!(
        listed = listed.len(),
        due = due.len(),
        "ccomptes: sitemap read"
    );
    let mut tally = Tally::default();
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();
    let mut in_a_row = 0;
    for (i, (url, lastmod)) in due.iter().enumerate() {
        let read = match visit(&client, url).await {
            Ok(read) => {
                in_a_row = 0;
                read
            }
            Err(e) => {
                in_a_row += 1;
                tally.failed += 1;
                tracing::warn!(url, error = %e, "ccomptes: page not read, asked again next run");
                if in_a_row >= FAILED_IN_A_ROW {
                    bail!("ccomptes: {in_a_row} pages in a row not read, last: {e}");
                }
                continue;
            }
        };
        tally.count(&read);
        if let Visit::Ruling(candidate) = read {
            batch.push(*candidate);
        }
        visited.insert(url.clone(), lastmod.clone());
        if batch.len() >= BATCH_SIZE || (i + 1) % CHECKPOINT == 0 {
            let full_batch = std::mem::take(&mut batch);
            drain_batch(&conn, full_batch, IngestMode::MissingHash, &mut counts).await?;
            visits::write(&path, &visited)?;
        }
    }
    drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    visits::write(&path, &visited)?;
    tracing::warn!(
        listed = listed.len(),
        due = due.len(),
        rulings = tally.rulings,
        other = tally.other,
        gone = tally.gone,
        unplaced = tally.unplaced,
        no_file = tally.no_file,
        scans = tally.scans,
        failed = tally.failed,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "ccomptes sync done"
    );
    Ok(())
}
