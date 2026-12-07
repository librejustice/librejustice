//! The local authorities' acts → `local_act`: the SCDL-shaped feeds, their rows, each act's PDF.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use bytes::Bytes;
use chrono::NaiveDate;
use futures::stream::{FuturesUnordered, StreamExt};
use lj_bucket::{key, Bucket};
use lj_sources::actes::{self, ActesClient, Fetched};
use lj_sources::publisher::Refusal;
use lj_store::migrator::MigrationIntent;
use lj_store::repository::{
    DecisionRepository, LocalActFeed, LocalActFeedRow, LocalActListed, LocalActLock,
    LocalActQueued, LocalActRead,
};

use super::page_layer::{full_body, layer, layer_body, Layer};
use super::raa::{url_id, wait_until};
use crate::config::Settings;

mod digitech;
mod ocr;

pub use ocr::ocr_actes;

/// What the federated catalogue is searched for, the SCDL header sorting what it finds.
const ODS_TERMS: [&str; 6] = [
    "délibération",
    "scdl",
    "conseil municipal",
    "actes administratifs",
    "décisions",
    "arrêtés",
];
const DATAGOUV_QUERIES: [(&str, &str); 2] =
    [("schema", "scdl/deliberations"), ("q", "délibérations")];
const LIST_BATCH: usize = 1000;
const QUEUE_BATCH: i64 = 100;
/// Hosts read at once.
const WIDTH: usize = 8;
/// Least time between two requests to one host.
const SPACING: Duration = Duration::from_secs(2);
const FIRST_PAUSE: Duration = Duration::from_secs(10 * 60);
/// Refusals in a row that close a host for the run.
const MAX_REFUSALS: u32 = 4;
/// Failed connections and server errors in a row that close a host for the run.
const MAX_ERRORS: u32 = 5;
/// Hosts whose `robots.txt` disallows the fetch; their acts stay listed.
const HELD_HOSTS: [&str; 1] = ["echanges.brest-metropole.fr"];
/// Forms of date a feed's listing logs, at most.
const DATE_FORMS: usize = 5;
/// The id space is placed in this many slices, each its own statement.
const PLACE_SLICES: i64 = 256;
/// The INSEE legal category of a région.
const REGION: &str = "7230";

/// Where a header puts the columns the acts are read from, the SCDL's and `TYPE_ACTE`.
#[derive(Debug, PartialEq)]
struct Scdl {
    subject: usize,
    url: usize,
    authority: Option<usize>,
    siret: Option<usize>,
    number: Option<usize>,
    date: Option<usize>,
    kind: Option<usize>,
}

impl Scdl {
    /// `None` unless the header names `DELIB_OBJET` and `DELIB_URL`, in any case.
    fn of(header: &[String]) -> Option<Self> {
        let at = |name: &str| {
            header
                .iter()
                .position(|h| h.trim().eq_ignore_ascii_case(name))
        };
        Some(Self {
            subject: at("DELIB_OBJET")?,
            url: at("DELIB_URL")?,
            authority: at("COLL_NOM"),
            siret: at("COLL_SIRET"),
            number: at("DELIB_ID"),
            date: at("DELIB_DATE"),
            kind: at("TYPE_ACTE"),
        })
    }

    /// The act a row lists, the feed's publisher its authority when the row names none. A URL the
    /// feed gave an earlier row, in `urls`, is a portal or a session's file: the row is kept without it.
    fn act(
        &self,
        row: &[String],
        publisher: &str,
        communes: &HashMap<String, String>,
        urls: &mut HashSet<i64>,
        c: &mut ListCounts,
    ) -> LocalActListed {
        let cell = |at: Option<usize>| {
            at.and_then(|i| row.get(i))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        };
        let given = cell(Some(self.url));
        let mut url = given
            .filter(|u| is_http(u))
            .map(|u| lj_sources::digitech::webdelib_open_file(u).unwrap_or_else(|| u.to_string()));
        c.no_url += usize::from(url.is_none());
        c.bad_url += usize::from(given.is_some() && url.is_none());
        if url.as_deref().is_some_and(|u| !urls.insert(url_id(u))) {
            c.shared_url += 1;
            url = None;
        }
        let siret = cell(self.siret);
        let siren = siret.and_then(siren);
        c.siren_unread += usize::from(siret.is_some() && siren.is_none());
        let given_date = cell(self.date);
        let act_date = given_date.and_then(act_date);
        if let (Some(form), None) = (given_date, act_date) {
            c.dates_unread += 1;
            if c.date_forms.len() < DATE_FORMS {
                let shape = form.replace(|ch: char| ch.is_ascii_digit(), "9");
                c.date_forms
                    .entry(shape)
                    .or_insert_with(|| form.to_string());
            }
        }
        let authority = cell(self.authority).unwrap_or(publisher);
        let (number, subject) = (cell(self.number), cell(Some(self.subject)));
        let id = url_id(url.as_deref().unwrap_or(&format!(
            "\n{authority}\n{}\n{}\n{}\n{}",
            siret.unwrap_or_default(),
            number.unwrap_or_default(),
            given_date.unwrap_or_default(),
            subject.unwrap_or_default()
        )));
        LocalActListed {
            id,
            url,
            insee: siren.as_ref().and_then(|s| communes.get(s)).cloned(),
            siren,
            authority: authority.to_string(),
            kind: cell(self.kind).map(str::to_string),
            number: number.map(str::to_string),
            act_date,
            subject: subject.map(str::to_string),
        }
    }
}

fn is_http(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The first nine digits of a `COLL_SIRET` cell holding nine or fourteen, spaces aside, when they
/// pass the Luhn check.
fn siren(cell: &str) -> Option<String> {
    let digits: String = cell.chars().filter(|c| !c.is_whitespace()).collect();
    (matches!(digits.len(), 9 | 14)
        && digits.bytes().all(|b| b.is_ascii_digit())
        && lj_redact_core::detect::luhn(&digits[..9]))
    .then(|| digits[..9].to_string())
}

/// The day a `DELIB_DATE` cell names: `2025-02-03`, `2025/02/03` or `03/02/2025`, a time after it
/// dropped, and `2/3/2025` month first, the unpadded form a spreadsheet writes.
fn act_date(cell: &str) -> Option<NaiveDate> {
    let day = cell.split([' ', 'T']).next()?;
    for format in ["%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(date) = NaiveDate::parse_from_str(day, format) {
            return Some(date);
        }
    }
    let [a, b, year] = day.split('/').collect::<Vec<_>>()[..] else {
        return None;
    };
    if year.len() != 4 {
        return None;
    }
    let (first, second, year) = (a.parse().ok()?, b.parse().ok()?, year.parse().ok()?);
    match (a.len(), b.len()) {
        (2, 2) => NaiveDate::from_ymd_opt(year, second, first),
        (1..=2, 1..=2) => NaiveDate::from_ymd_opt(year, first, second),
        _ => None,
    }
}

fn ods_key(domain: &str, dataset: &str) -> String {
    format!("ods/{domain}/{dataset}")
}

/// A connection holding `lock`, `None` when another run holds it.
async fn hold(settings: &Settings, lock: LocalActLock) -> Result<Option<lj_pg::db::Connection>> {
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    if !DecisionRepository::new(&conn).local_act_lock(lock).await? {
        tracing::info!(?lock, "actes: another run holds the lock");
        return Ok(None);
    }
    Ok(Some(conn))
}

#[derive(Debug, Default)]
struct DiscoverCounts {
    ods_datasets: usize,
    datagouv_datasets: usize,
    csv_resources: usize,
    probed: usize,
    other_columns: usize,
    unread: usize,
}

/// Stores the feeds whose header names the SCDL columns, found in OpenDataSoft's federated
/// catalogue and on data.gouv.fr, and Digitech's portals; `dry_run` logs them and stores nothing.
pub async fn discover_actes(dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ActesClient::new(&settings.egress_proxy, settings.fetch_service.clone())?;
    let conn = match dry_run {
        true => None,
        false => match hold(&settings, LocalActLock::Discover).await? {
            Some(conn) => Some(conn),
            None => return Ok(()),
        },
    };
    let mut c = DiscoverCounts::default();
    let mut feeds: BTreeMap<String, LocalActFeedRow> = BTreeMap::new();
    let mut seen = HashSet::new();
    for term in ODS_TERMS {
        for d in client.ods_catalog(term).await? {
            if !seen.insert(d.dataset_id.clone()) {
                continue;
            }
            let columns: Vec<String> = d.fields.iter().map(|f| f.name.clone()).collect();
            if Scdl::of(&columns).is_none() {
                continue;
            }
            let (domain, dataset) = d.source();
            feeds
                .entry(ods_key(domain, dataset))
                .or_insert_with_key(|key| LocalActFeedRow {
                    key: key.clone(),
                    kind: "ods",
                    url: actes::ods_export(domain, dataset),
                    publisher: d.metas.default.publisher.clone().unwrap_or_default(),
                    title: d.metas.default.title.clone().unwrap_or_default(),
                    columns,
                });
        }
    }
    c.ods_datasets = seen.len();
    let mut datasets = BTreeMap::new();
    for query in DATAGOUV_QUERIES {
        for d in client.datagouv_datasets(&[query]).await? {
            datasets.insert(d.id.clone(), d);
        }
    }
    c.datagouv_datasets = datasets.len();
    for d in datasets.values() {
        for r in d.resources.iter().filter(|r| r.is_csv()) {
            c.csv_resources += 1;
            let (key, kind, url) = match actes::ods_dataset(&r.url) {
                Some((domain, dataset)) => (
                    ods_key(&domain, &dataset),
                    "ods",
                    actes::ods_export(&domain, &dataset),
                ),
                None => (
                    format!("datagouv/{}", r.id),
                    "scdl_csv",
                    actes::datagouv_resource(&r.id),
                ),
            };
            if feeds.contains_key(&key) {
                continue;
            }
            c.probed += 1;
            match client.header(&url).await {
                Ok(columns) if Scdl::of(&columns).is_some() => {
                    feeds.insert(
                        key.clone(),
                        LocalActFeedRow {
                            key,
                            kind,
                            url,
                            publisher: d.publisher(),
                            title: d.title.clone(),
                            columns,
                        },
                    );
                }
                Ok(_) => c.other_columns += 1,
                Err(e) => {
                    c.unread += 1;
                    tracing::warn!(%url, error = %e, "actes: a resource's header could not be read");
                }
            }
        }
    }
    for p in digitech::portals()? {
        feeds.insert(p.key.clone(), p.feed());
    }
    let feeds: Vec<LocalActFeedRow> = feeds.into_values().collect();
    let ods = feeds.iter().filter(|f| f.kind == "ods").count();
    let scdl_csv = feeds.iter().filter(|f| f.kind == "scdl_csv").count();
    tracing::info!(
        counts = ?c,
        ods,
        scdl_csv,
        digitech = feeds.len() - ods - scdl_csv,
        dry_run,
        "actes: feeds found"
    );
    let Some(conn) = conn else {
        for f in &feeds {
            tracing::info!(key = %f.key, kind = f.kind, publisher = %f.publisher, title = %f.title, url = %f.url, "actes: feed");
        }
        return Ok(());
    };
    let new = DecisionRepository::new(&conn)
        .local_act_feed_upsert(&feeds)
        .await?;
    tracing::info!(feeds = feeds.len(), new, "actes: feeds stored");
    Ok(())
}

/// What reading a feed's rows found.
#[derive(Debug, Default)]
struct ListCounts {
    rows: usize,
    blank: usize,
    duplicates: usize,
    new: usize,
    changed: usize,
    no_url: usize,
    /// A `DELIB_URL` that is no http(s) address.
    bad_url: usize,
    /// A `DELIB_URL` an earlier row of the feed gave.
    shared_url: usize,
    /// A `COLL_SIRET` that names no SIREN passing the Luhn check.
    siren_unread: usize,
    dates_unread: usize,
    /// Each form of date not read, digits as 9, with a cell holding it.
    date_forms: BTreeMap<String, String>,
    /// Why the feed's rows stopped before its end.
    failure: Option<String>,
}

impl ListCounts {
    fn add(&mut self, o: &ListCounts) {
        self.rows += o.rows;
        self.blank += o.blank;
        self.duplicates += o.duplicates;
        self.new += o.new;
        self.changed += o.changed;
        self.no_url += o.no_url;
        self.bad_url += o.bad_url;
        self.shared_url += o.shared_url;
        self.siren_unread += o.siren_unread;
        self.dates_unread += o.dates_unread;
    }
}

/// Reads every feed's rows, or the one keyed `feed`'s, each CSV as it downloads, and the acts of
/// Digitech's portals, those since their last listing unless `full`; `dry_run` lists the portals
/// of the table and stores nothing.
pub async fn list_actes(feed: Option<String>, dry_run: bool, full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ActesClient::new(&settings.egress_proxy, settings.fetch_service.clone())?;
    if dry_run {
        return digitech::dry_run(&client, feed.as_deref()).await;
    }
    let Some(conn) = hold(&settings, LocalActLock::List).await? else {
        return Ok(());
    };
    let repo = DecisionRepository::new(&conn);
    let feeds = repo.local_act_feeds(feed.as_deref()).await?;
    if let (Some(key), true) = (&feed, feeds.is_empty()) {
        bail!("actes: no feed keyed {key}");
    }
    let communes: HashMap<String, String> = client
        .communes()
        .await?
        .into_iter()
        .filter_map(|c| Some((c.siren?, c.code)))
        .collect();
    let (portals, feeds): (Vec<LocalActFeed>, Vec<LocalActFeed>) = feeds
        .into_iter()
        .partition(|f| lj_sources::digitech::Product::of(&f.kind).is_some());
    let (mut total, mut unread) = (ListCounts::default(), 0usize);
    for f in &feeds {
        let c = list_feed(&repo, &client, f, &communes).await?;
        tracing::info!(
            feed = %f.key,
            rows = c.rows,
            new = c.new,
            changed = c.changed,
            duplicates = c.duplicates,
            blank = c.blank,
            no_url = c.no_url,
            bad_url = c.bad_url,
            shared_url = c.shared_url,
            siren_unread = c.siren_unread,
            dates_unread = c.dates_unread,
            "actes: feed listed"
        );
        if !c.date_forms.is_empty() {
            tracing::warn!(feed = %f.key, forms = ?c.date_forms, "actes: dates in forms not read");
        }
        if let Some(failure) = &c.failure {
            unread += 1;
            tracing::warn!(feed = %f.key, url = %f.url, %failure, "actes: feed not read to its end");
        }
        total.add(&c);
    }
    tracing::info!(
        feeds = feeds.len(),
        unread,
        rows = total.rows,
        new = total.new,
        changed = total.changed,
        duplicates = total.duplicates,
        no_url = total.no_url,
        bad_url = total.bad_url,
        shared_url = total.shared_url,
        siren_unread = total.siren_unread,
        dates_unread = total.dates_unread,
        "actes: listed"
    );
    digitech::list_feeds(&repo, &client, &portals, full, &communes).await
}

async fn list_feed(
    repo: &DecisionRepository<'_>,
    client: &ActesClient,
    feed: &LocalActFeed,
    communes: &HashMap<String, String>,
) -> Result<ListCounts> {
    let mut c = ListCounts::default();
    let mut rows = match client.rows(&feed.url).await {
        Ok(rows) => rows,
        Err(e) => {
            c.failure = Some(e.to_string());
            return Ok(c);
        }
    };
    let Some(scdl) = Scdl::of(&rows.header) else {
        c.failure = Some(format!(
            "its header names no SCDL columns: {:?}",
            rows.header
        ));
        return Ok(c);
    };
    let (mut seen, mut urls) = (HashSet::new(), HashSet::new());
    let mut batch = Vec::with_capacity(LIST_BATCH);
    while let Some(row) = rows.next().await {
        let row = match row {
            Ok(row) => row,
            Err(e) => {
                c.failure = Some(e.to_string());
                break;
            }
        };
        if row.iter().all(|f| f.trim().is_empty()) {
            c.blank += 1;
            continue;
        }
        c.rows += 1;
        let act = scdl.act(&row, &feed.publisher, communes, &mut urls, &mut c);
        if !seen.insert(act.id) {
            c.duplicates += 1;
            continue;
        }
        batch.push(act);
        if batch.len() == LIST_BATCH {
            let (new, changed) = repo.local_act_list(&feed.key, &batch).await?;
            (c.new, c.changed) = (c.new + new, c.changed + changed);
            batch.clear();
        }
    }
    if !batch.is_empty() {
        let (new, changed) = repo.local_act_list(&feed.key, &batch).await?;
        (c.new, c.changed) = (c.new + new, c.changed + changed);
    }
    if c.failure.is_none() {
        repo.local_act_feed_listed(&feed.key, i32::try_from(c.rows)?)
            .await?;
    }
    Ok(c)
}

#[derive(Debug, Default)]
struct FetchCounts {
    read: usize,
    awaiting_ocr: usize,
    unreadable: usize,
    gone: usize,
    not_pdf: usize,
    oversized: usize,
    refused: usize,
    failed: usize,
}

impl FetchCounts {
    fn add(&mut self, o: &FetchCounts) {
        self.read += o.read;
        self.awaiting_ocr += o.awaiting_ocr;
        self.unreadable += o.unreadable;
        self.gone += o.gone;
        self.not_pdf += o.not_pdf;
        self.oversized += o.oversized;
        self.refused += o.refused;
        self.failed += o.failed;
    }
}

/// One host: one request at a time, [`SPACING`] apart, its refusals pausing it longer each time.
#[derive(Debug, Default)]
struct Host {
    last: Option<Instant>,
    paused_until: Option<Instant>,
    /// Refusals since its last answer that was none.
    refusals: u32,
    /// Failed connections and server errors in a row.
    errors: u32,
    closed: bool,
    requests: usize,
    refused: usize,
}

impl Host {
    fn held(&self, now: Instant) -> bool {
        self.closed || self.paused_until.is_some_and(|u| now < u)
    }

    /// When it may take its next request.
    fn ready_at(&self) -> Option<Instant> {
        self.last.map(|l| l + SPACING)
    }

    fn ask(&mut self, now: Instant) {
        self.last = Some(now);
        self.requests += 1;
    }

    fn answered(&mut self) {
        (self.refusals, self.errors) = (0, 0);
    }

    /// Pauses for [`FIRST_PAUSE`], doubled by each refusal in a row, [`MAX_REFUSALS`] closing it.
    fn refuse(&mut self, now: Instant) {
        self.refusals += 1;
        self.refused += 1;
        if self.refusals >= MAX_REFUSALS {
            self.closed = true;
            return;
        }
        self.paused_until = Some(now + FIRST_PAUSE * 2u32.pow(self.refusals - 1));
    }

    fn fail(&mut self) {
        self.errors += 1;
        self.closed |= self.errors >= MAX_ERRORS;
    }
}

/// When the first host paused, and not closed, takes requests again.
fn next_resume(hosts: &HashMap<String, Host>, now: Instant) -> Option<Instant> {
    hosts
        .values()
        .filter(|h| !h.closed)
        .filter_map(|h| h.paused_until)
        .filter(|u| *u > now)
        .min()
}

fn past(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

/// Reads the queue newest first, [`WIDTH`] hosts at once; stops after `minutes`.
pub async fn fetch_actes(
    minutes: Option<u64>,
    feed: Option<String>,
    host: Option<String>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ActesClient::new(&settings.egress_proxy, settings.fetch_service.clone())?;
    let bucket = settings.archive()?;
    let Some(conn) = hold(&settings, LocalActLock::Fetch).await? else {
        return Ok(());
    };
    let repo = DecisionRepository::new(&conn);
    let unvisited = repo.local_act_unvisit().await?;
    if unvisited > 0 {
        tracing::warn!(
            acts = unvisited,
            "actes: queued acts no visit reached lose their visit date"
        );
    }
    let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
    let (c, hosts) = fetch(
        &repo,
        &client,
        &bucket,
        feed.as_deref(),
        host.as_deref(),
        deadline,
    )
    .await?;
    for (name, h) in hosts.iter().filter(|(_, h)| h.refused > 0 || h.closed) {
        tracing::info!(host = %name, requests = h.requests, refused = h.refused, closed = h.closed, "actes: host");
    }
    tracing::info!(
        hosts = hosts.len(),
        read = c.read,
        awaiting_ocr = c.awaiting_ocr,
        unreadable = c.unreadable,
        gone = c.gone,
        not_pdf = c.not_pdf,
        oversized = c.oversized,
        refused = c.refused,
        failed = c.failed,
        "actes: fetched"
    );
    for (state, n) in repo.local_act_counts().await? {
        tracing::info!(state, n, "actes: acts");
    }
    Ok(())
}

/// Puts `host`'s acts closed as `state` back in the queue, as never visited.
pub async fn requeue_actes(host: &str, state: &str) -> Result<()> {
    let settings = Settings::from_env()?;
    let Some(conn) = hold(&settings, LocalActLock::Fetch).await? else {
        bail!("actes: a fetch runs, the queue is left as it is");
    };
    let acts = DecisionRepository::new(&conn)
        .local_act_requeue(host, state)
        .await?;
    tracing::info!(host, state, acts, "actes: acts back in the queue");
    Ok(())
}

/// Looks up the authorities not yet placed, writes each act's départements, and counts the acts
/// per départements and nature.
pub async fn place_actes() -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ActesClient::new(&settings.egress_proxy, settings.fetch_service.clone())?;
    let Some(conn) = hold(&settings, LocalActLock::Place).await? else {
        return Ok(());
    };
    let repo = DecisionRepository::new(&conn);
    let unread = repo.local_authority_unread().await?;
    let (mut placed, mut unknown) = (0, 0);
    for siren in &unread {
        let unit = match client.unit(siren).await {
            Ok(unit) => unit,
            Err(e) => {
                tracing::warn!(siren, error = %e, "actes: authority lookup stopped, the rest waits for the next run");
                break;
            }
        };
        let depts = unit.as_ref().map(depts).unwrap_or_default();
        if depts.is_empty() {
            unknown += 1;
        } else {
            placed += 1;
        }
        let legal_form = unit.as_ref().and_then(|u| u.nature_juridique.as_deref());
        repo.local_authority_write(siren, legal_form, &depts)
            .await?;
    }
    tracing::info!(
        authorities = unread.len(),
        placed,
        unknown,
        "actes: authorities looked up"
    );
    let width = (1i128 << 64) / i128::from(PLACE_SLICES);
    let mut acts = 0;
    for slice in 0..i128::from(PLACE_SLICES) {
        let from = (i128::from(i64::MIN) + slice * width) as i64;
        let to = (i128::from(i64::MIN) + (slice + 1) * width - 1) as i64;
        acts += repo.local_act_place(from, to).await?;
    }
    let groups = repo.local_act_count_refresh().await?;
    tracing::info!(acts, groups, "actes: acts placed and counted");
    Ok(())
}

/// The départements a legal unit covers: every one of its région's for a région, else its seat's.
fn depts(unit: &actes::Unit) -> Vec<String> {
    let Some(seat) = unit.siege.departement.as_deref() else {
        return Vec::new();
    };
    if unit.nature_juridique.as_deref() == Some(REGION) {
        if let Some(region) = lj_annonces::zones::region_du_departement(seat) {
            return lj_annonces::zones::departements_de_region(region)
                .iter()
                .map(|d| d.to_string())
                .collect();
        }
    }
    vec![seat.to_string()]
}

async fn fetch(
    repo: &DecisionRepository<'_>,
    client: &ActesClient,
    bucket: &Bucket,
    feed: Option<&str>,
    host: Option<&str>,
    deadline: Option<Instant>,
) -> Result<(FetchCounts, HashMap<String, Host>)> {
    let mut c = FetchCounts::default();
    let mut idle: HashMap<String, Host> = HashMap::new();
    let mut busy: HashSet<String> = HashSet::new();
    let mut running = FuturesUnordered::new();
    while !past(deadline) {
        let now = Instant::now();
        if running.len() < WIDTH {
            for name in repo.local_act_queue_hosts(feed, host, &HELD_HOSTS).await? {
                if running.len() == WIDTH {
                    break;
                }
                if busy.contains(&name) || idle.get(&name).is_some_and(|h| h.held(now)) {
                    continue;
                }
                let state = idle.remove(&name).unwrap_or_default();
                busy.insert(name.clone());
                running.push(read_host(repo, client, bucket, name, state, feed, deadline));
            }
        }
        let wake = next_resume(&idle, now);
        if running.is_empty() {
            match wake {
                Some(at) if wait_until(at, deadline).await => continue,
                _ => break,
            }
        }
        let done = match wake.filter(|_| running.len() < WIDTH) {
            Some(at) => tokio::select! {
                done = running.next() => done,
                () = tokio::time::sleep_until(at.into()) => None,
            },
            None => running.next().await,
        };
        if let Some(done) = done {
            let (name, state, one) = done?;
            busy.remove(&name);
            idle.insert(name, state);
            c.add(&one);
        }
    }
    while let Some(done) = running.next().await {
        let (name, state, one) = done?;
        idle.insert(name, state);
        c.add(&one);
    }
    Ok((c, idle))
}

/// Reads `name`'s queue until it is empty, the host pauses or closes, or the deadline comes.
async fn read_host(
    repo: &DecisionRepository<'_>,
    client: &ActesClient,
    bucket: &Bucket,
    name: String,
    mut host: Host,
    feed: Option<&str>,
    deadline: Option<Instant>,
) -> Result<(String, Host, FetchCounts)> {
    let mut c = FetchCounts::default();
    'host: loop {
        let queue = repo.local_act_queue(&name, feed, QUEUE_BATCH).await?;
        if queue.is_empty() {
            break;
        }
        for act in queue {
            let ready = host.ready_at().unwrap_or_else(Instant::now);
            if !wait_until(ready, deadline).await {
                break 'host;
            }
            host.ask(Instant::now());
            let mut fetched = client.pdf(&act.url).await;
            if let (Ok(Fetched::Gone(404)), Some(servlet)) =
                (&fetched, lj_sources::digitech::webdelib_servlet(&act.url))
            {
                match unzip(client, &mut host, &servlet, &act.url, deadline).await {
                    Some(again) => fetched = again,
                    None => break 'host,
                }
            }
            match fetched {
                Ok(Fetched::Refused(refusal)) => {
                    let now = Instant::now();
                    host.refuse(now);
                    c.refused += 1;
                    let status = match refusal {
                        Refusal::Status(status) => Some(status as i16),
                        _ => None,
                    };
                    let on_connection = status.is_none().then(|| refusal.to_string());
                    repo.local_act_failed(act.id, status, on_connection.as_deref())
                        .await?;
                    tracing::warn!(
                        host = %name,
                        %refusal,
                        url = %act.url,
                        refusals = host.refusals,
                        pause_s = host.paused_until.map(|u| u.saturating_duration_since(now).as_secs()),
                        closed = host.closed,
                        "actes: request refused, the host pauses"
                    );
                    break 'host;
                }
                Ok(Fetched::Status(status)) => {
                    c.failed += 1;
                    match status >= 500 {
                        true => host.fail(),
                        false => host.answered(),
                    }
                    repo.local_act_failed(act.id, Some(status as i16), None)
                        .await?;
                }
                Ok(fetched) => {
                    host.answered();
                    answer(repo, bucket, &act, fetched, &mut c).await?;
                }
                Err(e) => {
                    c.failed += 1;
                    host.fail();
                    repo.local_act_failed(act.id, None, Some(&e.to_string()))
                        .await?;
                    tracing::warn!(host = %name, url = %act.url, error = %e, "actes: fetch failed");
                }
            }
            if host.closed {
                tracing::warn!(host = %name, errors = host.errors, "actes: the host fails, closed for the run");
                break 'host;
            }
        }
    }
    Ok((name, host, c))
}

/// A WebDelib file that answers 404: its servlet page is asked, then the file again, each request
/// [`SPACING`] after the one before; `None` when the deadline comes. The servlet unpacks the
/// séance after it answers, so a file still missing then is failed for a later pass, not gone.
async fn unzip(
    client: &ActesClient,
    host: &mut Host,
    servlet: &str,
    file: &str,
    deadline: Option<Instant>,
) -> Option<lj_sources::error::Result<Fetched>> {
    let ready = host.ready_at().unwrap_or_else(Instant::now);
    if !wait_until(ready, deadline).await {
        return None;
    }
    host.ask(Instant::now());
    match client.status(servlet).await {
        Ok(200) => {}
        Ok(status @ (403 | 429 | 503)) => {
            return Some(Ok(Fetched::Refused(Refusal::Status(status))))
        }
        Ok(status @ (401 | 404 | 410)) => return Some(Ok(Fetched::Gone(status))),
        Ok(status) => return Some(Ok(Fetched::Status(status))),
        Err(e) => return Some(Err(e)),
    }
    let ready = host.ready_at().unwrap_or_else(Instant::now);
    if !wait_until(ready, deadline).await {
        return None;
    }
    host.ask(Instant::now());
    Some(match client.pdf(file).await {
        Ok(Fetched::Gone(404)) => Ok(Fetched::Status(404)),
        fetched => fetched,
    })
}

async fn answer(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    act: &LocalActQueued,
    fetched: Fetched,
    c: &mut FetchCounts,
) -> Result<()> {
    let (state, status, count) = match fetched {
        Fetched::Pdf(pdf) => return store(repo, bucket, act, pdf, c).await,
        Fetched::Gone(status) => ("gone", status, &mut c.gone),
        Fetched::NotPdf => ("not_pdf", 200, &mut c.not_pdf),
        Fetched::Oversized => ("oversized", 200, &mut c.oversized),
        Fetched::Refused(_) | Fetched::Status(_) => unreachable!("read_host answers those"),
    };
    repo.local_act_close(act.id, state, status as i16, None)
        .await?;
    *count += 1;
    Ok(())
}

/// Keeps the PDF and its pages' text in the bucket, the body and the pages awaiting the OCR in the row.
async fn store(
    repo: &DecisionRepository<'_>,
    bucket: &Bucket,
    act: &LocalActQueued,
    pdf: Vec<u8>,
    c: &mut FetchCounts,
) -> Result<()> {
    let checksum = xxhash_rust::xxh3::xxh3_64(&pdf) as i64;
    let pdf = Bytes::from(pdf);
    if let Err(e) = bucket.put(&key::acte(act.id, checksum), pdf.clone()).await {
        return unwritten(repo, act, e, c).await;
    }
    let Some(Layer { pages, text }) = layer(&pdf, &act.url).await? else {
        repo.local_act_close(act.id, "unreadable", 200, Some(checksum))
            .await?;
        c.unreadable += 1;
        return Ok(());
    };
    if let Err(e) = bucket
        .put_zstd(
            &key::acte_pages(act.id, checksum),
            &serde_json::to_vec(&pages)?,
        )
        .await
    {
        return unwritten(repo, act, e, c).await;
    }
    let ocr_pages: Vec<i32> = (1..)
        .zip(&pages)
        .filter(|(_, page)| page.is_none())
        .map(|(n, _)| n)
        .collect();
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
    repo.local_act_read(&LocalActRead {
        id: act.id,
        pdf_checksum: checksum,
        page_count: i32::try_from(pages.len())?,
        ocr_pages: &ocr_pages,
        body: &body,
    })
    .await?;
    Ok(())
}

/// A write the bucket refused leaves the act in the queue, counted as a failure, and the run reads on.
async fn unwritten(
    repo: &DecisionRepository<'_>,
    act: &LocalActQueued,
    error: lj_bucket::Error,
    c: &mut FetchCounts,
) -> Result<()> {
    tracing::warn!(url = %act.url, %error, "actes: the bucket refused a write, the act stays queued");
    repo.local_act_failed(act.id, None, Some("bucket write refused"))
        .await?;
    c.failed += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_header_is_scdl_shaped_when_it_names_the_subject_and_the_file_in_any_case() {
        let megalis = header(&[
            "COLL_NOM",
            "COLL_SIRET",
            "DELIB_ID",
            "DELIB_DATE",
            "DELIB_MATIERE_CODE",
            "DELIB_MATIERE_NOM",
            "DELIB_OBJET",
            "BUDGET_ANNEE",
            "DELIB_URL",
        ]);
        assert_eq!(
            Scdl::of(&megalis),
            Some(Scdl {
                subject: 6,
                url: 8,
                authority: Some(0),
                siret: Some(1),
                number: Some(2),
                date: Some(3),
                kind: None,
            })
        );
        let portal = header(&["delib_date", "delib_objet", " delib_url", "type_acte"]);
        assert_eq!(
            Scdl::of(&portal),
            Some(Scdl {
                subject: 1,
                url: 2,
                authority: None,
                siret: None,
                number: None,
                date: Some(0),
                kind: Some(3),
            })
        );
        let own = header(&[
            "COLL_NOM",
            "COLL_SIRET",
            "DELIB_ID",
            "DELIB_OBJET",
            "fichier",
        ]);
        assert_eq!(Scdl::of(&own), None);
        assert_eq!(
            Scdl::of(&header(&["Nom de la collectivité", "Objet", "Lien"])),
            None
        );
    }

    #[test]
    fn a_siret_gives_its_siren_when_the_first_nine_digits_pass_the_luhn_check() {
        assert_eq!(siren("21350058000013").as_deref(), Some("213500580"));
        assert_eq!(siren("20 001 374 600 017").as_deref(), Some("200013746"));
        assert_eq!(siren("213500580").as_deref(), Some("213500580"));
        assert_eq!(siren("21350058100013"), None);
        assert_eq!(siren("2,19301E+13"), None);
        assert_eq!(siren("2135005800001"), None);
        assert_eq!(siren("DELIB2025"), None);
    }

    #[test]
    fn a_url_an_earlier_row_gave_leaves_the_row_kept_under_its_own_fields() {
        let scdl = Scdl::of(&header(&["DELIB_OBJET", "DELIB_URL", "DELIB_ID"])).unwrap();
        let portal = "https://e-deliberations.finistere.fr/recherche";
        let (communes, mut urls, mut c) = (HashMap::new(), HashSet::new(), ListCounts::default());
        let mut act = |row: &[&str]| scdl.act(&header(row), "CD29", &communes, &mut urls, &mut c);
        let first = act(&["Budget", portal, "CP-1"]);
        let second = act(&["Voirie", portal, "CP-2"]);
        let none = act(&["Voirie", "", "CP-2"]);
        assert_eq!(
            (first.id, first.url.as_deref()),
            (url_id(portal), Some(portal))
        );
        assert_eq!((second.url, second.id), (None, none.id));
        assert_eq!((c.shared_url, c.no_url), (1, 1));
    }

    #[test]
    fn the_date_forms_the_feeds_use_are_read_and_the_others_left() {
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        assert_eq!(act_date("2025-02-03"), day(2025, 2, 3));
        assert_eq!(act_date("2020-06-08 00:00:00"), day(2020, 6, 8));
        assert_eq!(act_date("2020-06-08T00:00:00+02:00"), day(2020, 6, 8));
        assert_eq!(act_date("2019/01/28 00:00:00+00"), day(2019, 1, 28));
        assert_eq!(act_date("25/03/2022"), day(2022, 3, 25));
        assert_eq!(act_date("05/06/2025"), day(2025, 6, 5));
        assert_eq!(act_date("2/19/2025"), day(2025, 2, 19));
        assert_eq!(act_date("5/6/2025"), day(2025, 5, 6));
        assert_eq!(act_date("02/19/2025"), None);
        assert_eq!(act_date("23/052019"), None);
        assert_eq!(act_date("--"), None);
        assert_eq!(act_date("PREF040"), None);
    }

    #[test]
    fn a_host_is_asked_2_s_apart_and_its_refusals_pause_it_longer_until_the_fourth_closes_it() {
        let t0 = Instant::now();
        let second = Duration::from_secs(1);
        let mut host = Host::default();
        assert_eq!(host.ready_at(), None);
        host.ask(t0);
        assert_eq!(host.ready_at(), Some(t0 + SPACING));
        host.refuse(t0);
        assert!(host.held(t0 + FIRST_PAUSE - second));
        assert!(!host.held(t0 + FIRST_PAUSE));
        let t1 = t0 + FIRST_PAUSE;
        host.refuse(t1);
        assert!(host.held(t1 + FIRST_PAUSE * 2 - second));
        assert!(!host.held(t1 + FIRST_PAUSE * 2));
        host.answered();
        let t2 = t1 + FIRST_PAUSE * 2;
        host.refuse(t2);
        assert!(!host.held(t2 + FIRST_PAUSE));
        for _ in 1..MAX_REFUSALS {
            host.refuse(t2);
        }
        assert!(host.closed && host.held(t2 + FIRST_PAUSE * 100));
    }

    #[test]
    fn failures_in_a_row_close_a_host_and_the_others_resume_after_their_pause() {
        let t0 = Instant::now();
        let mut hosts: HashMap<String, Host> = HashMap::new();
        let failing = hosts.entry("eadm.example.fr".to_string()).or_default();
        for _ in 1..MAX_ERRORS {
            failing.fail();
        }
        failing.answered();
        failing.fail();
        assert!(!failing.closed);
        for _ in 1..MAX_ERRORS {
            failing.fail();
        }
        assert!(failing.closed);
        failing.paused_until = Some(t0 + FIRST_PAUSE);
        hosts
            .entry("data.megalis.bretagne.bzh".to_string())
            .or_default()
            .refuse(t0);
        assert_eq!(next_resume(&hosts, t0), Some(t0 + FIRST_PAUSE));
        assert_eq!(next_resume(&hosts, t0 + FIRST_PAUSE), None);
    }
}
