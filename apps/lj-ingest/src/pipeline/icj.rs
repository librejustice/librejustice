//! The International Court of Justice: its case pages, and the PDFs staged from them by hand.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

use lj_bucket::{key, Bucket};
use lj_parse::{
    icj_case, icj_case_numbers, icj_listed, icj_names, icj_source_uid, parse_icj_decision, IcjCase,
    IcjFile, IcjParsed,
};
use lj_sources::icj::IcjClient;
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::legilux_rulings::{read_visited, write_visited};
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

const BUCKET_PREFIX: &str = "icj/";

fn page_path(pages: &Path, number: u32, lang: &str) -> PathBuf {
    pages.join(format!("{number}.{lang}.html"))
}

/// Every case page held, read with its French twin.
fn held_cases(pages: &Path) -> Result<Vec<IcjCase>> {
    let mut numbers: Vec<u32> = Vec::new();
    if pages.exists() {
        for entry in std::fs::read_dir(pages)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(n) = name.strip_suffix(".en.html").and_then(|n| n.parse().ok()) {
                numbers.push(n);
            }
        }
    }
    numbers.sort_unstable();
    numbers
        .into_iter()
        .map(|n| {
            let english = std::fs::read_to_string(page_path(pages, n, "en"))?;
            let french = std::fs::read_to_string(page_path(pages, n, "fr")).ok();
            Ok(icj_case(n, &english, french.as_deref()))
        })
        .collect()
}

/// The cases to read: all with `full`, else those of listed decisions no held page carries.
async fn cases_to_read(client: &IcjClient, held: &[IcjCase], full: bool) -> Result<BTreeSet<u32>> {
    if full {
        let mut all = BTreeSet::new();
        for list in ["/list-of-all-cases", "/pending-cases"] {
            all.extend(icj_case_numbers(&client.page(list).await?));
        }
        if all.is_empty() {
            bail!("icj: the case lists link no case");
        }
        return Ok(all);
    }
    let known: HashSet<&str> = held
        .iter()
        .flat_map(|c| c.decisions.iter().map(|d| d.key.as_str()))
        .collect();
    Ok(icj_listed(&client.page("/decisions").await?)
        .into_iter()
        .filter(|(key, _)| !known.contains(key.as_str()))
        .map(|(_, case)| case)
        .collect())
}

/// A held PDF: a staged one is put to the bucket as it came, then leaves the state dir.
async fn held_pdf(
    bucket: &Bucket,
    local: &Path,
    kept: &mut HashSet<String>,
    name: &str,
) -> Result<Vec<u8>> {
    let at = key::icj(name);
    let path = local.join(name);
    if path.exists() {
        let pdf = std::fs::read(&path)?;
        bucket.put(&at, pdf.clone()).await?;
        std::fs::remove_file(&path)?;
        kept.insert(at);
        return Ok(pdf);
    }
    let pdf = bucket
        .get(&at)
        .await?
        .ok_or_else(|| anyhow!("icj: {at} listed in the bucket, absent from it"))?;
    Ok(pdf.to_vec())
}

fn candidate(parsed: IcjParsed, checksum: String) -> Candidate {
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: checksum,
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

#[derive(Default)]
struct Tally {
    decisions: usize,
    time_limits: usize,
    texts: usize,
    unchanged: usize,
    read: usize,
    refused: usize,
    wanted_decisions: BTreeSet<String>,
}

/// Reads the case pages due, writes the PDFs to stage, loads each text whose held files changed.
pub async fn sync_icj(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = IcjClient::new(&settings.egress_proxy)?;
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.court_site_lock("icj").await? {
        tracing::info!("icj: another run holds the lock");
        return Ok(());
    }
    let pages = settings.cache_dir().join("icj/cases");
    let staged = settings.state_dir.join("ingest/icj");
    let held = held_cases(&pages)?;
    let read = cases_to_read(&client, &held, full).await?;
    std::fs::create_dir_all(&pages)?;
    std::fs::create_dir_all(&staged)?;
    for number in &read {
        let english = client.page(&format!("/case/{number}")).await?;
        let french = client.page(&format!("/fr/affaire/{number}")).await?;
        std::fs::write(page_path(&pages, *number, "en"), english)?;
        std::fs::write(page_path(&pages, *number, "fr"), french)?;
    }
    let cases = if read.is_empty() {
        held
    } else {
        held_cases(&pages)?
    };

    let local = staged.join("pdf");
    let bucket = settings.bucket()?;
    let mut kept: HashSet<String> = bucket.keys(BUCKET_PREFIX).await?.into_iter().collect();
    let kept_before = kept.len();
    let visited_path = staged.join("visited.json");
    let mut visited = read_visited(&visited_path)?;
    let mut wanted: BTreeMap<String, String> = BTreeMap::new();
    let mut tally = Tally::default();
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();
    for case in &cases {
        for decision in &case.decisions {
            if decision.fixes_time_limits() {
                tally.time_limits += 1;
                continue;
            }
            tally.decisions += 1;
            for lang in ["fr", "en"] {
                let mut present: Vec<&IcjFile> = Vec::new();
                for file in decision.files_in(lang) {
                    if local.join(&file.name).exists() || kept.contains(&key::icj(&file.name)) {
                        present.push(file);
                    } else {
                        wanted.insert(file.name.clone(), file.url.clone());
                        tally.wanted_decisions.insert(decision.key.clone());
                    }
                }
                if !present.iter().any(|f| decision.files.contains(f)) {
                    continue;
                }
                tally.texts += 1;
                let uid = icj_source_uid(&decision.key, lang);
                let stamp = present
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join("|");
                if !full && visited.get(&uid) == Some(&stamp) {
                    tally.unchanged += 1;
                    continue;
                }
                let mut bytes: Vec<u8> = Vec::new();
                let mut texts: Vec<(&IcjFile, String)> = Vec::new();
                for file in present {
                    let pdf = held_pdf(&bucket, &local, &mut kept, &file.name).await?;
                    bytes.extend_from_slice(&pdf);
                    let text = tokio::task::spawn_blocking(move || {
                        lj_sources::pdf::pdftotext_extract(&pdf)
                    })
                    .await??;
                    texts.push((file, text));
                }
                match parse_icj_decision(case, decision, lang, &texts) {
                    Ok(parsed) => {
                        tally.read += 1;
                        batch.push(candidate(parsed, content_checksum(&bytes)));
                    }
                    Err(e) => {
                        tracing::warn!(key = decision.key, lang, error = %e, "icj text refused");
                        tally.refused += 1;
                    }
                }
                visited.insert(uid, stamp);
                if batch.len() >= BATCH_SIZE {
                    let full_batch = std::mem::take(&mut batch);
                    drain_batch(&conn, full_batch, IngestMode::MissingHash, &mut counts).await?;
                    write_visited(&visited_path, &visited)?;
                }
            }
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    write_visited(&visited_path, &visited)?;
    let list: String = wanted
        .iter()
        .map(|(name, url)| format!("{name}\t{url}\n"))
        .collect();
    std::fs::write(staged.join("wanted.tsv"), list)?;
    let named = repo.write_jurisdiction_names(&icj_names()).await?;
    tracing::warn!(
        cases = cases.len(),
        pages_read = read.len(),
        decisions = tally.decisions,
        time_limit_orders = tally.time_limits,
        texts = tally.texts,
        unchanged = tally.unchanged,
        read = tally.read,
        refused = tally.refused,
        to_stage_decisions = tally.wanted_decisions.len(),
        to_stage_pdfs = wanted.len(),
        in_bucket = kept.len(),
        moved_to_bucket = kept.len() - kept_before,
        named,
        created = counts.created,
        updated = counts.updated,
        skipped_rows = counts.skipped,
        errors = counts.errors,
        "icj sync done, the PDFs to stage listed in ingest/icj/wanted.tsv for mise run icj-stage"
    );
    Ok(())
}
