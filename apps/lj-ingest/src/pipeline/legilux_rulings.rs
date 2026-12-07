//! Legilux: the rulings of Luxembourg's Cour constitutionnelle as the Mémorial publishes them, each
//! read from its Akoma Ntoso file, else cut from its issue's PDF, kept in the bucket.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};

use lj_bucket::Bucket;
use lj_core::chamber::Seat;
use lj_parse::{
    legilux_ruling_text, memorial_acts, memorial_ruling_heading, memorial_ruling_text,
    parse_legilux_ruling, reflow_page_text, LegiluxRuling, LegiluxRulingParsed, MemorialAct,
    LU_CONSTITUTIONAL_COURT, LU_PLACE,
};
use lj_sources::legilux::{issue_pdf_name, IssueAct, LegiluxClient, LuRuling};
use lj_store::repository::{DecisionRepository, ExtractedFields, JurisdictionRow};

use crate::config::Settings;

use super::batch::drain_batch;
use super::cnda::pdf_has_text_layer;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

fn visited_path(settings: &Settings) -> PathBuf {
    settings
        .state_dir
        .join("ingest/legilux-rulings/visited.json")
}

pub(super) fn read_visited(path: &Path) -> Result<BTreeMap<String, String>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn write_visited(path: &Path, visited: &BTreeMap<String, String>) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec_pretty(visited)?)?;
    std::fs::rename(&part, path)?;
    Ok(())
}

/// What a visit read: the ruling's file and the day Legilux last modified it, else its issue.
fn stamp(r: &LuRuling) -> String {
    format!(
        "{}|{}",
        r.xml_url.as_deref().unwrap_or(&r.issue),
        r.modified.map(|d| d.to_string()).unwrap_or_default()
    )
}

fn parse(r: &LuRuling, text: &str, from_issue: bool) -> Result<LegiluxRulingParsed> {
    let day = r.day.to_string();
    let ruling = LegiluxRuling {
        key: &r.key,
        day: &day,
        title: &r.title,
        issue: &r.issue,
    };
    Ok(parse_legilux_ruling(&ruling, text, from_issue)?)
}

fn candidate(parsed: LegiluxRulingParsed, raw: &[u8], format: &str) -> Candidate {
    let court = &LU_CONSTITUTIONAL_COURT;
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
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()),
        docket_numbers: parsed.decision.numero_dossiers.clone().unwrap_or_default(),
        seat_paths: seat.paths(),
        seat: Some(seat),
        jurisdiction: Some(JurisdictionRow {
            code: court.code.to_string(),
            source_code: court.code.to_string(),
            jurisdiction_type: court.jurisdiction_type.to_string(),
            city: None,
            label: court.label.to_string(),
            place: Some(LU_PLACE.to_string()),
        }),
        ..Default::default()
    };
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(raw),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: Some(extracted),
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: format.to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    }
}

#[derive(Default)]
struct Tally {
    read: usize,
    refused: usize,
    scans: usize,
    uncut: usize,
}

async fn issue_pdf(
    client: &LegiluxClient,
    bucket: &Bucket,
    issue: &str,
) -> Result<Option<Vec<u8>>> {
    let file = format!("legilux/{}", issue_pdf_name(issue)?);
    if let Some(pdf) = bucket.get(&file).await? {
        return Ok(Some(pdf.to_vec()));
    }
    let Some(pdf) = client
        .issue_pdf(issue)
        .await?
        .filter(|p| p.starts_with(b"%PDF"))
    else {
        return Ok(None);
    };
    bucket.put(&file, pdf.clone()).await?;
    Ok(Some(pdf))
}

/// Reads the rulings never visited and those whose file Legilux modified since, every one with
/// `full`, and loads them.
pub async fn sync_legilux_rulings(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = LegiluxClient::new(&settings.egress_proxy)?;
    let bucket = settings.archive()?;
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn)
        .court_site_lock("legilux")
        .await?
    {
        tracing::info!("legilux rulings: another run holds the lock");
        return Ok(());
    }
    let rulings = client.rulings().await?;
    let path = visited_path(&settings);
    let mut visited = read_visited(&path)?;
    let due: Vec<&LuRuling> = rulings
        .iter()
        .filter(|r| full || visited.get(&r.key) != Some(&stamp(r)))
        .collect();
    tracing::info!(
        listed = rulings.len(),
        due = due.len(),
        "legilux rulings listed"
    );
    let mut tally = Tally::default();
    let mut counts = IngestCounts::default();
    let mut batch: Vec<Candidate> = Vec::new();
    let mut done: Vec<(String, String)> = Vec::new();

    for r in due.iter().filter(|r| r.xml_url.is_some()) {
        let url = r.xml_url.as_deref().expect("filtered on its file");
        let xml = client.xml(url).await?;
        let parsed = legilux_ruling_text(&xml)
            .map_err(|e| anyhow!("{url}: {e}"))
            .and_then(|text| parse(r, &text, false));
        match parsed {
            Ok(parsed) => {
                tally.read += 1;
                batch.push(candidate(parsed, xml.as_bytes(), "xml"));
            }
            Err(e) => {
                tracing::warn!(key = r.key, error = %e, "legilux ruling refused");
                tally.refused += 1;
            }
        }
        done.push((r.key.clone(), stamp(r)));
        if batch.len() >= BATCH_SIZE {
            let full_batch = std::mem::take(&mut batch);
            drain_batch(&conn, full_batch, IngestMode::MissingHash, &mut counts).await?;
        }
    }

    let in_issues: HashMap<&str, &LuRuling> = due
        .iter()
        .filter(|r| r.xml_url.is_none())
        .map(|r| (r.key.as_str(), *r))
        .collect();
    if !in_issues.is_empty() {
        let keys: Vec<String> = in_issues.keys().map(|k| k.to_string()).collect();
        let acts = client.issue_acts(&keys).await?;
        let mut issues: BTreeMap<&str, Vec<&IssueAct>> = BTreeMap::new();
        for act in &acts {
            issues.entry(act.issue.as_str()).or_default().push(act);
        }
        for (issue, mut acts) in issues {
            let Some(pdf) = issue_pdf(&client, &bucket, issue).await? else {
                tracing::warn!(issue, "the portal serves no PDF for a Mémorial issue");
                continue;
            };
            let text = lj_sources::pdf::pdftotext_extract(&pdf)?;
            if !pdf_has_text_layer(&text) {
                for r in acts.iter().filter_map(|a| in_issues.get(a.key.as_str())) {
                    tally.scans += 1;
                    done.push((r.key.clone(), stamp(r)));
                }
                continue;
            }
            let pages: Vec<String> = text.split('\x0c').map(str::to_string).collect();
            acts.sort_by_key(|a| a.page());
            let titles: Vec<&str> = acts
                .iter()
                .map(|a| {
                    a.key
                        .strip_prefix("acc/")
                        .and_then(|rest| rest.get(..10))
                        .and_then(|day| {
                            memorial_ruling_heading(&text, &a.title, &day.replace('/', "-"))
                        })
                        .unwrap_or(&a.title)
                })
                .collect();
            let heads: Vec<MemorialAct> = acts
                .iter()
                .zip(&titles)
                .map(|(a, title)| MemorialAct {
                    page: a.page().map_or(0, |(page, _)| page),
                    title,
                })
                .collect();
            for (act, cut) in acts.iter().zip(memorial_acts(&pages, &heads)) {
                let Some(r) = in_issues.get(act.key.as_str()) else {
                    continue;
                };
                done.push((r.key.clone(), stamp(r)));
                let Some(cut) = cut else {
                    tracing::warn!(
                        key = r.key,
                        issue,
                        hid = act.hid,
                        "no heading of a ruling found in its issue"
                    );
                    tally.uncut += 1;
                    continue;
                };
                let text = reflow_page_text(&memorial_ruling_text(&cut));
                match parse(r, &text, true) {
                    Ok(parsed) => {
                        tally.read += 1;
                        batch.push(candidate(parsed, text.as_bytes(), "pdf"));
                    }
                    Err(e) => {
                        tracing::warn!(key = r.key, error = %e, "legilux ruling refused");
                        tally.refused += 1;
                    }
                }
            }
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
    }
    visited.extend(done);
    write_visited(&path, &visited)?;
    tracing::warn!(
        listed = rulings.len(),
        read = tally.read,
        refused = tally.refused,
        scans = tally.scans,
        uncut = tally.uncut,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        "legilux rulings sync done"
    );
    Ok(())
}
