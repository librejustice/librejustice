//! The scanned pages of the local acts read by the OCR, after the recueils' queue.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use futures::stream::StreamExt;
use lj_bucket::{key, Bucket};
use lj_store::repository::{DecisionRepository, LocalActLock, LocalActRead, LocalActScanned};

use super::hold;
use crate::config::Settings;
use crate::ocr::{self, Ocr};
use crate::pipeline::page_layer::{full_body, layer_body, ABOVE_FOOTER};

const QUEUE_BATCH: i64 = 50;
/// Acts the OCR reads at once.
const WIDTH: usize = 8;
const PAUSE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Default)]
struct Counts {
    acts: usize,
    read: usize,
    pages: usize,
    failed: usize,
}

/// Reads the acts awaiting the OCR newest first, or every page of the acts listed in `ids`, one
/// id a line; stops after `max_pages` pages sent or `minutes`.
pub async fn ocr_actes(
    ids: Option<&Path>,
    max_pages: Option<usize>,
    minutes: Option<u64>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.archive()?;
    let Some(conn) = hold(&settings, LocalActLock::Ocr).await? else {
        return Ok(());
    };
    let repo = DecisionRepository::new(&conn);
    if !repo.raa_ocr_queue(1, false).await?.is_empty() {
        tracing::info!("actes: the recueils' scans are read first");
        return Ok(());
    }
    let Some(reader) = Ocr::tenants_or_warn(&repo, "").await? else {
        return Ok(());
    };
    let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
    let budget = AtomicUsize::new(max_pages.unwrap_or(usize::MAX));
    let mut c = Counts::default();
    let mut listed = match ids {
        Some(path) => {
            let ids = std::fs::read_to_string(path)?
                .lines()
                .filter_map(|l| l.split('\t').next())
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.trim().parse::<i64>())
                .collect::<Result<Vec<_>, _>>()?;
            Some(repo.local_act_scanned(&ids).await?)
        }
        None => None,
    };
    loop {
        let queue = match listed.take() {
            Some(acts) => acts,
            None if ids.is_some() => break,
            None => repo.local_act_ocr_queue(QUEUE_BATCH).await?,
        };
        if queue.is_empty() {
            break;
        }
        let stop = AtomicBool::new(false);
        let mut reads = futures::stream::iter(queue)
            .take_while(|_| {
                futures::future::ready(
                    !stop.load(Ordering::Relaxed)
                        && !deadline.is_some_and(|d| Instant::now() >= d)
                        && budget.load(Ordering::Relaxed) > 0,
                )
            })
            .map(|act| read_act(&repo, &bucket, &reader, act, deadline, &budget))
            .buffer_unordered(WIDTH);
        let mut failed = false;
        while let Some(read) = reads.next().await {
            let (ok, one) = read?;
            c.acts += one.acts;
            c.read += one.read;
            c.pages += one.pages;
            if !ok {
                c.failed += 1;
                stop.store(true, Ordering::Relaxed);
                failed = true;
            }
        }
        drop(reads);
        reader.park_spent(&repo).await?;
        if deadline.is_some_and(|d| Instant::now() >= d) || budget.load(Ordering::Relaxed) == 0 {
            break;
        }
        if failed {
            if reader.spent() {
                tracing::warn!("actes: every OCR key is spent, the scans wait for the next run");
                break;
            }
            tracing::warn!(pause_s = PAUSE.as_secs(), "actes: OCR paused");
            let wake = Instant::now() + PAUSE;
            if ids.is_some() {
                tracing::warn!("actes: the OCR failed on a listed act, the rest of the list waits");
                break;
            }
            tokio::time::sleep_until(deadline.map_or(wake, |d| d.min(wake)).into()).await;
        }
    }
    tracing::info!(
        acts = c.acts,
        read = c.read,
        pages = c.pages,
        failed = c.failed,
        "actes: OCR"
    );
    Ok(())
}

/// False when the OCR failed: the act keeps the pages read so far and stays in the queue.
async fn read_act(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    reader: &Ocr,
    act: LocalActScanned,
    deadline: Option<Instant>,
    budget: &AtomicUsize,
) -> Result<(bool, Counts)> {
    let mut c = Counts::default();
    let file = key::acte(act.id, act.pdf_checksum);
    let at = key::acte_pages(act.id, act.pdf_checksum);
    let (Some(pdf), Some(packed)) = (bucket.get(&file).await?, bucket.get_zstd(&at).await?) else {
        tracing::warn!(url = %act.url, %file, "actes: the PDF or its pages are not in the bucket");
        repo.local_act_close(act.id, "unreadable", 200, Some(act.pdf_checksum))
            .await?;
        return Ok((true, c));
    };
    let mut pages: Vec<Option<String>> = serde_json::from_slice(&packed)?;
    if pages.len() != act.page_count as usize
        || act.ocr_pages.iter().any(|&n| n < 1 || n > act.page_count)
    {
        bail!(
            "actes {}: {} pages kept for {}",
            act.url,
            pages.len(),
            act.page_count
        );
    }
    let mut missing: Vec<u32> = act.ocr_pages.iter().map(|&n| n as u32).collect();
    let mut ok = true;
    let mut sent = 0;
    while !missing.is_empty() {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        let n = missing.len().min(ocr::BATCH);
        if budget
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(n)
            })
            .is_err()
        {
            budget.store(0, Ordering::Relaxed);
            break;
        }
        let numbers: Vec<u32> = missing[..n].to_vec();
        match reader
            .read_pages(&pdf, &numbers, &act.url, ABOVE_FOOTER)
            .await
        {
            Ok(answers) => {
                for (&page, answer) in numbers.iter().zip(&answers) {
                    if let Some(answer) = answer {
                        ocr::keep(bucket, &key::ocr_page(&file, page), answer).await?;
                    }
                    pages[page as usize - 1] =
                        Some(answer.as_ref().map(ocr::markdown).unwrap_or_default());
                }
                missing.drain(..n);
                sent += n;
            }
            Err(e) => {
                tracing::warn!(url = %act.url, error = %e, "actes: OCR failed");
                ok = false;
                break;
            }
        }
    }
    c.acts = 1;
    c.pages = sent;
    if sent > 0 || act.ocr_pages.is_empty() {
        bucket.put_zstd(&at, &serde_json::to_vec(&pages)?).await?;
        let body = match full_body(&pages) {
            Some(body) => {
                c.read = 1;
                body
            }
            None => layer_body(
                &pages
                    .iter()
                    .map(|p| p.as_deref().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("\u{c}"),
            ),
        };
        let ocr_pages: Vec<i32> = missing.iter().map(|&n| n as i32).collect();
        repo.local_act_read(&LocalActRead {
            id: act.id,
            pdf_checksum: act.pdf_checksum,
            page_count: act.page_count,
            ocr_pages: &ocr_pages,
            body: &body,
        })
        .await?;
    }
    Ok((ok, c))
}
