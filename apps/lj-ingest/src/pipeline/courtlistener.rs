//! CourtListener's case law staged in the bucket as cases, each with its opinions, before any load.

use std::collections::{BTreeMap, HashMap};

use anyhow::{anyhow, bail, Context, Result};
use clap::ValueEnum;
use csv::StringRecord;
use serde_json::{json, Map, Value};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use lj_bucket::Bucket;
use lj_sources::courtlistener::Table;

use crate::config::Settings;

/// Cluster ids per range: about 16,000 cases, 250 MB of opinions at most.
const RANGE_BITS: u32 = 14;
const RUN_BYTES: usize = 32 << 20;
const HELD_BYTES: usize = 1 << 30;
const PUTS: usize = 4;

const CLUSTER_COLUMNS: &[&str] = &[
    "id",
    "docket_id",
    "date_filed",
    "date_filed_is_approximate",
    "judges",
    "case_name_short",
    "case_name",
    "case_name_full",
    "source",
    "procedural_history",
    "attorneys",
    "nature_of_suit",
    "posture",
    "syllabus",
    "headnotes",
    "summary",
    "disposition",
    "history",
    "other_dates",
    "cross_reference",
    "correction",
    "citation_count",
    "precedential_status",
    "blocked",
    "date_blocked",
    "arguments",
    "headmatter",
    "scdb_id",
];
const DOCKET_COLUMNS: &[&str] = &[
    "id",
    "court_id",
    "docket_number",
    "docket_number_core",
    "case_name_short",
    "case_name",
    "case_name_full",
    "appeal_from_id",
    "appeal_from_str",
    "date_argued",
    "date_reargued",
    "date_filed",
    "date_terminated",
    "date_cert_granted",
    "date_cert_denied",
    "panel_str",
    "assigned_to_str",
    "nature_of_suit",
    "cause",
    "jurisdiction_type",
    "blocked",
    "date_blocked",
    "source",
];
const CITATION_COLUMNS: &[&str] = &["cluster_id", "volume", "reporter", "page", "type"];
const OPINION_COLUMNS: &[&str] = &[
    "id",
    "cluster_id",
    "type",
    "author_str",
    "per_curiam",
    "joined_by_str",
    "page_count",
    "download_url",
    "extracted_by_ocr",
    "sha1",
];
/// An opinion keeps one text, the first of these it holds.
const TEXT_COLUMNS: &[&str] = &[
    "html_with_citations",
    "xml_harvard",
    "html_columbia",
    "html_lawbox",
    "html",
    "plain_text",
];

#[derive(Copy, Clone, Debug, Default, ValueEnum)]
pub enum Phase {
    #[default]
    All,
    Runs,
    Cases,
}

/// How a table's row finds its range.
#[derive(Copy, Clone)]
enum Key {
    Id,
    Cluster,
    Docket,
}

/// In the order each needs the one before: the clusters name the dockets kept.
const TABLES: [(&str, &[&str], Key); 4] = [
    ("opinion-clusters", CLUSTER_COLUMNS, Key::Id),
    ("dockets", DOCKET_COLUMNS, Key::Docket),
    ("citations", CITATION_COLUMNS, Key::Cluster),
    ("opinions", OPINION_COLUMNS, Key::Cluster),
];

enum Put {
    Object(String, Vec<u8>),
    Barrier(oneshot::Sender<Result<()>>),
}

fn range(cluster: u64) -> u32 {
    (cluster >> RANGE_BITS) as u32
}

/// Stages `snapshot` under `courtlistener/<snapshot>/`, a `limit` trial under `<snapshot>-limit<n>/`.
pub async fn stage_courtlistener(snapshot: String, phase: Phase, limit: Option<u64>) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.bucket()?;
    let base = match limit {
        Some(n) => format!("courtlistener/{snapshot}-limit{n}"),
        None => format!("courtlistener/{snapshot}"),
    };
    if matches!(phase, Phase::All | Phase::Runs) {
        let (tx, rx) = mpsc::channel(16);
        let writer = tokio::spawn(put_all(bucket.clone(), rx));
        let proxy = settings.egress_proxy.clone();
        let (run_base, run_bucket, handle) = (base.clone(), bucket.clone(), Handle::current());
        let staged = tokio::task::spawn_blocking(move || {
            let staged = stage_runs(
                &proxy,
                &snapshot,
                &run_base,
                limit,
                &run_bucket,
                &tx,
                &handle,
            );
            drop(tx);
            staged
        })
        .await?;
        writer.await??;
        staged?;
    }
    if matches!(phase, Phase::All | Phase::Cases) {
        stage_cases(&bucket, &base).await?;
    }
    Ok(())
}

async fn put_all(bucket: Bucket, mut rx: mpsc::Receiver<Put>) -> Result<()> {
    let mut puts: JoinSet<Result<()>> = JoinSet::new();
    while let Some(put) = rx.recv().await {
        match put {
            Put::Object(key, bytes) => {
                while puts.len() >= PUTS {
                    puts.join_next().await.expect("a put is running")??;
                }
                let bucket = bucket.clone();
                puts.spawn(async move { bucket.put(&key, bytes).await.with_context(|| key) });
            }
            Put::Barrier(settled) => {
                let mut outcome = Ok(());
                while let Some(put) = puts.join_next().await {
                    if let Err(e) = put.map_err(anyhow::Error::from).and_then(|r| r) {
                        outcome = Err(e);
                    }
                }
                let failed = outcome.is_err();
                let _ = settled.send(outcome);
                if failed {
                    bail!("courtlistener: a put failed");
                }
            }
        }
    }
    while let Some(put) = puts.join_next().await {
        put??;
    }
    Ok(())
}

fn stage_runs(
    proxy: &str,
    snapshot: &str,
    base: &str,
    limit: Option<u64>,
    bucket: &Bucket,
    tx: &mpsc::Sender<Put>,
    handle: &Handle,
) -> Result<()> {
    let done = |table: &str| format!("{base}/runs/{table}.done.json.zst");
    let courts_key = format!("{base}/courts.jsonl.zst");
    if !handle.block_on(bucket.contains(&courts_key))? {
        let mut table = Table::open(proxy, "courts", snapshot)?;
        let every: Vec<usize> = (0..table.width()).collect();
        let mut lines = Vec::new();
        let mut record = StringRecord::new();
        while table.next(&mut record)? {
            serde_json::to_writer(&mut lines, &table.pick(&record, &every))?;
            lines.push(b'\n');
        }
        handle.block_on(bucket.put_zstd(&courts_key, &lines))?;
    }
    let ranges_key = format!("{base}/runs/docket-ranges.bin.zst");
    let mut docket_ranges: Vec<(u64, u32)> = Vec::new();
    for (name, columns, key) in TABLES {
        if handle.block_on(bucket.contains(&done(name)))? {
            tracing::info!(table = name, "courtlistener: runs staged already");
            continue;
        }
        if matches!(key, Key::Docket) && docket_ranges.is_empty() {
            let packed = handle
                .block_on(bucket.get_zstd(&ranges_key))?
                .ok_or_else(|| anyhow!("{ranges_key} is missing: stage the clusters first"))?;
            docket_ranges = packed
                .as_chunks::<12>()
                .0
                .iter()
                .map(|c| {
                    let (docket, r) = c.split_at(8);
                    (
                        u64::from_le_bytes(docket.try_into().expect("8 bytes")),
                        u32::from_le_bytes(r.try_into().expect("4 bytes")),
                    )
                })
                .collect();
        }
        for stale in handle.block_on(bucket.keys(&format!("{base}/runs/{name}/")))? {
            handle.block_on(bucket.delete(&stale))?;
        }
        let mut table = Table::open(proxy, name, snapshot)?;
        let wanted: Vec<usize> = columns
            .iter()
            .map(|c| table.column(c))
            .collect::<Result<_, _>>()?;
        let texts: Vec<(usize, &str)> = match key {
            Key::Cluster if name == "opinions" => TEXT_COLUMNS
                .iter()
                .map(|c| table.column(c).map(|i| (i, *c)))
                .collect::<Result<_, _>>()?,
            _ => Vec::new(),
        };
        let id = table.column(match key {
            Key::Cluster => "cluster_id",
            Key::Id | Key::Docket => "id",
        })?;
        let docket_of = match key {
            Key::Id => Some(table.column("docket_id")?),
            _ => None,
        };
        let mut runs = Runs::new(format!("{base}/runs/{name}"), tx);
        let mut record = StringRecord::new();
        let (mut rows, mut kept) = (0u64, 0u64);
        while limit.is_none_or(|n| rows < n) && table.next(&mut record)? {
            rows += 1;
            if rows % 1_000_000 == 0 {
                tracing::info!(table = name, rows, kept, "courtlistener: rows read");
            }
            let Some(value) = record.get(id).and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            let ranges: Vec<u32> = match key {
                Key::Id | Key::Cluster => vec![range(value)],
                Key::Docket => {
                    let from = docket_ranges.partition_point(|(d, _)| *d < value);
                    docket_ranges[from..]
                        .iter()
                        .take_while(|(d, _)| *d == value)
                        .map(|(_, r)| *r)
                        .collect()
                }
            };
            if ranges.is_empty() {
                continue;
            }
            if let Some(docket) = docket_of
                .and_then(|i| record.get(i))
                .and_then(|v| v.parse::<u64>().ok())
            {
                docket_ranges.push((docket, range(value)));
            }
            let mut row = table.pick(&record, &wanted);
            if let Some((column, text)) = texts
                .iter()
                .find_map(|&(i, c)| record.get(i).filter(|t| !t.is_empty()).map(|t| (c, t)))
            {
                row.insert("text_column".into(), Value::from(column));
                row.insert("text".into(), Value::from(text));
            }
            for r in ranges {
                runs.push(r, &row)?;
            }
            kept += 1;
        }
        let objects = runs.finish()?;
        if matches!(key, Key::Id) {
            docket_ranges.sort_unstable();
            docket_ranges.dedup();
            let mut packed = Vec::with_capacity(docket_ranges.len() * 12);
            for (docket, r) in &docket_ranges {
                packed.extend_from_slice(&docket.to_le_bytes());
                packed.extend_from_slice(&r.to_le_bytes());
            }
            handle.block_on(bucket.put_zstd(&ranges_key, &packed))?;
        }
        let (barrier, settled) = oneshot::channel();
        tx.blocking_send(Put::Barrier(barrier))
            .map_err(|_| anyhow!("courtlistener: the writer stopped"))?;
        settled.blocking_recv()??;
        let tally = json!({"rows": rows, "kept": kept, "objects": objects});
        handle.block_on(bucket.put_zstd(&done(name), tally.to_string().as_bytes()))?;
        tracing::warn!(
            table = name,
            rows,
            kept,
            objects,
            "courtlistener: runs staged"
        );
    }
    Ok(())
}

/// A table's rows buffered by range, each buffer put as one run when it fills.
struct Runs<'a> {
    base: String,
    buffers: HashMap<u32, Vec<u8>>,
    seq: HashMap<u32, u32>,
    held: usize,
    objects: u64,
    tx: &'a mpsc::Sender<Put>,
}

impl<'a> Runs<'a> {
    fn new(base: String, tx: &'a mpsc::Sender<Put>) -> Self {
        Self {
            base,
            buffers: HashMap::new(),
            seq: HashMap::new(),
            held: 0,
            objects: 0,
            tx,
        }
    }

    fn push(&mut self, range: u32, row: &Map<String, Value>) -> Result<()> {
        let buffer = self.buffers.entry(range).or_default();
        let before = buffer.len();
        serde_json::to_writer(&mut *buffer, row)?;
        buffer.push(b'\n');
        let full = buffer.len() >= RUN_BYTES;
        self.held += buffer.len() - before;
        if full {
            self.flush(range)?;
        }
        if self.held >= HELD_BYTES {
            let mut largest: Vec<(usize, u32)> =
                self.buffers.iter().map(|(r, b)| (b.len(), *r)).collect();
            largest.sort_unstable_by(|a, b| b.cmp(a));
            for (_, r) in largest {
                if self.held < HELD_BYTES / 2 {
                    break;
                }
                self.flush(r)?;
            }
        }
        Ok(())
    }

    fn flush(&mut self, range: u32) -> Result<()> {
        let Some(buffer) = self.buffers.remove(&range) else {
            return Ok(());
        };
        self.held -= buffer.len();
        let seq = self.seq.entry(range).or_default();
        *seq += 1;
        let key = format!("{}/{range:05}/{seq:06}.jsonl.zst", self.base);
        let packed = zstd::encode_all(buffer.as_slice(), zstd::DEFAULT_COMPRESSION_LEVEL)?;
        self.tx
            .blocking_send(Put::Object(key, packed))
            .map_err(|_| anyhow!("courtlistener: the writer stopped"))?;
        self.objects += 1;
        Ok(())
    }

    fn finish(mut self) -> Result<u64> {
        let ranges: Vec<u32> = self.buffers.keys().copied().collect();
        for r in ranges {
            self.flush(r)?;
        }
        Ok(self.objects)
    }
}

/// Each range's runs joined into its cases, then deleted; a range whose cases are put is skipped.
async fn stage_cases(bucket: &Bucket, base: &str) -> Result<()> {
    for (name, _, _) in TABLES {
        if !bucket
            .contains(&format!("{base}/runs/{name}.done.json.zst"))
            .await?
        {
            bail!("courtlistener: the runs of {name} are not all staged");
        }
    }
    let mut runs: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (name, _, _) in TABLES {
        for key in bucket.keys(&format!("{base}/runs/{name}/")).await? {
            let r = key
                .rsplit('/')
                .nth(1)
                .and_then(|r| r.parse::<u32>().ok())
                .ok_or_else(|| anyhow!("{key}: no range in the key"))?;
            runs.entry(r).or_default().push(key);
        }
    }
    let (mut cases, mut ranges) = (0u64, 0u64);
    for (r, keys) in runs {
        let target = format!("{base}/cases/{r:05}.jsonl.zst");
        if !bucket.contains(&target).await? {
            let mut parts: Vec<(String, Vec<u8>)> = Vec::with_capacity(keys.len());
            for key in &keys {
                let bytes = bucket
                    .get_zstd(key)
                    .await?
                    .ok_or_else(|| anyhow!("{key} vanished"))?;
                parts.push((key.clone(), bytes));
            }
            let prefix = format!("{base}/runs/");
            let (lines, courts) =
                tokio::task::spawn_blocking(move || join_range(&prefix, &parts)).await??;
            cases += courts.values().sum::<u64>();
            bucket.put_zstd(&target, &lines).await?;
            bucket
                .put_zstd(
                    &format!("{base}/cases/{r:05}.courts.json.zst"),
                    &serde_json::to_vec(&courts)?,
                )
                .await?;
        }
        for key in &keys {
            bucket.delete(key).await?;
        }
        ranges += 1;
        if ranges % 50 == 0 {
            tracing::info!(ranges, cases, "courtlistener: ranges joined");
        }
    }
    let mut manifest: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for key in bucket.keys(&format!("{base}/cases/")).await? {
        let Some(r) = key
            .rsplit('/')
            .next()
            .and_then(|f| f.strip_suffix(".courts.json.zst"))
        else {
            continue;
        };
        let bytes = bucket
            .get_zstd(&key)
            .await?
            .ok_or_else(|| anyhow!("{key} vanished"))?;
        let courts: BTreeMap<String, u64> = serde_json::from_slice(&bytes)?;
        for (court, n) in courts {
            manifest.entry(court).or_default().insert(r.to_string(), n);
        }
    }
    bucket
        .put_zstd(
            &format!("{base}/manifest.json.zst"),
            &serde_json::to_vec(&manifest)?,
        )
        .await?;
    tracing::warn!(
        ranges,
        cases,
        courts = manifest.len(),
        "courtlistener: cases staged"
    );
    Ok(())
}

/// One line a case: its cluster, its docket, its citations, its opinions lead first.
fn join_range(
    prefix: &str,
    parts: &[(String, Vec<u8>)],
) -> Result<(Vec<u8>, BTreeMap<String, u64>)> {
    let rows = |table: &str| {
        let under = format!("{prefix}{table}/");
        parts
            .iter()
            .filter(move |(key, _)| key.starts_with(&under))
            .flat_map(|(_, bytes)| bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()))
            .map(|line| {
                serde_json::from_slice::<Map<String, Value>>(line).map_err(anyhow::Error::from)
            })
    };
    let id = |row: &Map<String, Value>, column: &str| {
        row.get(column)
            .and_then(Value::as_str)
            .and_then(|v| v.parse::<u64>().ok())
    };
    let mut clusters: BTreeMap<u64, Map<String, Value>> = BTreeMap::new();
    for row in rows("opinion-clusters") {
        let row = row?;
        if let Some(cluster) = id(&row, "id") {
            clusters.insert(cluster, row);
        }
    }
    let mut dockets: HashMap<u64, Map<String, Value>> = HashMap::new();
    for row in rows("dockets") {
        let row = row?;
        if let Some(docket) = id(&row, "id") {
            dockets.insert(docket, row);
        }
    }
    let mut citations: HashMap<u64, Vec<Value>> = HashMap::new();
    for row in rows("citations") {
        let row = row?;
        if let Some(cluster) = id(&row, "cluster_id") {
            let part = |c: &str| row.get(c).and_then(Value::as_str).unwrap_or_default();
            citations
                .entry(cluster)
                .or_default()
                .push(Value::from(format!(
                    "{} {} {}",
                    part("volume"),
                    part("reporter"),
                    part("page")
                )));
        }
    }
    let mut opinions: HashMap<u64, Vec<Map<String, Value>>> = HashMap::new();
    for row in rows("opinions") {
        let row = row?;
        if let Some(cluster) = id(&row, "cluster_id") {
            opinions.entry(cluster).or_default().push(row);
        }
    }
    let rank = |row: &Map<String, Value>| {
        let kind = row.get("type").and_then(Value::as_str).unwrap_or_default();
        let digits: String = kind.chars().take_while(char::is_ascii_digit).collect();
        (digits.parse::<u32>().unwrap_or(u32::MAX), id(row, "id"))
    };
    let mut lines = Vec::new();
    let mut courts: BTreeMap<String, u64> = BTreeMap::new();
    for (cluster_id, cluster) in clusters {
        let Some(mut held) = opinions.remove(&cluster_id) else {
            continue;
        };
        held.sort_by_key(|o| rank(o));
        let docket = id(&cluster, "docket_id")
            .and_then(|d| dockets.get(&d))
            .cloned()
            .unwrap_or_default();
        let court = docket
            .get("court_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let case = json!({
            "cluster": cluster,
            "docket": docket,
            "citations": citations.remove(&cluster_id).unwrap_or_default(),
            "opinions": held,
        });
        serde_json::to_writer(&mut lines, &case)?;
        lines.push(b'\n');
        *courts.entry(court).or_default() += 1;
    }
    Ok((lines, courts))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(table: &str, rows: &[Value]) -> (String, Vec<u8>) {
        let mut bytes = Vec::new();
        for row in rows {
            serde_json::to_writer(&mut bytes, row).unwrap();
            bytes.push(b'\n');
        }
        (format!("b/runs/{table}/00001/000001.jsonl.zst"), bytes)
    }

    #[test]
    fn a_case_holds_its_docket_citations_and_opinions_lead_first() {
        let parts = vec![
            part(
                "opinion-clusters",
                &[
                    json!({"id": "20", "docket_id": "7"}),
                    json!({"id": "10", "docket_id": "7"}),
                    json!({"id": "30", "docket_id": "8"}),
                ],
            ),
            part("dockets", &[json!({"id": "7", "court_id": "ca9"})]),
            part(
                "citations",
                &[json!({"cluster_id": "10", "volume": "5", "reporter": "F.4th", "page": "12"})],
            ),
            part(
                "opinions",
                &[
                    json!({"id": "3", "cluster_id": "10", "type": "040dissent"}),
                    json!({"id": "4", "cluster_id": "10", "type": "020lead"}),
                    json!({"id": "5", "cluster_id": "20", "type": "010combined"}),
                    json!({"id": "6", "cluster_id": "99", "type": "020lead"}),
                ],
            ),
        ];
        let (lines, courts) = join_range("b/runs/", &parts).unwrap();
        let cases: Vec<Value> = lines
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_slice(l).unwrap())
            .collect();
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0]["cluster"]["id"], "10");
        assert_eq!(cases[0]["docket"]["court_id"], "ca9");
        assert_eq!(cases[0]["citations"], json!(["5 F.4th 12"]));
        let kinds: Vec<&str> = cases[0]["opinions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["020lead", "040dissent"]);
        assert_eq!(cases[1]["cluster"]["id"], "20");
        assert_eq!(courts, BTreeMap::from([("ca9".to_string(), 2)]));
    }
}
