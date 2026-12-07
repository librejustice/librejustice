//! The Belgian Conseil d'État's arrêts from raadvst-consetat.be: the fetch keeps the search's years
//! and each document's PDF in the bucket, the load writes what the bucket holds without a request.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, bail, Result};
use chrono::NaiveDate;

use lj_bucket::key;
use lj_core::chamber::Seat;
use lj_parse::{
    parse_raadvst, raadvst_court, raadvst_source_uid, RaadvstArret, RaadvstLanguage, RaadvstParsed,
    RaadvstRefused, RaadvstRow, BELGIAN_PLACE, RAADVST_LANGUAGES,
};
use lj_pg::db::Connection;
use lj_sources::raadvst::{RaadvstClient, PER_PAGE};
use lj_store::repository::{DecisionRepository, ExtractedFields, Identity, JurisdictionRow};

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode};

const BATCH: usize = 50;
const BUCKET_PREFIX: &str = "raadvst-consetat/";

/// The documents of the arrêts given in a language in a year, and the count the search stated.
struct Year {
    count: usize,
    rows: Vec<RaadvstRow>,
}

fn years_dir(dir: &Path, language: RaadvstLanguage) -> PathBuf {
    dir.join("years").join(language.short())
}

fn year_path(dir: &Path, language: RaadvstLanguage, year: u16) -> PathBuf {
    years_dir(dir, language).join(format!("{year}.tsv"))
}

/// Between the case numbers of a joined arrêt in a kept row.
const DOCKETS: &str = "; ";

fn field(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn write_year(dir: &Path, language: RaadvstLanguage, year: u16, kept: &Year) -> Result<()> {
    std::fs::create_dir_all(years_dir(dir, language))?;
    let path = year_path(dir, language, year);
    let mut lines = format!("count\t{}\n", kept.count);
    for r in &kept.rows {
        lines.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            r.number,
            r.path,
            r.date,
            field(&r.chamber),
            r.dockets.join(DOCKETS),
            field(&r.subject)
        ));
    }
    let part = path.with_extension("part");
    std::fs::write(&part, lines)?;
    std::fs::rename(&part, &path)?;
    Ok(())
}

fn read_year(path: &Path) -> Result<Year> {
    let text = std::fs::read_to_string(path)?;
    let mut lines = text.lines();
    let count = lines
        .next()
        .and_then(|l| l.strip_prefix("count\t"))
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| anyhow!("{}: no count line", path.display()))?;
    let some = |v: &str| (!v.is_empty()).then(|| v.to_string());
    let rows = lines
        .map(|line| {
            let c: Vec<&str> = line.split('\t').collect();
            let [_, doc, date, chamber, docket, subject] = c[..] else {
                bail!("{}: a row of {} cells: {line}", path.display(), c.len());
            };
            let (number, language) = RaadvstLanguage::of_path(doc)
                .ok_or_else(|| anyhow!("{}: a row's path {doc} unread", path.display()))?;
            Ok(RaadvstRow {
                number,
                language,
                path: doc.to_string(),
                date: date.to_string(),
                chamber: some(chamber),
                dockets: docket
                    .split(DOCKETS)
                    .filter(|d| !d.is_empty())
                    .map(str::to_string)
                    .collect(),
                subject: some(subject),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Year { count, rows })
}

/// Every year kept for the arrêts given in `language`, newest first.
fn kept_years(dir: &Path, language: RaadvstLanguage) -> Result<Vec<(u16, Year)>> {
    let entries = match std::fs::read_dir(years_dir(dir, language)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut years = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|x| x == "tsv") {
            let year: u16 = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| anyhow!("{}: a year file named by its year", path.display()))?;
            years.push((year, read_year(&path)?));
        }
    }
    years.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    Ok(years)
}

/// The documents left out for good, `number\tlanguage\treason`: a PDF the site no longer has, a scan.
fn refused_path(dir: &Path) -> PathBuf {
    dir.join("refused.tsv")
}

fn read_refused(dir: &Path) -> Result<HashSet<(u32, String)>> {
    match std::fs::read_to_string(refused_path(dir)) {
        Ok(lines) => Ok(lines
            .lines()
            .filter_map(|l| {
                let mut c = l.split('\t');
                Some((c.next()?.parse().ok()?, c.next()?.to_string()))
            })
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashSet::new()),
        Err(e) => Err(e.into()),
    }
}

fn is_refused(refused: &HashSet<(u32, String)>, row: &RaadvstRow) -> bool {
    refused.contains(&(row.number, row.language.short().to_string()))
}

fn refuse(dir: &Path, row: &RaadvstRow, reason: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(refused_path(dir))?;
    writeln!(file, "{}\t{}\t{reason}", row.number, row.language.short())?;
    Ok(())
}

fn pdf_key(row: &RaadvstRow) -> String {
    key::raadvst(row.number, row.language.short())
}

async fn pdf_text(pdf: Vec<u8>) -> Result<String> {
    Ok(tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&pdf)).await??)
}

fn extracted(parsed: &RaadvstParsed) -> ExtractedFields {
    let court = raadvst_court();
    let seat = Seat {
        jurisdiction_type: court.jurisdiction_type.to_string(),
        jurisdiction_code: Some(court.code.to_string()),
        ..Default::default()
    };
    ExtractedFields {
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
            place: Some(BELGIAN_PLACE.to_string()),
        }),
        ..Default::default()
    }
}

fn candidate(parsed: RaadvstParsed, pdf: &[u8]) -> Candidate {
    let extracted = extracted(&parsed);
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(pdf),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: Some(extracted),
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: "pdf".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    }
}

/// Lists again each year whose count moved, each language's newest first, and fetches into the
/// bucket every document it lacks, `limit` PDFs at most.
async fn fetch(settings: &Settings, dir: &Path, limit: Option<usize>) -> Result<()> {
    let client = RaadvstClient::new(&settings.egress_proxy)?;
    let bucket = settings.archive()?;
    let mut held: HashSet<String> = bucket.keys(BUCKET_PREFIX).await?.into_iter().collect();
    let refused = read_refused(dir)?;
    let started = Instant::now();
    let (mut listed, mut fetched, mut gone) = (0usize, 0usize, 0usize);
    let walked: Result<()> = async {
        for language in RAADVST_LANGUAGES {
            let mut years = client.years(language).await?;
            years.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
            for (year, count) in years {
                let path = year_path(dir, language, year);
                let kept = match path.exists().then(|| read_year(&path)).transpose()? {
                    Some(kept) if kept.count == count => kept,
                    _ => {
                        let mut at: HashMap<(u32, RaadvstLanguage), usize> = HashMap::new();
                        let mut rows: Vec<RaadvstRow> = Vec::new();
                        let (mut listed_rows, mut unlinked) = (0, 0);
                        for page in 1..=count.div_ceil(PER_PAGE) {
                            let listing = client.listing(language, year, page).await?;
                            unlinked += listing.unlinked;
                            listed_rows += listing.rows.len();
                            for row in listing.rows {
                                match at.get(&(row.number, row.language)) {
                                    Some(&i) => {
                                        for docket in row.dockets {
                                            if !rows[i].dockets.contains(&docket) {
                                                rows[i].dockets.push(docket);
                                            }
                                        }
                                    }
                                    None => {
                                        at.insert((row.number, row.language), rows.len());
                                        rows.push(row);
                                    }
                                }
                            }
                        }
                        if listed_rows + unlinked != count {
                            tracing::warn!(
                                lang = language.short(),
                                year,
                                count,
                                listed = listed_rows + unlinked,
                                "raadvst-consetat: a year lists another number of rows than it counts"
                            );
                        }
                        let kept = Year { count, rows };
                        write_year(dir, language, year, &kept)?;
                        listed += 1;
                        tracing::info!(
                            lang = language.short(),
                            year,
                            count,
                            documents = kept.rows.len(),
                            unlinked,
                            "raadvst-consetat: year listed"
                        );
                        kept
                    }
                };
                for row in &kept.rows {
                    let key = pdf_key(row);
                    if held.contains(&key) || is_refused(&refused, row) {
                        continue;
                    }
                    if limit.is_some_and(|l| fetched >= l) {
                        return Ok(());
                    }
                    match client.pdf(&row.path).await? {
                        Some(pdf) => {
                            bucket.put(&key, pdf).await?;
                            held.insert(key);
                            fetched += 1;
                            if fetched % 500 == 0 {
                                tracing::info!(
                                    fetched,
                                    requests = client.sent(),
                                    elapsed_s = started.elapsed().as_secs(),
                                    "raadvst-consetat fetch"
                                );
                            }
                        }
                        None => {
                            tracing::warn!(number = row.number, path = %row.path, "raadvst-consetat: a listed PDF answers 404");
                            gone += 1;
                            refuse(dir, row, "gone")?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    .await;
    tracing::warn!(
        requests = client.sent(),
        years_listed = listed,
        fetched,
        gone,
        in_bucket = held.len(),
        elapsed_s = started.elapsed().as_secs(),
        "raadvst-consetat fetch done"
    );
    walked.map_err(|e| anyhow!("raadvst-consetat fetch stopped, the next run resumes: {e}"))
}

/// A document of the kept years, with the language the arrêt was given in.
struct Pending {
    row: RaadvstRow,
    original: RaadvstLanguage,
}

/// The documents the base lacks, each language's years newest first, the refused ones left out.
/// The kept documents the base lacks, or, `again`, those it already holds from this source, of
/// the arrêts `only` names when it names some.
async fn pending(
    conn: &Connection,
    dir: &Path,
    again: bool,
    only: &HashSet<u32>,
) -> Result<Vec<Pending>> {
    let refused = read_refused(dir)?;
    let mut out = Vec::new();
    for language in RAADVST_LANGUAGES {
        for (_, year) in kept_years(dir, language)? {
            let originals: HashSet<u32> = year
                .rows
                .iter()
                .filter(|r| r.language == language)
                .map(|r| r.number)
                .collect();
            let uids: Vec<[String; 2]> = year
                .rows
                .iter()
                .map(|r| {
                    [
                        raadvst_source_uid(r.number, r.language),
                        raadvst_source_uid(r.number, language),
                    ]
                })
                .collect();
            let known = DecisionRepository::new(conn)
                .known_source_uids(&uids.concat())
                .await?;
            out.extend(
                year.rows
                    .into_iter()
                    .zip(uids)
                    .filter(|(r, [path, original])| {
                        let written = known.contains(path)
                            || (!originals.contains(&r.number) && known.contains(original));
                        written == again
                            && !is_refused(&refused, r)
                            && (only.is_empty() || only.contains(&r.number))
                    })
                    .map(|(row, _)| Pending {
                        row,
                        original: language,
                    }),
            );
        }
    }
    Ok(out)
}

/// Writes from the bucket the documents the base lacks, or over those it holds when `again`,
/// `limit` at most; `dry_run` writes none and prints each one's parse and where it would go.
async fn load(
    settings: &Settings,
    dir: &Path,
    limit: Option<usize>,
    dry_run: bool,
    again: bool,
    only: &HashSet<u32>,
) -> Result<()> {
    let bucket = settings.archive()?;
    let held: HashSet<String> = bucket.keys(BUCKET_PREFIX).await?.into_iter().collect();
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let pending = pending(&conn, dir, again, only).await?;
    let mode = if again {
        IngestMode::All
    } else {
        IngestMode::MissingHash
    };
    let unfetched = pending
        .iter()
        .filter(|p| !held.contains(&pdf_key(&p.row)))
        .count();
    tracing::info!(
        pending = pending.len(),
        unfetched,
        again,
        "raadvst-consetat load: documents to write"
    );
    let limit = limit.unwrap_or(if dry_run { 200 } else { usize::MAX });
    let started = Instant::now();
    let (mut read, mut scans) = (0usize, 0usize);
    let mut batch = Vec::new();
    let mut counts = IngestCounts::default();
    for p in pending.iter().filter(|p| held.contains(&pdf_key(&p.row))) {
        if read >= limit {
            break;
        }
        let key = pdf_key(&p.row);
        let pdf = bucket
            .get(&key)
            .await?
            .ok_or_else(|| anyhow!("{key}: listed in the bucket, absent"))?
            .to_vec();
        read += 1;
        let text = pdf_text(pdf.clone()).await?;
        let arret = RaadvstArret {
            row: &p.row,
            original: p.original,
        };
        let parsed = match parse_raadvst(&arret, &text) {
            Ok(parsed) => parsed,
            Err(RaadvstRefused::NoText) => {
                scans += 1;
                if !dry_run {
                    refuse(dir, &p.row, "scan")?;
                }
                continue;
            }
        };
        if dry_run {
            let identity = DecisionRepository::new(&conn)
                .identity_of(
                    &parsed.decision,
                    Some(&extracted(&parsed)),
                    &parsed.source_fields,
                )
                .await?;
            let target = match identity {
                Identity::Attach(id) => format!("attach {id}"),
                Identity::Create => "create".to_string(),
                other => format!("{other:?}"),
            };
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{} chars\t{target}",
                p.row.number,
                p.row.language.short(),
                p.original.short(),
                p.row.date,
                parsed.decision.chamber.as_deref().unwrap_or_default(),
                parsed.decision.ecli.as_deref().unwrap_or_default(),
                parsed.decision.texte_integral_clean.chars().count(),
            );
            continue;
        }
        let path_uid = raadvst_source_uid(p.row.number, p.row.language);
        if parsed.decision.source_uid != path_uid {
            DecisionRepository::new(&conn)
                .relabel_provenance(
                    &path_uid,
                    &parsed.decision.source_uid,
                    parsed.language.code(),
                    parsed.language.short(),
                )
                .await?;
        }
        batch.push(candidate(parsed, &pdf));
        if batch.len() >= BATCH {
            drain_batch(&conn, std::mem::take(&mut batch), mode, &mut counts).await?;
            tracing::info!(
                read,
                created = counts.created,
                updated = counts.updated,
                "raadvst-consetat load"
            );
        }
    }
    if !batch.is_empty() {
        drain_batch(&conn, batch, mode, &mut counts).await?;
    }
    tracing::warn!(
        read,
        scans,
        unfetched,
        created = counts.created,
        updated = counts.updated,
        skipped = counts.skipped,
        errors = counts.errors,
        dry_run,
        elapsed_s = started.elapsed().as_secs(),
        "raadvst-consetat load done"
    );
    Ok(())
}

/// Moves each written document whose text is in another language than its path names, from the
/// base alone, the bucket unread; `dry_run` counts them.
async fn relabel(dir: &Path, dry_run: bool) -> Result<()> {
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let started = Instant::now();
    let (mut read, mut moved, mut taken) = (0usize, 0usize, 0usize);
    let mut by_move: HashMap<(&str, &str), usize> = HashMap::new();
    for language in RAADVST_LANGUAGES {
        for (year, kept) in kept_years(dir, language)? {
            let paths: HashMap<String, &RaadvstRow> = kept
                .rows
                .iter()
                .map(|r| (raadvst_source_uid(r.number, r.language), r))
                .collect();
            let uids: Vec<String> = paths.keys().cloned().collect();
            for chunk in uids.chunks(BATCH * 10) {
                for (uid, text) in repo.provenance_texts(chunk).await? {
                    read += 1;
                    let row = paths[&uid];
                    let Some(written_in) = RaadvstLanguage::of_text(&text) else {
                        continue;
                    };
                    if written_in == row.language {
                        continue;
                    }
                    moved += 1;
                    *by_move
                        .entry((row.language.short(), written_in.short()))
                        .or_default() += 1;
                    let to = raadvst_source_uid(row.number, written_in);
                    if !dry_run
                        && !repo
                            .relabel_provenance(&uid, &to, written_in.code(), written_in.short())
                            .await?
                    {
                        taken += 1;
                    }
                }
            }
            tracing::info!(
                lang = language.short(),
                year,
                read,
                moved,
                "raadvst-consetat relabel"
            );
        }
    }
    tracing::warn!(
        read,
        moved,
        taken,
        by_move = ?by_move,
        dry_run,
        elapsed_s = started.elapsed().as_secs(),
        "raadvst-consetat relabel done"
    );
    Ok(())
}

/// `fetch_only` reads the site into the kept years and the bucket, `relabel_only` moves the
/// documents written to their text's language; otherwise the documents the bucket holds are
/// written, none when `dry_run`.
pub async fn sync_raadvst(
    fetch_only: bool,
    limit: Option<usize>,
    dry_run: bool,
    again: bool,
    only: &[u32],
    relabel_only: bool,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let dir = settings.state_dir.join("ingest/raadvst-consetat");
    std::fs::create_dir_all(&dir)?;
    if fetch_only {
        fetch(&settings, &dir, limit).await
    } else if relabel_only {
        relabel(&dir, dry_run).await
    } else {
        load(
            &settings,
            &dir,
            limit,
            dry_run,
            again,
            &only.iter().copied().collect(),
        )
        .await
    }
}
