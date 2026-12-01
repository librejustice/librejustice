//! The prefectures' recueils des actes administratifs → `raa_document`, listed
//! through Attrap, each PDF read from its prefecture, page by page.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use bytes::Bytes;
use chrono::{Days, NaiveDate, Utc};
use futures::{StreamExt, TryStreamExt};
use lj_bucket::{key, Bucket};
use lj_llm::mistral::MistralError;
use regex::Regex;

use lj_sources::raa::{self, Fetched, RaaClient};
use lj_store::repository::{
    DecisionRepository, RaaListedRow, RaaQueued, RaaRead, RaaScanned, RaaStored,
};

use super::page_layer::{
    full_body, layer, layer_body, letters, Layer, ABOVE_FOOTER, TEXT_LAYER_LETTERS,
};
use crate::config::Settings;
use crate::ocr::{self, Ocr};

/// Recueils the pass over the bucket splits at once.
const SPLIT_WIDTH: usize = 8;
const LIST_WINDOW_DAYS: u64 = 7;
const QUEUE_BATCH: i64 = 200;
const MAX_PACE: Duration = Duration::from_secs(120);
const REFUSAL_PAUSE: Duration = Duration::from_secs(45 * 60);
const CALM_BEFORE_PACE_RESET: Duration = Duration::from_secs(60 * 60);
const MAX_REFUSALS: u32 = 4;
const MAX_TRANSPORT_ERRORS: u32 = 10;
const OCR_PAUSE: Duration = Duration::from_secs(10 * 60);
const OCR_IDLE: Duration = Duration::from_secs(60);
/// Recueils the OCR reads at once: one at a time sent a call every 5 to 9 s, ~100 pages a
/// minute, under the 50 each account takes.
const OCR_WIDTH: usize = 8;

#[derive(Debug, Default)]
struct FetchCounts {
    fetched: usize,
    read: usize,
    awaiting_ocr: usize,
    gone: usize,
    unreadable: usize,
    refused: usize,
    failed: usize,
}

#[derive(Debug, Default)]
struct OcrCounts {
    read: usize,
    pages: usize,
    failed: usize,
}

pub async fn sync_raa(
    since: Option<NaiveDate>,
    pace: Duration,
    minutes: Option<u64>,
    list_only: bool,
    backlog: bool,
    ocr_only: bool,
) -> Result<()> {
    let settings = Settings::from_env()?;
    if settings.egress_proxy.is_empty() {
        bail!("LIBREJUSTICE_EGRESS_PROXY is empty: the recueils are read through the egress proxy");
    }
    let client = RaaClient::new(
        &settings.egress_proxy,
        (!settings.page_gateway.is_empty()).then(|| settings.page_gateway.clone()),
    )?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.raa_lock().await? {
        tracing::info!("raa: another run holds the lock");
        return Ok(());
    }

    let today = Utc::now().date_naive();
    let since = since.unwrap_or(today - Days::new(14));
    if !ocr_only {
        list(&repo, &client, since, today).await?;
    }
    if !list_only {
        let bucket = settings.bucket()?;
        let ocr = Ocr::from_pool(&repo).await?;
        if ocr.is_none() {
            tracing::warn!("raa: the mistral-vibe pool is empty, scanned pages wait");
        }
        let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
        let fetching = AtomicBool::new(true);
        let (f, o) = tokio::try_join!(
            async {
                let f = if ocr_only {
                    Ok(FetchCounts::default())
                } else {
                    fetch(&repo, &client, &bucket, pace, deadline).await
                };
                fetching.store(false, Ordering::Release);
                f
            },
            async {
                match &ocr {
                    Some(reader) => {
                        read_scans(&repo, &bucket, reader, deadline, backlog, &fetching).await
                    }
                    None => Ok(OcrCounts::default()),
                }
            },
        )?;
        tracing::info!(
            fetched = f.fetched,
            read = f.read,
            awaiting_ocr = f.awaiting_ocr,
            gone = f.gone,
            unreadable = f.unreadable,
            refused = f.refused,
            failed = f.failed,
            "raa: fetched"
        );
        tracing::info!(
            read = o.read,
            pages = o.pages,
            failed = o.failed,
            "raa: OCR"
        );
    }
    for (status, n) in repo.raa_counts().await? {
        tracing::info!(status, n, "raa: recueils");
    }
    Ok(())
}

async fn list(
    repo: &DecisionRepository<'_>,
    client: &RaaClient,
    since: NaiveDate,
    to: NaiveDate,
) -> Result<()> {
    let (mut listed, mut new) = (0usize, 0u64);
    let mut unplaced = BTreeSet::new();
    let mut from = since;
    while from <= to {
        let until = (from + Days::new(LIST_WINDOW_DAYS - 1)).min(to);
        let items = client.list(from, until).await?;
        let rows: Vec<RaaListedRow> = items
            .iter()
            .map(|l| {
                let dept = raa::seat_department(&l.administration);
                if dept.is_none() {
                    unplaced.insert(l.administration.clone());
                }
                RaaListedRow {
                    id: url_id(&l.url),
                    url: &l.url,
                    publisher: &l.administration,
                    dept,
                    published: l.date,
                    title: &l.name,
                }
            })
            .collect();
        new += repo.raa_list(&rows).await?;
        listed += items.len();
        from = until + Days::new(1);
    }
    if !unplaced.is_empty() {
        tracing::warn!(publishers = ?unplaced, "raa: publishers with no département");
    }
    tracing::info!(%since, %to, listed, new, "raa: listed");
    Ok(())
}

/// Reads the queue at one request per `pace` across every prefecture. A refusal pauses
/// and slows the front its host sits behind, the other fronts reading on.
async fn fetch(
    repo: &DecisionRepository<'_>,
    client: &RaaClient,
    bucket: &Bucket,
    pace: Duration,
    deadline: Option<Instant>,
) -> Result<FetchCounts> {
    let mut c = FetchCounts::default();
    let mut fronts = Fronts::default();
    let mut transport = 0u32;
    let mut last: Option<Instant> = None;
    'run: loop {
        let queue = repo
            .raa_queue(QUEUE_BATCH, &fronts.held_hosts(Instant::now()))
            .await?;
        if queue.is_empty() {
            let Some(at) = fronts.next_resume(Instant::now()) else {
                break;
            };
            if !wait_until(at, deadline).await {
                break;
            }
            continue;
        }
        let mut wake: Option<Instant> = None;
        let mut asked = false;
        for doc in queue {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                break 'run;
            }
            let key = fronts.resolve(&doc.url).await;
            let front = fronts.get(&key);
            let now = Instant::now();
            if front.held(now) {
                continue;
            }
            if front.calmed(now) {
                tracing::info!(front = %key, "raa: an hour without refusal, the front's pace reset");
            }
            if let Some(at) = front.ready_at().filter(|at| *at > now) {
                wake = Some(wake.map_or(at, |w| w.min(at)));
                continue;
            }
            if let Some(last) = last {
                tokio::time::sleep_until((last + pace).into()).await;
            }
            last = Some(Instant::now());
            asked = true;
            let fetched = client.fetch(&doc.url).await;
            let front = fronts.get(&key);
            front.last = last;
            front.requests += 1;
            match fetched {
                Ok(Fetched::Pdf(bytes)) => {
                    (front.refusals, transport) = (0, 0);
                    c.fetched += 1;
                    store(repo, bucket, &doc, bytes, &mut c).await?;
                }
                Ok(Fetched::Gone) => {
                    repo.raa_close(doc.id, "gone").await?;
                    c.gone += 1;
                }
                Ok(Fetched::Refused(refusal)) => {
                    c.refused += 1;
                    front.refuse(Instant::now(), pace);
                    match front.closed {
                        true => tracing::warn!(
                            front = %key,
                            refusals = front.refusals,
                            "raa: still refused, the front closes for the run"
                        ),
                        false => tracing::warn!(
                            %refusal,
                            front = %key,
                            refusals = front.refusals,
                            url = %doc.url,
                            pause_s = REFUSAL_PAUSE.as_secs(),
                            pace_s = front.spacing.as_secs(),
                            "raa: request refused, the front pauses"
                        ),
                    }
                }
                Err(e) => {
                    c.failed += 1;
                    transport += 1;
                    repo.raa_failed(doc.id).await?;
                    tracing::warn!(url = %doc.url, error = %e, "raa: fetch failed");
                    if transport >= MAX_TRANSPORT_ERRORS {
                        transport = 0;
                        tracing::warn!(pause_s = REFUSAL_PAUSE.as_secs(), "raa: pausing");
                        if !wait_until(Instant::now() + REFUSAL_PAUSE, deadline).await {
                            break 'run;
                        }
                    }
                }
            }
        }
        if let Some(at) = wake.filter(|_| !asked) {
            if !wait_until(at, deadline).await {
                break;
            }
        }
    }
    fronts.log();
    Ok(c)
}

/// Sleeps until `at`, false when the deadline comes first.
pub(super) async fn wait_until(at: Instant, deadline: Option<Instant>) -> bool {
    let until = deadline.map_or(at, |d| d.min(at));
    tokio::time::sleep_until(until.into()).await;
    deadline.is_none_or(|d| at < d)
}

/// The fronts the prefectures' hosts sit behind, keyed by the address they resolve to.
#[derive(Default)]
struct Fronts {
    of_host: HashMap<String, String>,
    fronts: BTreeMap<String, Front>,
}

impl Fronts {
    async fn resolve(&mut self, url: &str) -> String {
        let host = url_host(url);
        if let Some(key) = self.of_host.get(host) {
            return key.clone();
        }
        let key = raa::front(host)
            .await
            .map_or_else(|| host.to_string(), |ip| ip.to_string());
        self.fronts
            .entry(key.clone())
            .or_default()
            .hosts
            .insert(host.to_string());
        self.of_host.insert(host.to_string(), key.clone());
        key
    }

    fn get(&mut self, key: &str) -> &mut Front {
        self.fronts.entry(key.to_string()).or_default()
    }

    fn held_hosts(&self, now: Instant) -> Vec<String> {
        self.fronts
            .values()
            .filter(|f| f.held(now))
            .flat_map(|f| f.hosts.iter().cloned())
            .collect()
    }

    /// When the first front paused, and not closed, takes requests again.
    fn next_resume(&self, now: Instant) -> Option<Instant> {
        self.fronts
            .values()
            .filter(|f| !f.closed)
            .filter_map(|f| f.paused_until.filter(|u| *u > now))
            .min()
    }

    fn log(&self) {
        for (key, f) in &self.fronts {
            tracing::info!(
                front = %key,
                hosts = f.hosts.len(),
                requests = f.requests,
                refused = f.refused,
                closed = f.closed,
                "raa: front"
            );
        }
    }
}

/// The host as the queue's SQL cuts it, the third `/`-separated part of the URL.
fn url_host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or_default()
}

/// One front: its refusals pause it and widen its own spacing, within the shared clock.
#[derive(Debug, Default)]
struct Front {
    hosts: BTreeSet<String>,
    /// Least time between two of its requests: zero until a refusal, doubled by each.
    spacing: Duration,
    last: Option<Instant>,
    paused_until: Option<Instant>,
    /// Refusals since its last PDF; [`MAX_REFUSALS`] close it for the run.
    refusals: u32,
    closed: bool,
    requests: usize,
    refused: usize,
}

impl Front {
    fn held(&self, now: Instant) -> bool {
        self.closed || self.paused_until.is_some_and(|u| now < u)
    }

    /// Back to the shared clock an hour after its pause ended without a refusal.
    fn calmed(&mut self, now: Instant) -> bool {
        let calm = self
            .paused_until
            .is_some_and(|u| now >= u + CALM_BEFORE_PACE_RESET);
        if calm {
            self.spacing = Duration::ZERO;
            self.paused_until = None;
        }
        calm
    }

    fn ready_at(&self) -> Option<Instant> {
        self.last.map(|l| l + self.spacing)
    }

    fn refuse(&mut self, now: Instant, pace: Duration) {
        self.refusals += 1;
        self.refused += 1;
        if self.refusals >= MAX_REFUSALS {
            self.closed = true;
            return;
        }
        self.spacing = (self.spacing.max(pace) * 2).min(MAX_PACE);
        self.paused_until = Some(now + REFUSAL_PAUSE);
    }
}

/// Keeps the PDF in the bucket and its text layer in the row, the body of a recueil whose scans
/// wait for the OCR.
async fn store(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    doc: &RaaQueued,
    bytes: Vec<u8>,
    c: &mut FetchCounts,
) -> Result<()> {
    let checksum = xxhash_rust::xxh3::xxh3_64(&bytes) as i64;
    let bytes = Bytes::from(bytes);
    let file = key::raa(doc.id, checksum);
    if !bucket.contains(&file).await? {
        bucket.put(&file, bytes.clone()).await?;
    }
    let Some(Layer { pages, text }) = layer(&bytes, &doc.url).await? else {
        repo.raa_close(doc.id, "unreadable").await?;
        c.unreadable += 1;
        return Ok(());
    };
    let body = match full_body(&pages) {
        Some(body) => {
            c.read += 1;
            body
        }
        None => {
            c.awaiting_ocr += 1;
            layer_body(&text)
        }
    };
    repo.raa_write(&RaaRead {
        id: doc.id,
        pdf_checksum: checksum,
        pages: &pages,
        ocr_pages: &[],
        body: Some(&body),
    })
    .await?;
    Ok(())
}

/// Runs the OCR of the recueils `fetch` leaves with scanned pages, beside it, and with `backlog`
/// of those [`resplit_raa`] queued again.
async fn read_scans(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    reader: &Ocr,
    deadline: Option<Instant>,
    backlog: bool,
    fetching: &AtomicBool,
) -> Result<OcrCounts> {
    let mut c = OcrCounts::default();
    loop {
        // Read before the queue: once false, every row `fetch` wrote is in it.
        let more = fetching.load(Ordering::Acquire);
        let queue = repo.raa_ocr_queue(QUEUE_BATCH, backlog).await?;
        if queue.is_empty() {
            if !more {
                return Ok(c);
            }
            tokio::time::sleep(OCR_IDLE).await;
            continue;
        }
        let stop = AtomicBool::new(false);
        let mut reads = futures::stream::iter(queue)
            .take_while(|_| {
                futures::future::ready(
                    !stop.load(Ordering::Relaxed) && !deadline.is_some_and(|d| Instant::now() >= d),
                )
            })
            .map(|doc| async move {
                let mut one = OcrCounts::default();
                let ok = read_scan(repo, bucket, reader, doc, deadline, &mut one).await?;
                anyhow::Ok((ok, one))
            })
            .buffer_unordered(OCR_WIDTH);
        let mut failed = false;
        while let Some(read) = reads.next().await {
            let (ok, one) = read?;
            c.read += one.read;
            c.pages += one.pages;
            c.failed += one.failed;
            if !ok {
                stop.store(true, Ordering::Relaxed);
                failed = true;
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            return Ok(c);
        }
        if failed {
            if reader.spent() {
                tracing::warn!("raa: every OCR key is spent, the scans wait for the next run");
                return Ok(c);
            }
            tracing::warn!(pause_s = OCR_PAUSE.as_secs(), "raa: OCR paused");
            let wake = Instant::now() + OCR_PAUSE;
            tokio::time::sleep_until(deadline.map_or(wake, |d| d.min(wake)).into()).await;
        }
    }
}

/// Mistral's answer for each page of `numbers`, `None` for a page the OCR invented on twice
/// or one holding an image too large for it, found by reading alone each page of its batch.
async fn read_pages(
    reader: &Ocr,
    pdf: &Bytes,
    numbers: &[u32],
    url: &str,
) -> Result<Vec<Option<serde_json::Value>>> {
    let too_large = |e: &anyhow::Error| {
        matches!(
            e.downcast_ref::<MistralError>(),
            Some(MistralError::ImageTooLarge)
        )
    };
    let subset = pages_of(pdf, numbers, url).await?;
    match reader
        .layout_pages_above(&subset, numbers.len(), url, ABOVE_FOOTER)
        .await
    {
        Ok(answers) => Ok(answers.into_iter().map(Result::ok).collect()),
        Err(e) if too_large(&e) => {
            let mut answers = Vec::with_capacity(numbers.len());
            for &n in numbers {
                let one = pages_of(pdf, &[n], url).await?;
                answers.push(
                    match reader.layout_pages_above(&one, 1, url, ABOVE_FOOTER).await {
                        Ok(mut answer) => answer.pop().and_then(Result::ok),
                        Err(e) if too_large(&e) => {
                            tracing::warn!(
                                url,
                                page = n,
                                "raa: an image too large for the OCR, page left empty"
                            );
                            None
                        }
                        Err(e) => return Err(e),
                    },
                );
            }
            Ok(answers)
        }
        Err(e) => Err(e),
    }
}

async fn pages_of(pdf: &Bytes, numbers: &[u32], url: &str) -> Result<Vec<u8>> {
    let (pdf, numbers) = (pdf.clone(), numbers.to_vec());
    tokio::task::spawn_blocking(move || lj_sources::pdf::pages_extract(&pdf, &numbers))
        .await
        .map_err(|e| anyhow!("pages task: {e}"))?
        .map_err(|e| anyhow!("pages_extract {url}: {e}"))
}

/// False when the OCR failed: the recueil keeps the pages read so far, and goes
/// to the back of the queue. A page [`read_pages`] gives nothing of is left empty.
/// Mistral's answer for each page read is kept beside the PDF.
async fn read_scan(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    reader: &Ocr,
    doc: RaaScanned,
    deadline: Option<Instant>,
    c: &mut OcrCounts,
) -> Result<bool> {
    let RaaScanned {
        id,
        url,
        pdf_checksum,
        mut pages,
        mut ocr_pages,
    } = doc;
    let file = key::raa(id, pdf_checksum);
    let Some(bytes) = bucket.get(&file).await? else {
        bail!("raa {url}: {file} is not in the bucket");
    };
    let missing: Vec<u32> = (0..pages.len() as u32)
        .filter(|&i| pages[i as usize].is_none())
        .collect();
    let (mut read, mut ok) = (0, true);
    for batch in missing.chunks(ocr::BATCH) {
        if deadline.is_some_and(|d| Instant::now() >= d) {
            break;
        }
        let numbers: Vec<u32> = batch.iter().map(|i| i + 1).collect();
        match read_pages(reader, &bytes, &numbers, &url).await {
            Ok(answers) => {
                futures::future::try_join_all(batch.iter().zip(&answers).filter_map(
                    |(&i, page)| {
                        let page = page.as_ref()?;
                        let at = key::ocr_page(&file, i + 1);
                        Some(async move { ocr::keep(bucket, &at, page).await })
                    },
                ))
                .await?;
                for (&i, page) in batch.iter().zip(&answers) {
                    pages[i as usize] = Some(page.as_ref().map(ocr::markdown).unwrap_or_default());
                    if page.is_some() {
                        ocr_pages.push(i as i32);
                    }
                }
                read += batch.len();
            }
            Err(e) => {
                tracing::warn!(%url, error = %e, "raa: OCR failed");
                ok = false;
                break;
            }
        }
    }
    c.pages += read;
    if read > 0 {
        ocr_pages.sort_unstable();
        let body = full_body(&pages);
        if body.is_some() {
            c.read += 1;
        }
        repo.raa_write(&RaaRead {
            id,
            pdf_checksum,
            pages: &pages,
            ocr_pages: &ocr_pages,
            body: body.as_deref(),
        })
        .await?;
    }
    reader.park_spent(repo).await?;
    if !ok && !reader.spent() {
        c.failed += 1;
        repo.raa_failed(id).await?;
    }
    Ok(ok)
}

/// Rewrites every page the OCR read from the answer kept beside the PDF, and the body.
pub async fn rebuild_raa_ocr() -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.bucket()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.raa_lock().await? {
        bail!("raa: another run holds the lock");
    }
    let (mut after, mut recueils, mut pages_rebuilt, mut unkept) =
        (i64::MIN, 0usize, 0usize, 0usize);
    loop {
        let rows = repo.raa_ocr_read(after, QUEUE_BATCH).await?;
        let Some(last) = rows.last() else {
            break;
        };
        after = last.id;
        for mut doc in rows {
            let file = key::raa(doc.id, doc.pdf_checksum);
            let mut rebuilt = 0usize;
            for &i in &doc.ocr_pages {
                match ocr::kept::<serde_json::Value>(&bucket, &key::ocr_page(&file, i as u32 + 1))
                    .await?
                {
                    Some(page) => {
                        doc.pages[i as usize] = Some(ocr::markdown(&page));
                        rebuilt += 1;
                    }
                    None => unkept += 1,
                }
            }
            if rebuilt == 0 {
                continue;
            }
            let body = full_body(&doc.pages);
            repo.raa_write(&RaaRead {
                id: doc.id,
                pdf_checksum: doc.pdf_checksum,
                pages: &doc.pages,
                ocr_pages: &doc.ocr_pages,
                body: body.as_deref(),
            })
            .await?;
            recueils += 1;
            pages_rebuilt += rebuilt;
        }
    }
    tracing::info!(
        recueils,
        pages = pages_rebuilt,
        unkept,
        "raa: OCR pages rebuilt from their answers"
    );
    Ok(())
}

/// Empties the OCR pages of the recueils their PDF leaves blank, redrawing only the
/// [`ocr::suspect`] ones, in the kept answers and the recueils' pages and body.
pub async fn blank_raa_ocr(dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.bucket()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !dry_run && !repo.raa_lock().await? {
        bail!("raa: another run holds the lock");
    }
    let mut tally = ocr::Emptied::default();
    let mut after = i64::MIN;
    loop {
        let rows = repo.raa_ocr_read(after, QUEUE_BATCH).await?;
        let Some(last) = rows.last() else {
            break;
        };
        after = last.id;
        for mut doc in rows {
            tally.docs_read += 1;
            let suspects: Vec<u32> = doc
                .ocr_pages
                .iter()
                .filter(|&&i| doc.pages[i as usize].as_deref().is_some_and(ocr::suspect))
                .map(|&i| i as u32 + 1)
                .collect();
            if suspects.is_empty() {
                continue;
            }
            let file = key::raa(doc.id, doc.pdf_checksum);
            let Some(blank) = ocr::redraw(&bucket, &file, &suspects, &mut tally).await? else {
                continue;
            };
            if blank.is_empty() {
                continue;
            }
            for &n in &blank {
                let text = doc.pages[n as usize - 1].replace(String::new());
                tally.empty(text.as_deref().unwrap_or_default());
            }
            tally.docs += 1;
            if dry_run {
                continue;
            }
            for &n in &blank {
                let at = key::ocr_page(&file, n);
                if let Some(page) = ocr::kept::<serde_json::Value>(&bucket, &at).await? {
                    ocr::keep(&bucket, &at, &ocr::emptied(&page)).await?;
                }
            }
            let body = full_body(&doc.pages);
            repo.raa_write(&RaaRead {
                id: doc.id,
                pdf_checksum: doc.pdf_checksum,
                pages: &doc.pages,
                ocr_pages: &doc.ocr_pages,
                body: body.as_deref(),
            })
            .await?;
        }
    }
    tally.log("raa", dry_run);
    Ok(())
}

static TABLE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[tbl-\d+\.md\]").expect("regex"));

/// What a pass splitting the stored recueils again found.
#[derive(Debug, Default)]
struct Resplit {
    recueils: usize,
    queued_recueils: usize,
    queued_pages: usize,
    table_link_recueils: usize,
    table_link_pages: usize,
    gone: usize,
    unreadable: usize,
    other_count: usize,
    written_since: usize,
    bodies_given: usize,
}

/// Splits again the recueils read or awaiting their OCR, by id from `after` on, from the PDF the
/// bucket keeps, and queues for the OCR the pages the former split read from the text layer, by
/// its letters alone, that the split now sends there: a `read` recueil goes to the `backlog`, its
/// body kept, and one awaiting its OCR without a body takes its text layer as one. A page the OCR
/// read keeps its text; a row written since it was read is left to the next pass. Counts apart the
/// OCR'd pages holding a table's link in place of the table. Stops after `minutes`, the last id it
/// split in its log.
pub async fn resplit_raa(after: Option<i64>, minutes: Option<u64>, dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.bucket()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
    let mut c = Resplit::default();
    let mut after = after.unwrap_or(i64::MIN);
    while deadline.is_none_or(|d| Instant::now() < d) {
        let rows = repo.raa_stored(after, QUEUE_BATCH).await?;
        let Some(last) = rows.last() else {
            break;
        };
        after = last.id;
        let split: Vec<_> = futures::stream::iter(rows)
            .map(|doc| {
                let bucket = &bucket;
                async move {
                    let file = key::raa(doc.id, doc.pdf_checksum);
                    let layer = match bucket.get(&file).await? {
                        Some(pdf) => Some(layer(&pdf, &doc.url).await?),
                        None => None,
                    };
                    Ok::<_, anyhow::Error>((doc, layer))
                }
            })
            .buffered(SPLIT_WIDTH)
            .try_collect()
            .await?;
        for (doc, layer) in split {
            resplit(&repo, doc, layer, dry_run, &mut c).await?;
        }
        tracing::info!(dry_run, after, counts = ?c, "raa: recueils split again so far");
    }
    tracing::info!(dry_run, after, counts = ?c, "raa: recueils split again");
    Ok(())
}

async fn resplit(
    repo: &DecisionRepository<'_>,
    mut doc: RaaStored,
    layer: Option<Option<Layer>>,
    dry_run: bool,
    c: &mut Resplit,
) -> Result<()> {
    c.recueils += 1;
    let ocr: HashSet<usize> = doc.ocr_pages.iter().map(|&i| i as usize).collect();
    let tables = ocr
        .iter()
        .filter(|&&i| {
            doc.pages[i]
                .as_deref()
                .is_some_and(|t| TABLE_LINK.is_match(t))
        })
        .count();
    c.table_link_pages += tables;
    c.table_link_recueils += usize::from(tables > 0);
    let layer = match layer {
        None => {
            c.gone += 1;
            return Ok(());
        }
        Some(None) => {
            c.unreadable += 1;
            return Ok(());
        }
        Some(Some(layer)) => layer,
    };
    if layer.pages.len() != doc.pages.len() {
        tracing::warn!(url = %doc.url, stored = doc.pages.len(), split = layer.pages.len(), "raa: the split counts other pages");
        c.other_count += 1;
        return Ok(());
    }
    let mut queued = 0;
    for (i, page) in layer.pages.iter().enumerate() {
        let kept = doc.pages[i]
            .as_deref()
            .is_some_and(|t| letters(t) >= TEXT_LAYER_LETTERS);
        if page.is_none() && kept && !ocr.contains(&i) {
            doc.pages[i] = None;
            queued += 1;
        }
    }
    if queued == 0 && !doc.bodiless {
        return Ok(());
    }
    if !dry_run && !repo.raa_requeue(&doc, &layer_body(&layer.text)).await? {
        c.written_since += 1;
        return Ok(());
    }
    c.bodies_given += usize::from(doc.bodiless);
    if queued > 0 {
        tracing::info!(url = %doc.url, queued, "raa: pages queued for the OCR");
        c.queued_recueils += 1;
        c.queued_pages += queued;
    }
    Ok(())
}

pub(super) fn url_id(url: &str) -> i64 {
    xxhash_rust::xxh3::xxh3_64(url.as_bytes()) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_pauses_and_slows_its_front_until_an_hour_of_calm() {
        let pace = Duration::from_secs(20);
        let t0 = Instant::now();
        let mut front = Front::default();
        front.refuse(t0, pace);
        assert!(front.held(t0 + REFUSAL_PAUSE - Duration::from_secs(1)));
        assert!(!front.held(t0 + REFUSAL_PAUSE));
        assert_eq!(front.spacing, Duration::from_secs(40));
        let resumed = t0 + REFUSAL_PAUSE;
        assert!(!front.calmed(resumed + CALM_BEFORE_PACE_RESET - Duration::from_secs(1)));
        front.refuse(resumed, pace);
        assert_eq!(front.spacing, Duration::from_secs(80));
        let resumed = resumed + REFUSAL_PAUSE;
        assert!(front.calmed(resumed + CALM_BEFORE_PACE_RESET));
        assert_eq!(front.spacing, Duration::ZERO);
    }

    #[test]
    fn four_refusals_without_a_pdf_close_the_front_alone() {
        let pace = Duration::from_secs(20);
        let t0 = Instant::now();
        let mut fronts = Fronts::default();
        fronts.get("a").hosts.insert("www.cher.gouv.fr".to_string());
        fronts
            .get("b")
            .hosts
            .insert("www.marne.gouv.fr".to_string());
        for _ in 0..MAX_REFUSALS {
            fronts.get("a").refuse(t0, pace);
        }
        assert!(fronts.get("a").closed);
        let later = t0 + REFUSAL_PAUSE * 10;
        assert_eq!(fronts.held_hosts(later), ["www.cher.gouv.fr"]);
        assert_eq!(fronts.next_resume(later), None);
    }
}
