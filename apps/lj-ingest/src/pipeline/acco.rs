//! The DILA's company agreements (base ACCO), each a `legal_text` with its `company_agreement` row.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_parse::{clean_ocr_markdown, parse_acco_meta, AccoMeta};
use lj_sources::dila::DilaFond;
use lj_store::repository::{
    BodyWrite, CompanyAgreementRow, DecisionRepository, LegalTextRow, SlugSourceRow,
};
use rayon::prelude::*;
use regex::Regex;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::config::Settings;
use crate::drawn_pages::PageDrawer;
use crate::ocr::{self, Ocr};

use super::dila::dat_ids;

const NATURE: &str = "ACCORD_ENTREPRISE";
const BATCH: usize = 200;
const PARSE_THREADS: usize = 6;
/// Free bytes the unpacked files leave on the state dir's disk at least.
const DISK_FLOOR: u64 = 25 << 30;
/// Files at the OCR at once; each account's minute of pages paces them.
const OCR_IN_FLIGHT: usize = 8;
/// Characters per page under which a file is pages of images, read by the OCR: the title frames
/// of the scans measured carry 2 to 620 characters, under 100 a page.
const TEXT_FLOOR: usize = 100;

static DOCX_PAGES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<Pages>(\d+)</Pages>").expect("static regex"));
static ODT_PAGES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"meta:page-count="(\d+)""#).expect("static regex"));

/// An agreement read whole: its metadata and its file's text, empty for a file of images, and the
/// file unpacked under the state dir, removed once the agreement is written.
struct Read {
    meta: AccoMeta,
    text: String,
    file: Option<PathBuf>,
}

enum Item {
    Batch(Vec<Read>),
    Refused(String),
}

#[derive(Default)]
struct Tally {
    listed: usize,
    unchanged: usize,
    written: usize,
    no_text: usize,
    refused: usize,
    no_file: usize,
    deleted: usize,
}

/// Writes the agreements each new increment updated, the stock's first with `stock`. With
/// `dry_run`, logs the archives `reread` would bring back from the cache bucket, and stops.
pub async fn sync_acco(stock: bool, reread: Option<PathBuf>, dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let cache = settings.cache_dir();
    let tarballs = lj_sources::dila::tarballs_dir(&cache, DilaFond::Acco);
    let manifest = tarballs.with_file_name("manifest.json");
    if !stock && !lj_sources::dila::DilaManifest::load(&manifest)?.stock_fetched {
        tracing::info!("acco: no stock loaded yet, which a hand run does with --stock");
        return Ok(());
    }
    let dirs = Dirs::new(&settings.state_dir);
    let reread = reread.map(Reread::open).transpose()?;
    let holding = match &reread {
        Some(reread) => Some(Holding::read(&dirs.kept, |meta| {
            reread.documents.contains(&meta.document)
        })?),
        None => None,
    };
    if dry_run {
        let holding = holding.ok_or_else(|| anyhow!("acco: --dry-run reads a --reread list"))?;
        return holding.dry_run(&settings).await;
    }
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.court_site_lock("acco").await? {
        tracing::info!("acco: another run holds the lock");
        return Ok(());
    }
    let no_text = settings.state_dir.join("ingest/acco/no-text.tsv");
    let mut taken: HashSet<(String, String)> = repo
        .existing_text_slugs()
        .await?
        .into_iter()
        .filter(|(jurisdiction, _)| jurisdiction == "FR")
        .collect();
    let mut tally = Tally::default();
    if let (Some(mut reread), Some(holding)) = (reread, holding) {
        let listed = reread.documents.len();
        let replay =
            super::dila_cache::replay_where(&settings, DilaFond::Acco, |name| holding.wants(name))
                .await?;
        let archives = &replay.paths;
        for archive in archives {
            let reread = Some(&mut reread);
            load_archive(
                &repo, archive, &dirs, &no_text, &mut taken, &mut tally, reread,
            )
            .await?;
            let unpacked = dirs.unpacked(archive);
            if unpacked.exists() {
                std::fs::remove_dir_all(unpacked)?;
            }
        }
        let slugged = super::slugs::assign_text_slugs(&repo).await?;
        let (ranked, _) = repo.refresh_reading_ranks().await?;
        tracing::warn!(
            archives = archives.len(),
            listed,
            written = tally.written,
            no_text = tally.no_text,
            refused = tally.refused,
            no_file = tally.no_file,
            slugged,
            ranked,
            "acco reread done"
        );
        return Ok(());
    }
    let proxy = settings.egress_proxy.clone();
    let mut batch = tokio::task::spawn_blocking(move || {
        lj_sources::dila::sync_dila(&cache, DilaFond::Acco, Some(&proxy))
    })
    .await??;
    super::dila_cache::stash(&settings, DilaFond::Acco).await?;
    for archive in batch.archives.clone() {
        let path = &archive.path;
        load_archive(&repo, path, &dirs, &no_text, &mut taken, &mut tally, None).await?;
        batch.commit(&archive)?;
        let unpacked = dirs.unpacked(&archive.path);
        if unpacked.exists() {
            std::fs::remove_dir_all(unpacked)?;
        }
    }
    let slugged = super::slugs::assign_text_slugs(&repo).await?;
    let (ranked, _) = repo.refresh_reading_ranks().await?;
    tracing::warn!(
        archives = batch.archives.len(),
        listed = tally.listed,
        unchanged = tally.unchanged,
        written = tally.written,
        no_text = tally.no_text,
        refused = tally.refused,
        no_file = tally.no_file,
        deleted = tally.deleted,
        slugged,
        ranked,
        "acco sync done, the agreements with no text listed in ingest/acco/no-text.tsv"
    );
    Ok(())
}

/// Where a run keeps what a run cut short reads again: the archives' metadata members, and the due
/// files unpacked.
struct Dirs {
    kept: PathBuf,
    unpacked: PathBuf,
}

impl Dirs {
    fn new(state_dir: &Path) -> Self {
        Self {
            kept: state_dir.join("ingest/acco/kept"),
            unpacked: state_dir.join("ingest/acco/unpacked"),
        }
    }

    fn unpacked(&self, archive: &Path) -> PathBuf {
        self.unpacked.join(archive.file_name().unwrap_or_default())
    }
}

/// The file's path under `bureautique/`, as the metadata name it.
fn document_key(member: &str) -> Option<&str> {
    member
        .find("/bureautique/")
        .map(|at| &member[at + "/bureautique".len()..])
}

/// The documents `sync-acco --reread` reads again, a list each document read is taken off, so that
/// a run stopped goes on where it stopped.
struct Reread {
    list: PathBuf,
    documents: HashSet<String>,
}

impl Reread {
    fn open(list: PathBuf) -> Result<Self> {
        let documents = std::fs::read_to_string(&list)?
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        Ok(Self { list, documents })
    }

    fn done(&mut self, read: &[String]) -> Result<()> {
        for document in read {
            self.documents.remove(document);
        }
        let mut left: Vec<&String> = self.documents.iter().collect();
        left.sort();
        let tmp = self.list.with_extension("tmp");
        let mut file = std::fs::File::create(&tmp)?;
        for document in left {
            writeln!(file, "{document}")?;
        }
        std::fs::rename(&tmp, &self.list)?;
        Ok(())
    }
}

/// `reread` names the documents read again, unless the base holds their agreement at a later
/// update, from a later archive.
async fn load_archive(
    repo: &DecisionRepository<'_>,
    archive: &Path,
    dirs: &Dirs,
    no_text: &Path,
    taken: &mut HashSet<(String, String)>,
    tally: &mut Tally,
    mut reread: Option<&mut Reread>,
) -> Result<()> {
    let (path, kept) = (archive.to_path_buf(), dirs.kept.clone());
    let (metas, deleted, refused) =
        tokio::task::spawn_blocking(move || archive_metas(&path, &kept)).await??;
    tally.listed += metas.len();
    tally.refused += refused;
    let listed = metas.len();
    let mut held = HashMap::new();
    for chunk in metas.chunks(10_000) {
        let uids: Vec<String> = chunk.iter().map(|m| m.id.clone()).collect();
        held.extend(repo.company_agreement_updates(&uids).await?);
    }
    let mut due: HashMap<String, AccoMeta> = HashMap::new();
    for meta in metas {
        let updated = civil(meta.updated)?;
        let unchanged = match reread.as_deref() {
            Some(reread) => {
                !reread.documents.contains(&meta.document)
                    || held.get(&meta.id).is_some_and(|&at| at > updated)
            }
            None => held.get(&meta.id) == Some(&updated),
        };
        if unchanged {
            tally.unchanged += 1;
        } else {
            due.insert(meta.document.clone(), meta);
        }
    }
    tracing::info!(
        archive = %archive.display(),
        listed,
        due = due.len(),
        "acco: metadata read"
    );
    let (tx, mut rx) = mpsc::channel::<Item>(4);
    let (path, unpacked) = (archive.to_path_buf(), dirs.unpacked(archive));
    let reader = tokio::task::spawn_blocking(move || read_documents(&path, &unpacked, due, tx));
    while let Some(item) = rx.recv().await {
        match item {
            Item::Refused(why) => {
                tally.refused += 1;
                tracing::warn!(why, "acco: agreement refused");
            }
            Item::Batch(reads) => {
                let written: Vec<PathBuf> = reads
                    .iter()
                    .filter(|read| !read.text.trim().is_empty())
                    .filter_map(|read| read.file.clone())
                    .collect();
                let documents: Vec<String> = reads
                    .iter()
                    .map(|read| read.meta.document.clone())
                    .collect();
                let (empty, wrote) = write_batch(repo, reads, taken, tally).await?;
                list_no_text(no_text, empty, &wrote)?;
                for file in written {
                    std::fs::remove_file(file)?;
                }
                if let Some(reread) = reread.as_deref_mut() {
                    reread.done(&documents)?;
                }
            }
        }
    }
    tally.no_file += reader.await??;
    if reread.is_some() {
        return Ok(());
    }
    for uid in deleted {
        if repo.delete_legal_text(&uid).await?.is_some() {
            tally.deleted += 1;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Metas {
    metas: Vec<AccoMeta>,
    deleted: Vec<String>,
    refused: usize,
}

impl Metas {
    fn member(&mut self, name: &str, raw: &[u8]) {
        if name.ends_with(".dat") {
            self.deleted.extend(dat_ids(raw));
            return;
        }
        match parse_acco_meta(&String::from_utf8_lossy(raw)) {
            Ok(meta) => self.metas.push(meta),
            Err(e) => {
                self.refused += 1;
                tracing::warn!(name, error = %e, "acco: metadata refused");
            }
        }
    }
}

/// Every agreement's metadata, the ids the archive deletes, the metadata files refused. The
/// metadata members are kept under `kept` with the archive's size, read back by a later run in
/// seconds where the archive takes minutes (4 min 09 s for the stock), the archive brought back
/// from the cache bucket included.
fn archive_metas(archive: &Path, kept: &Path) -> Result<(Vec<AccoMeta>, Vec<String>, usize)> {
    let stamp = std::fs::metadata(archive)?.len().to_string();
    let path = kept.join(format!(
        "{}.members.zst",
        archive.file_name().unwrap_or_default().to_string_lossy()
    ));
    let mut read = Metas::default();
    if read_kept_members(&path, Some(&stamp), &mut read)? {
        return Ok((read.metas, read.deleted, read.refused));
    }
    let mut read = Metas::default();
    std::fs::create_dir_all(kept)?;
    let partial = path.with_extension(format!("partial{}", std::process::id()));
    let file = std::io::BufWriter::new(std::fs::File::create(&partial)?);
    let mut out = zstd::Encoder::new(file, 3)?;
    writeln!(out, "{stamp}")?;
    lj_sources::tar_reader::for_each_member_filtered(
        archive,
        |name| name.ends_with(".xml") || name.ends_with(".dat"),
        |name, raw| {
            for part in [name.as_bytes(), &raw] {
                out.write_all(&(part.len() as u32).to_le_bytes())?;
                out.write_all(part)?;
            }
            read.member(&name, &raw);
            Ok(())
        },
    )?;
    out.finish()?.flush()?;
    std::fs::rename(&partial, &path)?;
    Ok((read.metas, read.deleted, read.refused))
}

/// The archives a run reads: those whose kept metadata names an agreement it wants, and those
/// with none kept, whose archive alone tells what it holds.
struct Holding {
    kept: PathBuf,
    names: HashSet<String>,
}

impl Holding {
    fn read(kept: &Path, wanted: impl Fn(&AccoMeta) -> bool) -> Result<Self> {
        let mut names = HashSet::new();
        if kept.exists() {
            for entry in std::fs::read_dir(kept)? {
                let path = entry?.path();
                let Some(archive) = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_suffix(".members.zst"))
                else {
                    continue;
                };
                let mut read = Metas::default();
                read_kept_members(&path, None, &mut read)?;
                if read.metas.iter().any(&wanted) {
                    names.insert(archive.to_string());
                }
            }
        }
        Ok(Self {
            kept: kept.to_path_buf(),
            names,
        })
    }

    fn wants(&self, archive: &str) -> bool {
        self.names.contains(archive) || !self.kept.join(format!("{archive}.members.zst")).exists()
    }

    /// Logs the archives the run would bring back from the cache bucket, and their size.
    async fn dry_run(&self, settings: &Settings) -> Result<()> {
        let bucket = settings.cache()?;
        let missing =
            super::dila_cache::missing(settings, DilaFond::Acco, |name| self.wants(name)).await?;
        let mut bytes = 0;
        for (key, _) in &missing {
            let size = bucket
                .size(key)
                .await?
                .ok_or_else(|| anyhow!("{key}: gone from the cache bucket"))?;
            bytes += size;
            tracing::warn!(key, size, "acco: an archive the run would bring back");
        }
        tracing::warn!(
            holding = self.names.len(),
            archives = missing.len(),
            bytes,
            "acco dry run done, nothing fetched"
        );
        Ok(())
    }
}

/// Feeds the members kept at `path` to `read`, false when none are kept, or none for the archive
/// `stamp` names.
fn read_kept_members(path: &Path, stamp: Option<&str>, read: &mut Metas) -> Result<bool> {
    let Ok(file) = std::fs::File::open(path) else {
        return Ok(false);
    };
    let mut input = std::io::BufReader::new(zstd::Decoder::new(file)?);
    let mut head = String::new();
    input.read_line(&mut head)?;
    if stamp.is_some_and(|stamp| head.trim_end() != stamp) {
        return Ok(false);
    }
    let part = |input: &mut dyn std::io::Read| -> Result<Option<Vec<u8>>> {
        let mut len = [0u8; 4];
        match input.read_exact(&mut len) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
            Err(e) => return Err(e.into()),
        }
        let mut bytes = vec![0u8; u32::from_le_bytes(len) as usize];
        input.read_exact(&mut bytes)?;
        Ok(Some(bytes))
    };
    while let Some(name) = part(&mut input)? {
        let raw =
            part(&mut input)?.ok_or_else(|| anyhow!("{}: a member cut short", path.display()))?;
        read.member(&String::from_utf8_lossy(&name), &raw);
    }
    Ok(true)
}

/// Sends the due agreements read a batch at a time, returns how many had no file in the archive. A
/// thread unpacks the due files under `unpacked` ahead of the reading, so that a run cut short
/// reads them again from there before it reads the archive, which it then reads only for those
/// still packed.
fn read_documents(
    archive: &Path,
    unpacked: &Path,
    mut due: HashMap<String, AccoMeta>,
    tx: mpsc::Sender<Item>,
) -> Result<usize> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(PARSE_THREADS)
        .build()?;
    let mut files: Vec<(AccoMeta, Vec<u8>, PathBuf)> = Vec::with_capacity(BATCH);
    let send = |files: Vec<(AccoMeta, Vec<u8>, PathBuf)>| -> Result<()> {
        let reads: Vec<Result<Read, String>> = pool.install(|| {
            files
                .into_par_iter()
                .map(|(meta, bytes, file)| {
                    let mut text = lj_office::open(&bytes)
                        .map(|d| d.text_with_frames())
                        .map_err(|e| format!("{} {}: {e}", meta.id, meta.document))?;
                    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
                    let odt = meta.document.ends_with(".odt");
                    if office_pages(&bytes, odt).is_some_and(|pages| chars < TEXT_FLOOR * pages) {
                        text.clear();
                    }
                    Ok(Read {
                        meta,
                        text,
                        file: Some(file),
                    })
                })
                .collect()
        });
        let mut batch = Vec::with_capacity(reads.len());
        for read in reads {
            match read {
                Ok(read) => batch.push(read),
                Err(why) => tx.blocking_send(Item::Refused(why))?,
            }
        }
        tx.blocking_send(Item::Batch(batch))?;
        Ok(())
    };
    let at = |key: &str| unpacked.join(key.trim_start_matches('/'));
    let (on_disk, packed): (Vec<String>, Vec<String>) =
        due.keys().cloned().partition(|key| at(key).exists());
    tracing::info!(
        unpacked = on_disk.len(),
        packed = packed.len(),
        "acco: due files"
    );
    let (names, unpacked_names) = std::sync::mpsc::channel::<String>();
    let unpacker = {
        let (archive, unpacked) = (archive.to_path_buf(), unpacked.to_path_buf());
        let packed: HashSet<String> = packed.into_iter().collect();
        std::thread::spawn(move || unpack(&archive, &unpacked, packed, names))
    };
    for key in on_disk.into_iter().chain(unpacked_names) {
        let file = at(&key);
        let bytes = std::fs::read(&file)?;
        let meta = due.remove(&key).expect("a due file");
        files.push((meta, bytes, file));
        if files.len() >= BATCH {
            send(std::mem::take(&mut files))?;
        }
    }
    send(files)?;
    unpacker
        .join()
        .map_err(|_| anyhow!("acco: the unpacking thread panicked"))??;
    for meta in due.values() {
        tracing::warn!(
            id = meta.id,
            document = meta.document,
            "acco: no file in the archive"
        );
    }
    Ok(due.len())
}

/// Writes each wanted file of `archive` under `unpacked`, named as it is written; stops, failing,
/// where the disk would keep less than [`DISK_FLOOR`] free.
fn unpack(
    archive: &Path,
    unpacked: &Path,
    wanted: HashSet<String>,
    names: std::sync::mpsc::Sender<String>,
) -> Result<()> {
    if wanted.is_empty() {
        return Ok(());
    }
    let mut free = free_bytes(unpacked)?;
    let mut written = 0u64;
    lj_sources::tar_reader::for_each_member_filtered(
        archive,
        |name| document_key(name).is_some_and(|key| wanted.contains(key)),
        |name, bytes| {
            if written >= 1 << 30 {
                (free, written) = (free_bytes(unpacked)?, 0);
            }
            if free.saturating_sub(written) < DISK_FLOOR + bytes.len() as u64 {
                anyhow::bail!(
                    "acco: unpacking stopped above the {} GiB disk floor",
                    DISK_FLOOR >> 30
                );
            }
            let key = document_key(&name).expect("kept by the filter");
            let file = unpacked.join(key.trim_start_matches('/'));
            std::fs::create_dir_all(file.parent().expect("a file under the dir"))?;
            let partial = PathBuf::from(format!("{}.part", file.display()));
            std::fs::write(&partial, &bytes)?;
            std::fs::rename(&partial, &file)?;
            written += bytes.len() as u64;
            names
                .send(key.to_string())
                .map_err(|_| anyhow!("acco: the reading of the unpacked files stopped"))
        },
    )
}

/// The bytes free on the disk holding `dir`, as `df` reads them.
fn free_bytes(dir: &Path) -> Result<u64> {
    std::fs::create_dir_all(dir)?;
    let out = std::process::Command::new("df")
        .args(["-B1", "--output=avail"])
        .arg(dir)
        .output()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .nth(1)
        .and_then(|line| line.trim().parse().ok())
        .ok_or_else(|| anyhow!("df {}: no free size", dir.display()))
}

fn civil(date: jiff::civil::Date) -> Result<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year().into(), date.month() as u32, date.day() as u32)
        .ok_or_else(|| anyhow!("date {date}"))
}

/// Writes the agreements read with a text, and returns the `id\tdocument` lines of those read with
/// none and the ids of those written.
async fn write_batch(
    repo: &DecisionRepository<'_>,
    reads: Vec<Read>,
    taken: &mut HashSet<(String, String)>,
    tally: &mut Tally,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut bodies = Vec::with_capacity(reads.len());
    let mut ends = Vec::with_capacity(reads.len());
    let mut slugged = Vec::with_capacity(reads.len());
    let mut rows = Vec::with_capacity(reads.len());
    let mut empty = Vec::new();
    for Read { meta, text, .. } in reads {
        let text = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if text.is_empty() {
            empty.push(format!("{}\t{}", meta.id, meta.document));
            continue;
        }
        let end = meta.ends.map(civil).transpose()?;
        let title = format!("{} ({})", meta.title, meta.company);
        let (signed, published) = (civil(meta.signed)?, civil(meta.published)?);
        slugged.push(SlugSourceRow {
            text_uid: meta.id.clone(),
            title: title.clone(),
            jurisdiction: "FR".to_string(),
            date_texte: Some(signed.to_string()),
            date_publi: Some(published.to_string()),
            nor: None,
        });
        repo.upsert_legal_text(&LegalTextRow {
            text_uid: meta.id.clone(),
            jurisdiction: "FR".to_string(),
            title_key: lj_extract::extract::normalize_instrument(&title),
            title,
            nature: NATURE.to_string(),
            last_modified: Some(civil(meta.updated)?),
            date_texte: Some(signed),
            date_publi: Some(published),
            eli: None,
            nor: None,
            instrument_key: None,
            status: None,
        })
        .await
        .map_err(|e| anyhow!("upsert_legal_text {}: {e}", meta.id))?;
        bodies.push((meta.id.clone(), body(&meta, &text)));
        ends.push(end);
        rows.push(CompanyAgreementRow {
            text_uid: meta.id.clone(),
            deposit_number: meta.number.clone(),
            siret: meta.siret.clone(),
            company: meta.company.clone(),
            ape: meta.ape.clone(),
            sector: meta.sector.clone(),
            idcc: meta.idcc.clone(),
            whole: meta.whole,
            themes: meta.themes.iter().map(|(_, label)| label.clone()).collect(),
            unions: meta.unions.clone(),
            deposited: civil(meta.deposited)?,
            signed,
            effective: meta.effective.map(civil).transpose()?,
            ends: end,
            updated: civil(meta.updated)?,
        });
    }
    slug_texts(repo, &slugged, taken).await?;
    repo.write_text_bodies_until("acco", &bodies, &ends, BodyWrite::Replace)
        .await
        .map_err(|e| anyhow!("write_text_bodies_until: {e}"))?;
    repo.upsert_company_agreements(&rows)
        .await
        .map_err(|e| anyhow!("upsert_company_agreements: {e}"))?;
    tally.written += rows.len();
    tally.no_text += empty.len();
    Ok((empty, rows.into_iter().map(|row| row.text_uid).collect()))
}

/// Slugs the texts before their bodies are written, which copy the slug: each body row is then written once.
async fn slug_texts(
    repo: &DecisionRepository<'_>,
    texts: &[SlugSourceRow],
    taken: &mut HashSet<(String, String)>,
) -> Result<()> {
    let mut slugs = Vec::with_capacity(texts.len());
    for text in texts {
        let slug = super::slugs::pick_slug(text, taken)?;
        taken.insert((text.jurisdiction.clone(), slug.clone()));
        slugs.push((text.text_uid.clone(), slug));
    }
    repo.begin_slug_pass().await?;
    let written = repo.set_text_slugs(&slugs).await;
    repo.end_slug_pass(written.is_ok()).await?;
    written?;
    Ok(())
}

/// Adds `lines` to the list at `path`, each once, and takes off it the agreements `off`.
fn list_no_text(path: &Path, lines: Vec<String>, off: &[String]) -> Result<()> {
    let off: HashSet<&str> = off.iter().map(String::as_str).collect();
    let mut listed: BTreeSet<String> = match std::fs::read_to_string(path) {
        Ok(held) => held.lines().map(str::to_string).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(e.into()),
    };
    let before = listed.len();
    listed.retain(|line| {
        !line
            .split_once('\t')
            .is_some_and(|(id, _)| off.contains(id))
    });
    if lines.is_empty() && listed.len() == before {
        return Ok(());
    }
    listed.extend(lines);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tsv.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    for line in &listed {
        writeln!(file, "{line}")?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The agreement's metadata in a few lines, its text, then the source the licence asks for.
fn body(meta: &AccoMeta, text: &str) -> String {
    let day = |d: jiff::civil::Date| d.strftime("%d/%m/%Y").to_string();
    let mut company = format!("Entreprise : {}, SIRET {}", meta.company, meta.siret);
    match (&meta.ape, &meta.sector) {
        (Some(ape), Some(sector)) => company.push_str(&format!(", APE {ape} ({sector})")),
        (Some(ape), None) => company.push_str(&format!(", APE {ape}")),
        _ => {}
    }
    let mut lines = vec![company];
    if let Some(idcc) = &meta.idcc {
        lines.push(format!("Convention collective : IDCC {idcc}"));
    }
    if !meta.themes.is_empty() {
        let themes: Vec<&str> = meta.themes.iter().map(|(_, l)| l.as_str()).collect();
        lines.push(format!("Thèmes : {}", themes.join(", ")));
    }
    if !meta.unions.is_empty() {
        lines.push(format!("Syndicats : {}", meta.unions.join(", ")));
    }
    let mut dates = format!(
        "Conclu le {}, déposé le {}",
        day(meta.signed),
        day(meta.deposited)
    );
    match (meta.effective, meta.ends) {
        (Some(from), Some(to)) => {
            dates.push_str(&format!(", en vigueur du {} au {}", day(from), day(to)))
        }
        (Some(from), None) => dates.push_str(&format!(", en vigueur à partir du {}", day(from))),
        _ => {}
    }
    lines.push(dates);
    format!(
        "{}\n\n{text}\n\nSource : base ACCO (DILA), {}, mise à jour le {}.",
        lines.join("\n"),
        meta.id,
        day(meta.updated)
    )
}

/// Reading the archive stops once `--limit` files went to the OCR.
#[derive(Debug)]
struct Enough;

impl std::fmt::Display for Enough {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the limit is reached")
    }
}

impl std::error::Error for Enough {}

#[derive(Default)]
struct OcrTally {
    listed: usize,
    held: usize,
    files: usize,
    pages: usize,
    answers_kept: usize,
    read: usize,
    failed: usize,
    written: usize,
    no_text: usize,
}

enum Outcome {
    Counted,
    Failed,
    Read { read: Box<Read>, kept: bool },
}

struct Scan {
    pages: usize,
    outcome: Outcome,
}

/// The agreements `ingest/acco/no-text.tsv` lists, the pages of their files that show a picture or
/// its text laid out on `fonts`, drawn and read by the Mistral OCR, from the archives that hold
/// them, the stock first, and written as `sync-acco` writes them, each answer kept in the bucket
/// and each agreement written taken off the list, each one read to no text moved to
/// `ocr-empty.tsv`; with `count`, those pages counted and nothing sent. `limit` caps the files
/// sent. With `dry_run`, logs the archives the run would bring back from the cache bucket, and
/// stops.
pub async fn ocr_acco(
    count: bool,
    limit: Option<usize>,
    fonts: PathBuf,
    dry_run: bool,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let no_text = settings.state_dir.join("ingest/acco/no-text.tsv");
    let ocr_empty = settings.state_dir.join("ingest/acco/ocr-empty.tsv");
    let lists = (no_text.as_path(), ocr_empty.as_path());
    let listed: HashSet<String> = std::fs::read_to_string(&no_text)?
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(id, _)| id.to_string())
        .collect();
    let holding = Holding::read(&Dirs::new(&settings.state_dir).kept, |meta| {
        listed.contains(&meta.id)
    })?;
    if dry_run {
        return holding.dry_run(&settings).await;
    }
    let drawer = Arc::new(PageDrawer::new(&fonts)?);
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.court_site_lock("acco").await? {
        tracing::info!("acco ocr: another run holds the lock");
        return Ok(());
    }
    let replay =
        super::dila_cache::replay_where(&settings, DilaFond::Acco, |name| holding.wants(name))
            .await?;
    let ocr = if count {
        None
    } else {
        Some(
            Ocr::from_pool(&repo)
                .await?
                .ok_or_else(|| anyhow!("acco ocr: no key in the OCR pool"))?,
        )
    };
    let bucket = settings.archive()?;
    let mut taken: HashSet<(String, String)> = if count {
        HashSet::new()
    } else {
        repo.existing_text_slugs()
            .await?
            .into_iter()
            .filter(|(jurisdiction, _)| jurisdiction == "FR")
            .collect()
    };
    let mut tally = OcrTally {
        listed: listed.len(),
        ..OcrTally::default()
    };
    for archive in &replay.paths {
        let left = limit.map(|limit| limit.saturating_sub(tally.files));
        if left == Some(0) || ocr.as_ref().is_some_and(Ocr::spent) {
            break;
        }
        let due = ocr_due(&repo, archive, &listed, &mut tally).await?;
        if due.is_empty() {
            continue;
        }
        let (tx, rx) = mpsc::channel::<(AccoMeta, Vec<u8>)>(OCR_IN_FLIGHT);
        let path = archive.clone();
        let reader = tokio::task::spawn_blocking(move || read_scans(&path, due, left, tx));
        let files = futures::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|file| (file, rx))
        });
        let mut scans = Box::pin(
            files
                .map(|(meta, file)| read_scan(ocr.as_ref(), &bucket, drawer.clone(), meta, file))
                .buffer_unordered(OCR_IN_FLIGHT),
        );
        let mut batch: Vec<Read> = Vec::new();
        while let Some(scan) = scans.next().await {
            let scan = scan?;
            tally.files += 1;
            tally.pages += scan.pages;
            match scan.outcome {
                Outcome::Counted => {}
                Outcome::Failed => tally.failed += 1,
                Outcome::Read { read, kept } => {
                    tally.read += 1;
                    tally.answers_kept += usize::from(kept);
                    batch.push(*read);
                }
            }
            if batch.len() >= BATCH {
                write_read(
                    &repo,
                    std::mem::take(&mut batch),
                    lists,
                    &mut taken,
                    &mut tally,
                )
                .await?;
            }
            if ocr.as_ref().is_some_and(Ocr::spent) {
                tracing::warn!("acco ocr: every key of the pool refused, stopping");
                break;
            }
        }
        drop(scans);
        write_read(&repo, batch, lists, &mut taken, &mut tally).await?;
        if let Err(e) = reader.await? {
            if !ocr.as_ref().is_some_and(Ocr::spent) {
                return Err(e);
            }
        }
    }
    if let Some(ocr) = &ocr {
        ocr.park_spent(&repo).await?;
    }
    let ranked = match tally.written {
        0 => 0,
        _ => repo.refresh_reading_ranks().await?.0,
    };
    tracing::warn!(
        count,
        ranked,
        listed = tally.listed,
        held = tally.held,
        files = tally.files,
        pages = tally.pages,
        answers_kept = tally.answers_kept,
        read = tally.read,
        failed = tally.failed,
        written = tally.written,
        no_text = tally.no_text,
        "acco ocr done"
    );
    Ok(())
}

/// The listed agreements `archive` carries and the base holds at no update as recent, by file.
async fn ocr_due(
    repo: &DecisionRepository<'_>,
    archive: &Path,
    listed: &HashSet<String>,
    tally: &mut OcrTally,
) -> Result<HashMap<String, AccoMeta>> {
    let path = archive.to_path_buf();
    let kept = Dirs::new(&Settings::from_env()?.state_dir).kept;
    let (metas, _, _) = tokio::task::spawn_blocking(move || archive_metas(&path, &kept)).await??;
    let metas: Vec<AccoMeta> = metas
        .into_iter()
        .filter(|meta| listed.contains(&meta.id))
        .collect();
    let mut held = HashMap::new();
    for chunk in metas.chunks(10_000) {
        let uids: Vec<String> = chunk.iter().map(|meta| meta.id.clone()).collect();
        held.extend(repo.company_agreement_updates(&uids).await?);
    }
    let mut due = HashMap::new();
    for meta in metas {
        let updated = civil(meta.updated)?;
        if held.get(&meta.id).is_some_and(|&at| at > updated) {
            tally.held += 1;
        } else {
            due.insert(meta.document.clone(), meta);
        }
    }
    tracing::info!(archive = %archive.display(), due = due.len(), "acco ocr: listed files due");
    Ok(due)
}

/// Sends each due file of `archive`, `left` at most.
fn read_scans(
    archive: &Path,
    mut due: HashMap<String, AccoMeta>,
    left: Option<usize>,
    tx: mpsc::Sender<(AccoMeta, Vec<u8>)>,
) -> Result<()> {
    let mut sent = 0;
    let wanted: HashSet<String> = due.keys().cloned().collect();
    let walked = lj_sources::tar_reader::for_each_member_filtered(
        archive,
        |name| document_key(name).is_some_and(|key| wanted.contains(key)),
        |name, file| {
            if left.is_some_and(|left| sent >= left) {
                return Err(Enough.into());
            }
            let key = document_key(&name).expect("kept by the filter");
            let meta = due.remove(key).expect("kept by the filter");
            sent += 1;
            tx.blocking_send((meta, file))
                .map_err(|_| anyhow!("acco ocr: the reader of the files stopped"))
        },
    );
    match walked {
        Err(e) if e.is::<Enough>() => Ok(()),
        other => other,
    }
}

/// One file's pages to read, and with `ocr` its text, from the answer kept in the bucket else
/// from the OCR, each page's answer kept as it comes and the whole once read.
async fn read_scan(
    ocr: Option<&Ocr>,
    bucket: &Bucket,
    drawer: Arc<PageDrawer>,
    meta: AccoMeta,
    file: Vec<u8>,
) -> Result<Scan> {
    let pages = {
        let drawer = drawer.clone();
        tokio::task::spawn_blocking(move || drawer.pages_to_read(&file, TEXT_FLOOR)).await??
    };
    let count = pages.len();
    let Some(ocr) = ocr else {
        return Ok(Scan {
            pages: count,
            outcome: Outcome::Counted,
        });
    };
    let at = key::acco_ocr(&meta.id);
    let (mut answer, mut kept) = ocr::kept_answer(bucket, &at).await?;
    if kept && answer.len() != count {
        // A whole holds an answer for each page drawn, null when invented: another count is
        // another drawing's.
        answer.clear();
        kept = false;
    }
    if !kept {
        let stem = at.trim_end_matches(".json.zst");
        for (n, page) in (1u32..).zip(pages) {
            if answer.contains_key(&n) {
                continue;
            }
            let drawer = drawer.clone();
            let png = tokio::task::spawn_blocking(move || drawer.png(&page)).await??;
            match ocr.image(&png, &format!("{} page {n}", meta.id)).await {
                Ok(Some(page)) => {
                    ocr::keep(bucket, &ocr::page_key(stem, n), &page).await?;
                    answer.insert(n, page);
                }
                Ok(None) => {
                    answer.insert(n, Value::Null);
                }
                Err(e) => {
                    tracing::warn!(id = meta.id, page = n, error = %e, "acco ocr: a page not read");
                    return Ok(Scan {
                        pages: count,
                        outcome: Outcome::Failed,
                    });
                }
            }
        }
        let whole: Vec<Value> = answer.values().cloned().collect();
        ocr::keep_whole(bucket, &at, &whole, answer.keys().copied()).await?;
    }
    let text = answer
        .values()
        .map(|page| clean_ocr_markdown(&ocr::markdown(page)))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Scan {
        pages: count,
        outcome: Outcome::Read {
            read: Box::new(Read {
                meta,
                text,
                file: None,
            }),
            kept,
        },
    })
}

/// The page count a Word or OpenDocument file states, else the count of its images.
fn office_pages(file: &[u8], odt: bool) -> Option<usize> {
    let (stated, images) = if odt {
        let package = lj_office::odt::container::OdtPackage::open(file).ok()?;
        let meta = package.entry(0, "meta.xml").map(String::from_utf8_lossy);
        let stated = meta.and_then(|m| ODT_PAGES.captures(&m)?[1].parse().ok());
        (stated, package.binaries().len())
    } else {
        let package = lj_office::ooxml::OoxmlPackage::open(file).ok()?;
        let app = package
            .entry("docProps/app.xml")
            .map(String::from_utf8_lossy);
        let stated = app.and_then(|a| DOCX_PAGES.captures(&a)?[1].parse().ok());
        (stated, package.binaries().len())
    };
    stated
        .filter(|&pages: &usize| pages > 0)
        .or((images > 0).then_some(images))
}

/// Writes the agreements the OCR read a text in, and moves those it read none in from `lists.0`,
/// the list it reads, to `lists.1`.
async fn write_read(
    repo: &DecisionRepository<'_>,
    reads: Vec<Read>,
    lists: (&Path, &Path),
    taken: &mut HashSet<(String, String)>,
    tally: &mut OcrTally,
) -> Result<()> {
    if reads.is_empty() {
        return Ok(());
    }
    let mut wrote = Tally::default();
    let (empty, written) = write_batch(repo, reads, taken, &mut wrote).await?;
    let read: Vec<String> = empty
        .iter()
        .filter_map(|line| line.split_once('\t'))
        .map(|(id, _)| id.to_string())
        .chain(written.iter().cloned())
        .collect();
    list_no_text(lists.1, empty, &written)?;
    list_no_text(lists.0, Vec::new(), &read)?;
    tally.written += wrote.written;
    tally.no_text += wrote.no_text;
    Ok(())
}
