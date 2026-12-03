//! The DILA's company agreements (base ACCO), each a `legal_text` with its `company_agreement` row.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::path::Path;

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use lj_parse::{parse_acco_meta, AccoMeta};
use lj_sources::dila::{DilaArchive, DilaFond};
use lj_store::repository::{
    BodyWrite, CompanyAgreementRow, DecisionRepository, LegalTextRow, SlugSourceRow,
};
use rayon::prelude::*;
use tokio::sync::mpsc;

use crate::config::Settings;

use super::dila::dat_ids;

const NATURE: &str = "ACCORD_ENTREPRISE";
const BATCH: usize = 200;
const PARSE_THREADS: usize = 6;

/// An agreement read whole: its metadata and its file's text, empty for a file of images.
struct Read {
    meta: AccoMeta,
    text: String,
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

/// Writes the agreements each new increment updated, the stock's first with `stock`.
pub async fn sync_acco(stock: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let cache = settings.cache_dir();
    let tarballs = lj_sources::dila::tarballs_dir(&cache, DilaFond::Acco);
    let manifest = tarballs.with_file_name("manifest.json");
    if !stock && !lj_sources::dila::DilaManifest::load(&manifest)?.stock_fetched {
        tracing::info!("acco: no stock loaded yet, which a hand run does with --stock");
        return Ok(());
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
    let proxy = settings.egress_proxy.clone();
    let mut batch = tokio::task::spawn_blocking(move || {
        lj_sources::dila::sync_dila(&cache, DilaFond::Acco, Some(&proxy))
    })
    .await??;
    let no_text = settings.state_dir.join("ingest/acco/no-text.tsv");
    let mut taken: HashSet<(String, String)> = repo
        .existing_text_slugs()
        .await?
        .into_iter()
        .filter(|(jurisdiction, _)| jurisdiction == "FR")
        .collect();
    let mut tally = Tally::default();
    for archive in batch.archives.clone() {
        load_archive(&repo, &archive, &no_text, &mut taken, &mut tally).await?;
        batch.commit(&archive)?;
    }
    let slugged = super::slugs::assign_text_slugs(&repo).await?;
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
        "acco sync done, the agreements with no text listed in ingest/acco/no-text.tsv"
    );
    Ok(())
}

/// The file's path under `bureautique/`, as the metadata name it.
fn document_key(member: &str) -> Option<&str> {
    member
        .find("/bureautique/")
        .map(|at| &member[at + "/bureautique".len()..])
}

async fn load_archive(
    repo: &DecisionRepository<'_>,
    archive: &DilaArchive,
    no_text: &Path,
    taken: &mut HashSet<(String, String)>,
    tally: &mut Tally,
) -> Result<()> {
    let path = archive.path.clone();
    let (metas, deleted, refused) =
        tokio::task::spawn_blocking(move || read_metas(&path)).await??;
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
        if held.get(&meta.id) == Some(&civil(meta.updated)?) {
            tally.unchanged += 1;
        } else {
            due.insert(meta.document.clone(), meta);
        }
    }
    tracing::info!(
        archive = %archive.path.display(),
        listed,
        due = due.len(),
        "acco: metadata read"
    );
    let (tx, mut rx) = mpsc::channel::<Item>(4);
    let path = archive.path.clone();
    let reader = tokio::task::spawn_blocking(move || read_documents(&path, due, tx));
    while let Some(item) = rx.recv().await {
        match item {
            Item::Refused(why) => {
                tally.refused += 1;
                tracing::warn!(why, "acco: agreement refused");
            }
            Item::Batch(reads) => write_batch(repo, reads, no_text, taken, tally).await?,
        }
    }
    tally.no_file += reader.await??;
    for uid in deleted {
        if repo.delete_legal_text(&uid).await?.is_some() {
            tally.deleted += 1;
        }
    }
    Ok(())
}

/// Every agreement's metadata, the ids the archive deletes, the metadata files refused.
fn read_metas(archive: &Path) -> Result<(Vec<AccoMeta>, Vec<String>, usize)> {
    let (mut metas, mut deleted, mut refused) = (Vec::new(), Vec::new(), 0);
    lj_sources::tar_reader::for_each_member_filtered(
        archive,
        |name| name.ends_with(".xml") || name.ends_with(".dat"),
        |name, raw| {
            if name.ends_with(".dat") {
                deleted.extend(dat_ids(&raw));
                return Ok(());
            }
            match parse_acco_meta(&String::from_utf8_lossy(&raw)) {
                Ok(meta) => metas.push(meta),
                Err(e) => {
                    refused += 1;
                    tracing::warn!(name, error = %e, "acco: metadata refused");
                }
            }
            Ok(())
        },
    )?;
    Ok((metas, deleted, refused))
}

/// Sends the due agreements read a batch at a time, returns how many had no file in the archive.
fn read_documents(
    archive: &Path,
    mut due: HashMap<String, AccoMeta>,
    tx: mpsc::Sender<Item>,
) -> Result<usize> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(PARSE_THREADS)
        .build()?;
    let mut files: Vec<(AccoMeta, Vec<u8>)> = Vec::with_capacity(BATCH);
    let send = |files: Vec<(AccoMeta, Vec<u8>)>| -> Result<()> {
        let reads: Vec<Result<Read, String>> = pool.install(|| {
            files
                .into_par_iter()
                .map(|(meta, bytes)| {
                    let text = lj_office::open(&bytes)
                        .map(|d| d.text())
                        .map_err(|e| format!("{} {}: {e}", meta.id, meta.document))?;
                    Ok(Read { meta, text })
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
    let wanted: HashSet<String> = due.keys().cloned().collect();
    lj_sources::tar_reader::for_each_member_filtered(
        archive,
        |name| document_key(name).is_some_and(|key| wanted.contains(key)),
        |name, bytes| {
            let key = document_key(&name).expect("kept by the filter");
            let meta = due.remove(key).expect("kept by the filter");
            files.push((meta, bytes));
            if files.len() >= BATCH {
                send(std::mem::take(&mut files))?;
            }
            Ok(())
        },
    )?;
    send(files)?;
    for meta in due.values() {
        tracing::warn!(
            id = meta.id,
            document = meta.document,
            "acco: no file in the archive"
        );
    }
    Ok(due.len())
}

fn civil(date: jiff::civil::Date) -> Result<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year().into(), date.month() as u32, date.day() as u32)
        .ok_or_else(|| anyhow!("date {date}"))
}

async fn write_batch(
    repo: &DecisionRepository<'_>,
    reads: Vec<Read>,
    no_text: &Path,
    taken: &mut HashSet<(String, String)>,
    tally: &mut Tally,
) -> Result<()> {
    let mut bodies = Vec::with_capacity(reads.len());
    let mut ends = Vec::with_capacity(reads.len());
    let mut slugged = Vec::with_capacity(reads.len());
    let mut rows = Vec::with_capacity(reads.len());
    let mut empty = Vec::new();
    for Read { meta, text } in reads {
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
    if !empty.is_empty() {
        list_no_text(no_text, empty)?;
    }
    Ok(())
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

/// Adds the agreements with no text to the list kept for an OCR, each once.
fn list_no_text(path: &Path, lines: Vec<String>) -> Result<()> {
    let mut listed: BTreeSet<String> = match std::fs::read_to_string(path) {
        Ok(held) => held.lines().map(str::to_string).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => return Err(e.into()),
    };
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
