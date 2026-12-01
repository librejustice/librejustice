//! entscheidsuche.ch: the decisions of the Swiss courts its index serves, each page loaded
//! by the standard upsert path then kept under `<state_dir>/ingest/entscheidsuche/pages/`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

use lj_bucket::{key, Bucket};
use lj_core::chamber::Seat;
use lj_llm::mistral::MistralError;
use lj_parse::{
    court_names, entscheidsuche_scan, parse_appenzell_volume, parse_entscheidsuche,
    report_publication, EntscheidsucheParsed, APPENZELL_VOLUMES, REPORTS, SWISS_COURTS,
};
use lj_pg::db::Connection;
use lj_sources::entscheidsuche::{EntscheidsucheClient, Hit, Listed, PAGE, TEXT_CAP};
use lj_store::repository::{DecisionRepository, ExtractedFields, JurisdictionRow};

use crate::config::Settings;
use crate::ocr::{self, Ocr};

use super::batch::run_stream;
use super::europe::europe_pool;
use super::{content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode};

/// The daily run starts no page past this, the rest waiting for the next run.
const BUDGET: Duration = Duration::from_secs(1_200);
/// The weekly catch-up starts no fetch past this, its listing of 750,000 ids taking 1,500 s.
const CATCH_UP_BUDGET: Duration = Duration::from_secs(4_200);

fn dir(settings: &Settings) -> PathBuf {
    settings.state_dir.join("ingest/entscheidsuche")
}

/// The stock's last id until it is read whole, then the latest day scraped; `after` also holds
/// where a daily run stopped, the next one resuming there over the same days.
#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    after: Option<String>,
    stock_done: bool,
    scraped: Option<String>,
}

impl Cursor {
    fn read(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(raw) => Ok(serde_json::from_slice(&raw)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, path: &Path) -> Result<()> {
        write_json(path, self)
    }
}

/// The decisions of the Federal Court's own feed the reports of volume 126 on publish, by report
/// id, with the latest day a report was scraped.
#[derive(Default, Serialize, Deserialize)]
struct Publications {
    scraped: Option<String>,
    reports: BTreeMap<String, Published>,
}

/// The decision a report publishes, by its docket and day, and the dockets it takes from it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Published {
    docket: String,
    day: String,
    dockets: Vec<String>,
}

/// Each published docket's key, with the dockets a decision of that docket on that day takes.
type ByDocket = HashMap<String, Vec<(String, Vec<String>)>>;

impl Publications {
    fn read(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(raw) => Ok(serde_json::from_slice(&raw)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn by_docket(&self) -> ByDocket {
        let mut by: ByDocket = HashMap::new();
        for p in self.reports.values() {
            by.entry(lj_core::docket_key::docket_key(&p.docket))
                .or_default()
                .push((p.day.clone(), p.dockets.clone()));
        }
        by
    }
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&part, path)?;
    Ok(())
}

/// The documents a run read without loading their whole text, refused by the parse or cut by the
/// index with no original to read, by id, with their [`visit`]: the catch-up reads one again only
/// once its spider scraped it again or the parse changed.
fn read_unread(path: &Path) -> Result<HashMap<String, String>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e.into()),
    }
}

/// The day a document was scraped and the parse's version, `2026-11-01/1`.
fn visit(scrapedate: &str) -> String {
    format!("{scrapedate}/{}", lj_parse::ENTSCHEIDSUCHE_PARSE_VERSION)
}

/// Each chamber's French label, by its id.
fn chamber_labels(facets: &Value) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    for canton in facets.as_object().into_iter().flat_map(|o| o.values()) {
        for court in canton
            .get("gerichte")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|o| o.values())
        {
            for (id, chamber) in court
                .get("kammern")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if let Some(fr) = chamber.get("fr").and_then(Value::as_str) {
                    labels.insert(id.clone(), fr.trim().to_string());
                }
            }
        }
    }
    labels
}

/// The document without its `source` fields, which name the index run that harvested it and
/// change at every reindexing of an unchanged decision.
fn checksummed(mut doc: Value) -> Vec<u8> {
    if let Some(doc) = doc.as_object_mut() {
        doc.remove("source");
    }
    if let Some(attachment) = doc.get_mut("attachment").and_then(Value::as_object_mut) {
        attachment.remove("source");
    }
    serde_json::to_vec(&doc).expect("a JSON value serialises")
}

/// The dockets a decision of the Federal Court's own feed takes from the reports publishing it:
/// those naming one of its dockets on its day.
fn published_dockets(decision: &lj_core::decision::Decision, published: &ByDocket) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for docket in decision.numero_dossiers.iter().flatten() {
        for (day, dockets) in published
            .get(&lj_core::docket_key::docket_key(docket))
            .into_iter()
            .flatten()
        {
            if decision.date_lecture.as_deref() == Some(day.as_str()) {
                out.extend(
                    dockets
                        .iter()
                        .filter(|d| !out.contains(d))
                        .cloned()
                        .collect::<Vec<_>>(),
                );
            }
        }
    }
    out
}

fn candidate(
    hit: &Hit,
    chambers: &HashMap<String, String>,
    original: Option<&str>,
    published: &ByDocket,
) -> Result<Candidate> {
    let raw = hit.source.get();
    let doc: Value = serde_json::from_str(raw)?;
    let chamber_id: Option<String> = doc
        .get("hierarchy")
        .and_then(|h| h.get(2))
        .and_then(Value::as_str)
        .map(str::to_string);
    let chamber = chamber_id
        .and_then(|id| chambers.get(&id))
        .map(String::as_str);
    let parsed = parse_entscheidsuche(raw, chamber, original)?;
    Ok(build(
        parsed,
        checksummed(doc),
        original.is_some(),
        published,
    ))
}

/// The decisions an Appenzell yearly volume's entries are, each its own payload: the volume's
/// and the entry's name.
fn volume_candidates(hit: &Hit, original: Option<&str>) -> Result<Vec<Candidate>> {
    let raw = hit.source.get();
    let doc: Value = serde_json::from_str(raw)?;
    Ok(parse_appenzell_volume(raw, original)?
        .into_iter()
        .map(|parsed| {
            let mut payload = checksummed(doc.clone());
            payload
                .extend_from_slice(format!("\nentry:{}", parsed.source_fields["entry"]).as_bytes());
            build(parsed, payload, original.is_some(), &ByDocket::new())
        })
        .collect())
}

/// A parsed decision as the stream writes it, its checksum over `payload`.
fn build(
    mut parsed: EntscheidsucheParsed,
    mut payload: Vec<u8>,
    from_original: bool,
    published: &ByDocket,
) -> Candidate {
    let publications = published_dockets(&parsed.decision, published);
    if !publications.is_empty() {
        let dockets = parsed.decision.numero_dossiers.get_or_insert_with(Vec::new);
        dockets.extend(
            publications
                .iter()
                .filter(|d| !dockets.contains(d))
                .cloned()
                .collect::<Vec<_>>(),
        );
        if let Some(references) = parsed.source_fields["references"].as_array_mut() {
            references.extend(publications.iter().map(|d| Value::from(d.as_str())));
        }
    }
    let court = parsed.court;
    let seat = Seat {
        jurisdiction_type: court.jurisdiction_type.to_string(),
        jurisdiction_code: Some(court.code.to_string()),
        ..Default::default()
    };
    let extracted = ExtractedFields {
        date_lecture: parsed
            .decision
            .date_lecture
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()),
        docket_numbers: parsed.decision.numero_dossiers.clone().unwrap_or_default(),
        seat_paths: seat.paths(),
        seat: Some(seat),
        jurisdiction: Some(JurisdictionRow {
            code: court.code.to_string(),
            source_code: court.code.to_string(),
            jurisdiction_type: court.jurisdiction_type.to_string(),
            city: None,
            label: court.label.to_string(),
            place: Some(court.place.to_string()),
        }),
        ..Default::default()
    };
    // A text read from the original is another payload than the index's cut one, which the
    // checksum alone would skip.
    if from_original {
        payload.extend_from_slice(b"\ntext_from_original");
    }
    // A report naming the decision later is another payload too.
    for docket in &publications {
        payload.extend_from_slice(format!("\npublished:{docket}").as_bytes());
    }
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(&payload),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: Some(extracted),
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: "json".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    }
}

/// The text of the file the index read a document from, when the index cut its own text: `None`
/// for a whole text.
async fn original_text(client: &EntscheidsucheClient, hit: &Hit) -> Result<Option<String>> {
    let doc: Value = serde_json::from_str(hit.source.get())?;
    let attachment = doc.get("attachment");
    let field = |k: &str| attachment.and_then(|a| a.get(k));
    if field("content_length")
        .and_then(Value::as_u64)
        .is_none_or(|l| l < TEXT_CAP)
    {
        return Ok(None);
    }
    let url = field("content_url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("entscheidsuche {}: cut text without content_url", hit.id))?;
    let bytes = client.original(url).await?;
    let text = match field("content_type").and_then(Value::as_str) {
        Some("application/pdf") => lj_sources::pdf::pdftotext_extract(&bytes)?,
        _ => lj_sources::html_strip::strip_html(&String::from_utf8_lossy(&bytes)),
    };
    Ok(Some(text))
}

/// What the OCR made of a scan's file.
enum Scan {
    /// Its text, from the answer the bucket keeps or read now.
    Read(String),
    /// Its file unreadable, or refused by the OCR.
    Unread,
    /// No key reads it now, or the run is past its budget: no run visited it.
    Waiting,
}

/// Whether the OCR failed for want of a key rather than on the file.
fn ocr_waits(e: &anyhow::Error) -> bool {
    match e.downcast_ref::<MistralError>() {
        Some(MistralError::Status(code)) => matches!(code, 401 | 402 | 429) || *code >= 500,
        Some(MistralError::ImageTooLarge) | None => false,
        Some(_) => true,
    }
}

/// Pages the cursor trails the fetch by: the stream holds at most 1,280 candidates, 6.4 pages, a
/// crash can leave unwritten.
const CURSOR_LAG: usize = 8;

/// One page of hits after another into the stream, each page kept, what it could not read whole
/// and the latest day scraped noted.
struct Loader<'a> {
    client: &'a EntscheidsucheClient,
    chambers: &'a HashMap<String, String>,
    /// The dockets the reports of volume 126 on lend the decisions they publish.
    published: ByDocket,
    pages: &'a Path,
    bucket: &'a Bucket,
    ocr: Option<Ocr>,
    conn: &'a Connection,
    /// Past it, a scan waits for the next run rather than for the OCR.
    deadline: Option<Instant>,
    unread: HashMap<String, String>,
    read: usize,
    refusals: usize,
    originals: usize,
    originals_missing: usize,
    scans: usize,
    scans_waiting: usize,
    scraped: Option<String>,
    /// Waited after each page, so that its writes reach the base spread out.
    pace: Option<Duration>,
}

fn scrapedate(hit: &Hit) -> Result<String> {
    let doc: Value = serde_json::from_str(hit.source.get())?;
    Ok(doc
        .get("scrapedate")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string())
}

/// Mistral's text of a document's file; a printed report's keeps each page's running head, by
/// which the parse finds the page the report opens on.
fn ocr_text(id: &str, pages: &[Value]) -> String {
    if id.starts_with("CH_BGB_") {
        ocr::text_with_heads(pages)
    } else {
        ocr::text(pages)
    }
}

impl Loader<'_> {
    /// The text the OCR read from the file of a printed report whose text layer a run refused, from
    /// the answer the bucket keeps; `None` for any other document and for a scan, which
    /// [`Self::scan`] reads.
    async fn printed_ocr(&self, hit: &Hit) -> Result<Option<String>> {
        if !hit.id.starts_with("CH_BGB_")
            || entscheidsuche_scan(&serde_json::from_str(hit.source.get())?)
        {
            return Ok(None);
        }
        Ok(
            ocr::kept::<Vec<Value>>(self.bucket, &key::entscheidsuche_ocr(&hit.id))
                .await?
                .map(|pages| ocr_text(&hit.id, &pages)),
        )
    }

    /// The text of an [`entscheidsuche_scan`]'s file, `None` for any other document: Mistral's
    /// answer the bucket keeps, else the file fetched and read by the OCR, its answer kept.
    async fn scan(&self, hit: &Hit) -> Result<Option<Scan>> {
        let doc: Value = serde_json::from_str(hit.source.get())?;
        if !entscheidsuche_scan(&doc) {
            return Ok(None);
        }
        let answer = key::entscheidsuche_ocr(&hit.id);
        if let Some(pages) = ocr::kept::<Vec<Value>>(self.bucket, &answer).await? {
            return Ok(Some(Scan::Read(ocr_text(&hit.id, &pages))));
        }
        let past = self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline);
        let Some(ocr) = self.ocr.as_ref().filter(|ocr| !ocr.spent() && !past) else {
            return Ok(Some(Scan::Waiting));
        };
        let url = doc
            .pointer("/attachment/content_url")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("entscheidsuche {}: scan without content_url", hit.id))?;
        let pdf = match self.client.original(url).await {
            Ok(pdf) => pdf,
            Err(e) => {
                tracing::debug!(id = %hit.id, error = %e, "entscheidsuche scan unreadable");
                return Ok(Some(Scan::Unread));
            }
        };
        Ok(Some(
            match ocr.document_kept(self.bucket, &answer, &pdf, &hit.id).await {
                Ok(reading) => Scan::Read(ocr_text(&hit.id, &reading.pages)),
                Err(e) if ocr_waits(&e) => {
                    tracing::warn!(id = %hit.id, error = %e, "entscheidsuche: a scan waits for a Mistral key");
                    Scan::Waiting
                }
                Err(e) => {
                    tracing::warn!(id = %hit.id, error = %e, "entscheidsuche: the OCR of a scan failed");
                    Scan::Unread
                }
            },
        ))
    }

    /// `false` once the stream stopped taking candidates.
    async fn load(&mut self, hits: &[Hit], tx: &mpsc::Sender<Candidate>) -> Result<bool> {
        for hit in hits {
            let kept = self.printed_ocr(hit).await?;
            let read = match kept {
                Some(text) => Ok(Some(text)),
                None => original_text(self.client, hit).await,
            };
            let (original, missing) = match read {
                Ok(None) => match self.scan(hit).await? {
                    Some(Scan::Read(text)) => {
                        self.scans += 1;
                        (Some(text), false)
                    }
                    Some(Scan::Unread) => (None, true),
                    Some(Scan::Waiting) => {
                        self.scans_waiting += 1;
                        continue;
                    }
                    None => (None, false),
                },
                Ok(original) => (original, false),
                Err(e) => {
                    tracing::debug!(id = %hit.id, error = %e, "entscheidsuche original unreadable");
                    (None, true)
                }
            };
            self.originals += usize::from(original.is_some());
            self.originals_missing += usize::from(missing);
            let built = if hit.id.starts_with(APPENZELL_VOLUMES) {
                volume_candidates(hit, original.as_deref())
            } else {
                candidate(hit, self.chambers, original.as_deref(), &self.published).map(|c| vec![c])
            };
            match built {
                Ok(candidates) => {
                    let day = Some(scrapedate(hit)?).filter(|d| !d.is_empty());
                    if day > self.scraped {
                        self.scraped = day;
                    }
                    if missing {
                        self.unread.insert(hit.id.clone(), visit(&scrapedate(hit)?));
                    } else {
                        self.unread.remove(&hit.id);
                    }
                    for c in candidates {
                        if tx.send(c).await.is_err() {
                            return Ok(false);
                        }
                    }
                }
                Err(e) => {
                    tracing::debug!(id = %hit.id, error = %e, "entscheidsuche document refused");
                    self.unread.insert(hit.id.clone(), visit(&scrapedate(hit)?));
                    self.refusals += 1;
                }
            }
        }
        if let Some(last) = hits.last() {
            let lines: String = hits
                .iter()
                .map(|h| format!("{}\n", h.source.get()))
                .collect();
            std::fs::write(
                self.pages.join(format!("{}.jsonl", file_name(&last.id))),
                lines,
            )?;
        }
        self.read += hits.len();
        if let Some(ocr) = &self.ocr {
            ocr.park_spent(&DecisionRepository::new(self.conn)).await?;
        }
        if let Some(pace) = self.pace {
            tokio::time::sleep(pace).await;
        }
        tracing::info!(
            read = self.read,
            refused = self.refusals,
            originals = self.originals,
            originals_missing = self.originals_missing,
            scans = self.scans,
            scans_waiting = self.scans_waiting,
            "entscheidsuche sync"
        );
        Ok(true)
    }

    /// Writes what it could not read whole over the file as it stands now, which another set of
    /// courts may have written since this run read it.
    fn save_unread(&self, path: &Path, read: &HashMap<String, String>) -> Result<()> {
        let mut now = read_unread(path)?;
        for id in read.keys().filter(|id| !self.unread.contains_key(*id)) {
            now.remove(id);
        }
        now.extend(self.unread.clone());
        write_json(path, &now)
    }
}

/// Why the catch-up reads a document again.
#[derive(Debug, Default, PartialEq)]
struct Wanted {
    ids: Vec<String>,
    absent: usize,
    rescraped: usize,
    cut: usize,
}

/// The documents of the listing the base does not hold as the index serves them: absent, scraped
/// again since the base read them, or cut by the index where the base kept the cut text; an
/// absent or cut one only when no run read it at its scrape day under the current parse.
fn wanted(
    listed: &[Listed],
    held: &HashMap<String, (Option<String>, bool)>,
    unread: &HashMap<String, String>,
) -> Wanted {
    let mut w = Wanted::default();
    for l in listed {
        let visited =
            unread.get(&l.id) == Some(&visit(l.scrapedate.as_deref().unwrap_or_default()));
        let want = match held.get(&l.id) {
            None => {
                w.absent += usize::from(!visited);
                !visited
            }
            Some((scraped, _)) if *scraped != l.scrapedate => {
                w.rescraped += 1;
                true
            }
            Some((_, from_original)) if l.cut && !from_original && !visited => {
                w.cut += 1;
                true
            }
            Some(_) => false,
        };
        if want {
            w.ids.push(l.id.clone());
        }
    }
    w
}

/// Reads the stock from where it stopped, then the days scraped since the last run. `courts`
/// narrows it to some courts or chambers, each set with its own cursor; `full` spends no time
/// budget; `limit` stops after that many documents. `missing` lists the index's ids instead and
/// reads every document the base does not hold as the index serves it, or with `rewrite` every
/// listed one, its decision written again. `pace` waits between pages. `publications` reads the
/// reports of volume 126 on alone, which the daily run over every court also reads once the map
/// of their publications holds a day. `ocr_printed` reads by the OCR the printed reports a run
/// refused, or those it names.
#[allow(clippy::too_many_arguments)]
pub async fn sync_entscheidsuche(
    full: bool,
    limit: Option<usize>,
    courts: &[String],
    missing: bool,
    rewrite: bool,
    pace: Option<Duration>,
    publications: bool,
    ocr_printed: Option<&[String]>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let dir = dir(&settings);
    let pages = dir.join("pages");
    std::fs::create_dir_all(&pages)?;
    let mut courts: Vec<&str> = courts.iter().map(String::as_str).collect();
    let taken = |id: &str| {
        SWISS_COURTS
            .iter()
            .chain(&REPORTS)
            .map(|court| court.id)
            .chain([APPENZELL_VOLUMES])
            .any(|court| {
                id.strip_prefix(court)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('_'))
            })
    };
    if let Some(unknown) = courts.iter().find(|c| !taken(c)) {
        bail!("entscheidsuche: court {unknown} is not taken");
    }
    courts.sort_unstable();
    courts.dedup();
    let set = courts.join("+");
    let cursor_path = if courts.is_empty() {
        dir.join("cursor.json")
    } else {
        dir.join(format!("cursor-{set}.json"))
    };
    let every_court = courts.is_empty();
    if every_court {
        courts = SWISS_COURTS
            .iter()
            .chain(&REPORTS)
            .map(|c| c.id)
            .chain([APPENZELL_VOLUMES])
            .collect();
    }
    let unread_path = dir.join("unread.json");
    let unread = read_unread(&unread_path)?;

    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let write_conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn)
        .entscheidsuche_lock(&set)
        .await?
    {
        tracing::info!(courts = %set, "entscheidsuche sync: another run holds the lock");
        return Ok(());
    }
    let client = EntscheidsucheClient::new(&settings.egress_proxy)?;
    let facets = client.facets().await?;
    let chambers = chamber_labels(&facets);
    let named = DecisionRepository::new(&write_conn)
        .write_jurisdiction_names(&court_names(&facets))
        .await?;
    tracing::info!(named, "entscheidsuche sync: court names written");
    let bucket = settings.bucket()?;
    let mut loader = Loader {
        client: &client,
        chambers: &chambers,
        published: HashMap::new(),
        pages: &pages,
        bucket: &bucket,
        ocr: Ocr::from_pool(&DecisionRepository::new(&conn)).await?,
        conn: &conn,
        deadline: None,
        unread: unread.clone(),
        read: 0,
        refusals: 0,
        originals: 0,
        originals_missing: 0,
        scans: 0,
        scans_waiting: 0,
        scraped: None,
        pace,
    };
    let publications_path = dir.join("publications.json");
    let map = Publications::read(&publications_path)?;
    loader.published = map.by_docket();
    if publications || (every_court && !missing && map.scraped.is_some()) {
        read_publications(
            &conn,
            &write_conn,
            &mut loader,
            map,
            &publications_path,
            full,
        )
        .await?;
    }
    if let Some(ids) = ocr_printed {
        read_printed_by_ocr(&conn, &write_conn, &mut loader, &unread, ids, limit).await?;
    }
    if publications || ocr_printed.is_some() {
        loader.save_unread(&unread_path, &unread)?;
        return Ok(());
    }
    if missing {
        catch_up(
            &conn,
            &write_conn,
            &mut loader,
            &courts,
            full,
            limit,
            &unread,
            rewrite,
        )
        .await?;
    } else {
        window(
            &conn,
            &write_conn,
            &mut loader,
            &courts,
            full,
            limit,
            &cursor_path,
        )
        .await?;
    }
    loader.save_unread(&unread_path, &unread)?;
    Ok(())
}

/// Printed reports fetched by id at a time in the OCR's re-read.
const OCR_CHUNK: usize = 20;

/// Reads by the OCR the file of each printed report a run refused, or of each one `ids` names, keeps
/// Mistral's answer in the bucket, then loads the report again from it. The files are fetched and
/// read one after the other; a file read before is not sent again. Stops once no key reads.
async fn read_printed_by_ocr(
    conn: &Connection,
    write_conn: &Connection,
    loader: &mut Loader<'_>,
    unread: &HashMap<String, String>,
    ids: &[String],
    limit: Option<usize>,
) -> Result<()> {
    let mut wanted: Vec<String> = if ids.is_empty() {
        unread
            .keys()
            .filter(|id| id.starts_with("CH_BGB_"))
            .cloned()
            .collect()
    } else {
        ids.to_vec()
    };
    wanted.sort();
    wanted.truncate(limit.unwrap_or(wanted.len()));
    tracing::warn!(
        printed = wanted.len(),
        "entscheidsuche ocr: printed reports to read"
    );
    let (mut read, mut failed, mut stopped) = (0usize, 0usize, false);
    let (read_ref, failed_ref, stopped_ref, loader_ref) =
        (&mut read, &mut failed, &mut stopped, &mut *loader);
    let counts = run_stream(conn, write_conn, IngestMode::MissingHash, |tx| async move {
        for chunk in wanted.chunks(OCR_CHUNK) {
            let chunk: Vec<&str> = chunk.iter().map(String::as_str).collect();
            let hits = loader_ref.client.by_ids(&chunk).await?;
            for hit in &hits {
                let answer = key::entscheidsuche_ocr(&hit.id);
                if ocr::kept::<Vec<Value>>(loader_ref.bucket, &answer)
                    .await?
                    .is_some()
                {
                    continue;
                }
                let Some(ocr) = loader_ref.ocr.as_ref().filter(|ocr| !ocr.spent()) else {
                    *stopped_ref = true;
                    break;
                };
                let doc: Value = serde_json::from_str(hit.source.get())?;
                let url = doc
                    .pointer("/attachment/content_url")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow!("entscheidsuche {}: no content_url", hit.id))?;
                let pdf = match loader_ref.client.original(url).await {
                    Ok(pdf) => pdf,
                    Err(e) => {
                        tracing::warn!(id = %hit.id, error = %e, "entscheidsuche ocr: a file was not fetched");
                        *failed_ref += 1;
                        continue;
                    }
                };
                match ocr
                    .document_kept(loader_ref.bucket, &answer, &pdf, &hit.id)
                    .await
                {
                    Ok(_) => *read_ref += 1,
                    Err(e) if ocr_waits(&e) => {
                        tracing::warn!(id = %hit.id, error = %e, "entscheidsuche ocr: no key reads, the run stops");
                        *stopped_ref = true;
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(id = %hit.id, error = %e, "entscheidsuche ocr: a file was not read");
                        *failed_ref += 1;
                    }
                }
            }
            if !loader_ref.load(&hits, &tx).await? || *stopped_ref {
                break;
            }
        }
        Ok(IngestCounts::default())
    })
    .await?;
    tracing::warn!(
        read,
        failed,
        stopped,
        refused = loader.refusals,
        created = counts.created,
        updated = counts.updated,
        errors = counts.errors,
        "entscheidsuche ocr done"
    );
    Ok(())
}

/// Reads the reports of volume 126 on scraped since the map's day, or every one when `full`,
/// notes the decision each publishes, then writes again the Federal Court's decisions a report
/// newly names, so that they take its reference among their dockets.
async fn read_publications(
    conn: &Connection,
    write_conn: &Connection,
    loader: &mut Loader<'_>,
    mut map: Publications,
    path: &Path,
    full: bool,
) -> Result<()> {
    let since = (!full).then(|| map.scraped.clone()).flatten();
    let (mut after, mut read, mut unnamed) = (None::<String>, 0usize, 0usize);
    let mut named: Vec<String> = Vec::new();
    loop {
        let hits = loader
            .client
            .later_reports(after.as_deref(), since.as_deref())
            .await?;
        let Some(last) = hits.last() else {
            break;
        };
        after = Some(last.id.clone());
        for hit in &hits {
            read += 1;
            let doc: Value = serde_json::from_str(hit.source.get())?;
            let scraped = doc
                .get("scrapedate")
                .and_then(Value::as_str)
                .map(str::to_string);
            if scraped > map.scraped {
                map.scraped = scraped;
            }
            let Some(p) = report_publication(&doc) else {
                unnamed += 1;
                continue;
            };
            let published = Published {
                dockets: p.dockets(),
                docket: p.docket,
                day: p.day.to_string(),
            };
            if map.reports.get(&hit.id) != Some(&published) {
                named.push(published.docket.clone());
                map.reports.insert(hit.id.clone(), published);
            }
        }
    }
    write_json(path, &map)?;
    loader.published = map.by_docket();
    let ids = DecisionRepository::new(conn)
        .federal_court_documents(&named)
        .await?;
    tracing::warn!(
        read,
        unnamed,
        named = named.len(),
        documents = ids.len(),
        "entscheidsuche publications: reports read"
    );
    let loader_ref = &mut *loader;
    let counts = run_stream(conn, write_conn, IngestMode::MissingHash, |tx| async move {
        for chunk in ids.chunks(PAGE) {
            let chunk: Vec<&str> = chunk.iter().map(String::as_str).collect();
            let hits = loader_ref.client.by_ids(&chunk).await?;
            if !loader_ref.load(&hits, &tx).await? {
                break;
            }
        }
        Ok(IngestCounts::default())
    })
    .await?;
    tracing::warn!(
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "entscheidsuche publications: decisions written again"
    );
    Ok(())
}

/// The stock from the cursor's id, or once it is read whole, the days scraped since the cursor's.
async fn window(
    conn: &Connection,
    write_conn: &Connection,
    loader: &mut Loader<'_>,
    courts: &[&str],
    full: bool,
    limit: Option<usize>,
    cursor_path: &Path,
) -> Result<()> {
    let mut cursor = Cursor::read(cursor_path)?;
    let since = cursor.stock_done.then(|| cursor.scraped.clone()).flatten();
    loader.scraped = cursor.scraped.clone();
    tracing::info!(stock = !cursor.stock_done, after = ?cursor.after, since = ?since, "entscheidsuche sync: start");

    let mut ended = false;
    loader.deadline = (!full).then(|| Instant::now() + BUDGET);
    let (cursor_ref, ended_ref, loader_ref) = (&mut cursor, &mut ended, &mut *loader);
    let counts = run_stream(conn, write_conn, IngestMode::MissingHash, |tx| async move {
        let started = Instant::now();
        let mut after = cursor_ref.after.clone();
        let mut trail: VecDeque<String> = VecDeque::new();
        while limit.is_none_or(|l| loader_ref.read < l) && (full || started.elapsed() < BUDGET) {
            let hits = loader_ref
                .client
                .page(courts, after.as_deref(), since.as_deref())
                .await?;
            let Some(last) = hits.last() else {
                *ended_ref = true;
                break;
            };
            let last = last.id.clone();
            if !loader_ref.load(&hits, &tx).await? {
                return Ok(IngestCounts::default());
            }
            after = Some(last.clone());
            trail.push_back(last);
            if trail.len() > CURSOR_LAG {
                cursor_ref.after = trail.pop_front();
                if !cursor_ref.stock_done {
                    cursor_ref.scraped = loader_ref.scraped.clone();
                }
                cursor_ref.write(cursor_path)?;
            }
        }
        Ok(IngestCounts::default())
    })
    .await?;
    if ended {
        cursor.stock_done = true;
        cursor.after = None;
        cursor.scraped = loader.scraped.clone();
        cursor.write(cursor_path)?;
    } else {
        tracing::warn!(
            read = loader.read,
            after = ?cursor.after,
            "entscheidsuche sync: stopped before the end, the next run resumes"
        );
    }
    tracing::warn!(
        read = loader.read,
        refused = loader.refusals,
        originals = loader.originals,
        originals_missing = loader.originals_missing,
        scans = loader.scans,
        scans_waiting = loader.scans_waiting,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "entscheidsuche sync done"
    );
    Ok(())
}

/// Lists the index's ids for `courts` and reads the documents [`wanted`] names, or every listed
/// one when `rewrite`.
#[allow(clippy::too_many_arguments)]
async fn catch_up(
    conn: &Connection,
    write_conn: &Connection,
    loader: &mut Loader<'_>,
    courts: &[&str],
    full: bool,
    limit: Option<usize>,
    unread: &HashMap<String, String>,
    rewrite: bool,
) -> Result<()> {
    let started = Instant::now();
    let mut listed: Vec<Listed> = Vec::new();
    loop {
        let page = loader
            .client
            .listing(courts, listed.last().map(|l| l.id.as_str()))
            .await?;
        if page.is_empty() {
            break;
        }
        listed.extend(page);
        tracing::info!(listed = listed.len(), "entscheidsuche catch-up: listing");
    }
    let held: HashMap<String, (Option<String>, bool)> = DecisionRepository::new(conn)
        .entscheidsuche_held()
        .await?
        .into_iter()
        // An entry of a yearly volume is held under the volume's id and its own name.
        .map(|(id, scraped, original)| {
            let volume = id
                .split_once('/')
                .map_or(id.as_str(), |(v, _)| v)
                .to_string();
            (volume, (scraped, original))
        })
        .collect();
    let in_index: std::collections::HashSet<&str> = listed.iter().map(|l| l.id.as_str()).collect();
    let gone = held
        .keys()
        .filter(|id| {
            courts
                .iter()
                .any(|c| id.strip_prefix(c).is_some_and(|rest| rest.starts_with('_')))
                && !in_index.contains(id.as_str())
        })
        .count();
    let w = wanted(&listed, &held, unread);
    tracing::warn!(
        listed = listed.len(),
        absent = w.absent,
        rescraped = w.rescraped,
        cut = w.cut,
        held_gone_from_index = gone,
        rewrite,
        "entscheidsuche catch-up: to read"
    );
    let (ids, mode) = if rewrite {
        (
            listed.iter().map(|l| l.id.clone()).collect::<Vec<_>>(),
            IngestMode::All,
        )
    } else {
        (w.ids, IngestMode::MissingHash)
    };
    loader.deadline = (!full).then(|| started + CATCH_UP_BUDGET);
    let loader_ref = &mut *loader;
    let counts = run_stream(conn, write_conn, mode, |tx| async move {
        for chunk in ids.chunks(PAGE) {
            if limit.is_some_and(|l| loader_ref.read >= l)
                || (!full && started.elapsed() >= CATCH_UP_BUDGET)
            {
                tracing::warn!(
                    read = loader_ref.read,
                    "entscheidsuche catch-up: stopped before the end, the next run resumes"
                );
                break;
            }
            let chunk: Vec<&str> = chunk.iter().map(String::as_str).collect();
            let hits = loader_ref.client.by_ids(&chunk).await?;
            if !loader_ref.load(&hits, &tx).await? {
                break;
            }
        }
        Ok(IngestCounts::default())
    })
    .await?;
    tracing::warn!(
        read = loader.read,
        refused = loader.refusals,
        originals = loader.originals,
        originals_missing = loader.originals_missing,
        scans = loader.scans,
        scans_waiting = loader.scans_waiting,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "entscheidsuche catch-up done"
    );
    Ok(())
}

fn file_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, scrapedate: &str, cut: bool) -> Listed {
        Listed {
            id: id.to_string(),
            scrapedate: Some(scrapedate.to_string()),
            cut,
        }
    }

    /// A decision of the court's own feed takes a report's dockets when the report names one of
    /// its dockets, however punctuated, on its day, and not another day's decision of that docket.
    #[test]
    fn a_decision_takes_the_dockets_of_the_report_naming_it_on_its_day() {
        let map = Publications {
            scraped: Some("2026-10-01".into()),
            reports: BTreeMap::from([(
                "CH_BGE_004_BGE-128-II-103_2002".to_string(),
                Published {
                    docket: "2A.90/2002".into(),
                    day: "2002-04-10".into(),
                    dockets: vec!["ATF 128 II 103".into(), "128 II 103".into()],
                },
            )]),
        };
        let decision = |day: &str| {
            lj_core::decision::Decision {
            numero_dossiers: Some(vec!["2A-90/2002".into()]),
            date_lecture: Some(day.into()),
            ..lj_parse::parse_entscheidsuche(
                &serde_json::json!({"id": "CH_BGer_002_2A-90-2002_2002-04-10", "date": day,
                    "hierarchy": ["CH", "CH_BGer", "CH_BGer_002"], "reference": ["2A.90/2002"],
                    "attachment": {"content": "Das Bundesgericht hat in Erwägung gezogen, dass die Beschwerde gegen den Entscheid der Vorinstanz nicht begründet ist und dass die Kosten der Beschwerdeführerin auferlegt werden, die mit ihren Anträgen vollständig unterliegt; demnach wird die Beschwerde abgewiesen.", "content_type": "text/html"}})
                .to_string(),
                None,
                None,
            )
            .unwrap()
            .decision
        }
        };
        assert_eq!(
            published_dockets(&decision("2002-04-10"), &map.by_docket()),
            ["ATF 128 II 103", "128 II 103"]
        );
        assert!(published_dockets(&decision("2002-05-10"), &map.by_docket()).is_empty());
    }

    #[test]
    fn the_catch_up_reads_what_the_base_does_not_hold_as_the_index_serves_it() {
        let listing = [
            listed("GE_CJ_001_A", "2026-11-01", false),
            listed("GE_CJ_001_B", "2026-11-01", false),
            listed("GE_CJ_001_C", "2026-11-01", false),
            listed("GE_CJ_001_D", "2026-11-16", false),
            listed("GE_CJ_001_E", "2026-11-01", false),
            listed("GE_CJ_001_I", "2026-11-01", false),
            listed("CH_BVGE_001_F", "2026-10-01", true),
            listed("CH_BVGE_001_G", "2026-10-01", true),
            listed("CH_BVGE_001_H", "2026-10-01", true),
        ];
        let held = HashMap::from([
            (
                "GE_CJ_001_A".to_string(),
                (Some("2026-11-01".to_string()), false),
            ),
            (
                "GE_CJ_001_D".to_string(),
                (Some("2026-07-15".to_string()), false),
            ),
            (
                "CH_BVGE_001_F".to_string(),
                (Some("2026-10-01".to_string()), false),
            ),
            (
                "CH_BVGE_001_G".to_string(),
                (Some("2026-10-01".to_string()), true),
            ),
            (
                "CH_BVGE_001_H".to_string(),
                (Some("2026-10-01".to_string()), false),
            ),
        ]);
        let unread = HashMap::from([
            ("GE_CJ_001_C".to_string(), visit("2026-11-01")),
            ("GE_CJ_001_E".to_string(), visit("2026-09-01")),
            ("GE_CJ_001_I".to_string(), "2026-11-01".to_string()),
            ("CH_BVGE_001_H".to_string(), visit("2026-10-01")),
        ]);
        let w = wanted(&listing, &held, &unread);
        assert_eq!(
            w,
            Wanted {
                ids: [
                    "GE_CJ_001_B",
                    "GE_CJ_001_D",
                    "GE_CJ_001_E",
                    "GE_CJ_001_I",
                    "CH_BVGE_001_F",
                ]
                .map(String::from)
                .to_vec(),
                absent: 3,
                rescraped: 1,
                cut: 1,
            }
        );
    }
}
