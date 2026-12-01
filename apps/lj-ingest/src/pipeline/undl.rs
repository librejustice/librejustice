//! The UN Digital Library: the treaty bodies' views and decisions, the WGAD's opinions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::Datelike;
use serde_json::json;

use lj_parse::{
    parse_un_document, un_documents, un_names, un_source_uid, undl_records, MarcRecord, UnDocument,
    UnParsed, UN_BODIES,
};
use lj_sources::undl::{UndlClient, PAGE};
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::legilux_rulings::{read_visited, write_visited};
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

fn visited_path(settings: &Settings) -> PathBuf {
    settings.state_dir.join("ingest/undl/visited.json")
}

/// What a visit read: the record, its revision and the file.
fn stamp(document: &UnDocument, url: &str) -> String {
    format!("{}|{}|{url}", document.record, document.revision)
}

#[derive(Default)]
struct Tally {
    texts: usize,
    read: usize,
    short: usize,
    missing: usize,
    refused: usize,
    by_body: BTreeMap<&'static str, usize>,
}

/// A file's text and the checksum of its bytes, from the cache once read.
async fn file_text(
    client: &UndlClient,
    cache: &Path,
    url: &str,
) -> Result<Option<(String, String)>> {
    let name = url
        .trim_start_matches("https://digitallibrary.un.org/record/")
        .replace('/', "_");
    let path = cache.join(format!("{name}.json"));
    if let Ok(raw) = std::fs::read(&path) {
        let held: serde_json::Value = serde_json::from_slice(&raw)?;
        if let (Some(checksum), Some(text)) = (held["checksum"].as_str(), held["text"].as_str()) {
            return Ok(Some((checksum.to_string(), text.to_string())));
        }
    }
    let Some(bytes) = client.file(url).await? else {
        return Ok(None);
    };
    let checksum = content_checksum(&bytes);
    let text =
        tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&bytes)).await??;
    std::fs::create_dir_all(cache)?;
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({ "checksum": checksum, "text": text }))?,
    )?;
    Ok(Some((checksum, text)))
}

fn candidate(parsed: UnParsed, checksum: &str) -> Candidate {
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: checksum.to_string(),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: None,
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: "pdf".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    }
}

/// Every record of the bodies' documents from `since` on, one query per body and year.
async fn listing(client: &UndlClient, since: Option<i16>) -> Result<Vec<MarcRecord>> {
    let year = i16::try_from(chrono::Utc::now().year()).expect("the year fits i16");
    let mut records = Vec::new();
    for body in &UN_BODIES {
        for y in since.unwrap_or(body.since).max(body.since)..=year {
            let mut from = 1;
            loop {
                let xml = client.search(&body.query(y), from).await?;
                let page =
                    undl_records(&xml).map_err(|e| anyhow!("undl {} {y}: {e}", body.code))?;
                let full = page.len() >= PAGE;
                records.extend(page);
                if !full {
                    break;
                }
                from += PAGE;
            }
        }
    }
    Ok(records)
}

/// Reads the documents of this year and the last not yet visited or changed since, every year with `full`.
pub async fn sync_undl(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = UndlClient::new(&settings.egress_proxy)?;
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.court_site_lock("undl").await? {
        tracing::info!("undl: another run holds the lock");
        return Ok(());
    }
    let since = (!full).then(|| i16::try_from(chrono::Utc::now().year() - 1).expect("fits i16"));
    let records = listing(&client, since).await?;
    let (documents, skipped) = un_documents(&records);
    let cache = settings.cache_dir().join("undl");
    let path = visited_path(&settings);
    let mut visited = read_visited(&path)?;
    let mut tally = Tally::default();
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();

    for document in &documents {
        let stamps: Vec<(String, String)> = document
            .files
            .iter()
            .map(|(lang, url)| (un_source_uid(&document.key, lang), stamp(document, url)))
            .collect();
        tally.texts += stamps.len();
        if !full
            && stamps
                .iter()
                .all(|(uid, seen)| visited.get(uid) == Some(seen))
        {
            continue;
        }
        let mut texts: Vec<(&'static str, String)> = Vec::new();
        let mut checksums: BTreeMap<&'static str, String> = BTreeMap::new();
        for (lang, url) in &document.files {
            match file_text(&client, &cache, url).await? {
                Some((checksum, text)) => {
                    checksums.insert(lang, checksum);
                    texts.push((lang, text));
                }
                None => tally.missing += 1,
            }
        }
        match parse_un_document(document, &texts) {
            Ok(parsed) => {
                tally.short += texts.len() - parsed.len();
                tally.read += parsed.len();
                *tally.by_body.entry(document.body.code).or_default() += parsed.len();
                for p in parsed {
                    let lang = if p.source_fields["lang"] == "fra" {
                        "fr"
                    } else {
                        "en"
                    };
                    batch.push(candidate(p, &checksums[lang]));
                }
            }
            Err(e) => {
                tracing::warn!(symbol = document.key, error = %e, "undl document refused");
                tally.refused += 1;
            }
        }
        visited.extend(stamps);
        if batch.len() >= BATCH_SIZE {
            let full_batch = std::mem::take(&mut batch);
            drain_batch(&conn, full_batch, IngestMode::MissingHash, &mut counts).await?;
            write_visited(&path, &visited)?;
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    write_visited(&path, &visited)?;
    let named = repo.write_jurisdiction_names(&un_names()).await?;
    tracing::warn!(
        records = records.len(),
        documents = documents.len(),
        skipped = ?skipped,
        texts = tally.texts,
        read = tally.read,
        by_body = ?tally.by_body,
        short = tally.short,
        missing = tally.missing,
        refused = tally.refused,
        named,
        created = counts.created,
        updated = counts.updated,
        skipped_rows = counts.skipped,
        errors = counts.errors,
        "undl sync done"
    );
    Ok(())
}
