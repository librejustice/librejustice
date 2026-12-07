//! A company's deeds read from the INPI ahead of any click, the companies the decisions name most
//! first, each put in the bucket where the entity page serves it from. The cache holds
//! `companies.jsonl` (the last line of a SIREN wins, with the public deeds the bucket lacks) and
//! `stored.txt` (`siren/id` of each deed put). Each listing writes a row of `inpi_deed` per public
//! deed, and each download the start of the deed's text layer.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::{Days, Months, NaiveDate, Utc};
use lj_bucket::{key, Bucket};
use lj_sources::error::SourceError;
use lj_sources::inpi::{Deed, InpiClient, PAGE};
use lj_store::repository::{DecisionRepository, InpiDeedRow};
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use super::europe::europe_pool;
use crate::config::Settings;

/// With each company's latest statutes, the deeds filed in the last three years go first.
const RECENT: Months = Months::new(36);
/// Bucket puts in flight while the next deed downloads.
const PUTS: usize = 4;
/// A company is listed again this long after its last listing.
const RELIST: Days = Days::new(30);
/// The listings again take at most a tenth of a run's calls.
const RELIST_SHARE: u64 = 10;
/// A scanned deed's text layer is empty or a stamp: fewer letters than this a page is no text.
const LETTERS_PER_PAGE: usize = 200;
/// The text a deed is searched on: 44% of the text layers' characters, the first 8 pages or so.
const BODY_CHARS: usize = 20_000;
/// Bucket reads in flight while the index reads the stored deeds.
const READS: usize = 4;

#[derive(Serialize, Deserialize)]
struct Company {
    siren: String,
    listed: NaiveDate,
    /// The latest deed recording the statutes, when the listing held one.
    statutes: Option<String>,
    /// The public deeds the bucket does not hold.
    pending: Vec<Deed>,
}

struct Cache {
    dir: PathBuf,
    companies: HashMap<String, Company>,
    stored: HashSet<String>,
}

impl Cache {
    fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        let mut companies = HashMap::new();
        for line in lines(&dir.join("companies.jsonl"))? {
            let company: Company = serde_json::from_str(&line)?;
            companies.insert(company.siren.clone(), company);
        }
        let stored: HashSet<String> = lines(&dir.join("stored.txt"))?.into_iter().collect();
        // A run cut before its compaction leaves its stored deeds in the pending it listed.
        for company in companies.values_mut() {
            company
                .pending
                .retain(|d| !stored.contains(&format!("{}/{}", company.siren, d.id)));
        }
        Ok(Self {
            dir,
            companies,
            stored,
        })
    }

    fn append(&self, file: &str, line: &str) -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(file))?;
        writeln!(f, "{line}")?;
        Ok(())
    }

    fn keep(&mut self, company: Company) -> Result<()> {
        self.append("companies.jsonl", &serde_json::to_string(&company)?)?;
        self.companies.insert(company.siren.clone(), company);
        Ok(())
    }

    fn mark_stored(&mut self, siren: &str, id: &str) -> Result<()> {
        let stored = format!("{siren}/{id}");
        self.append("stored.txt", &stored)?;
        self.stored.insert(stored);
        if let Some(company) = self.companies.get_mut(siren) {
            company.pending.retain(|d| d.id != id);
        }
        Ok(())
    }

    /// Writes each file again with one line per company and per deed held.
    fn compact(&self) -> Result<()> {
        let mut companies = Vec::with_capacity(self.companies.len());
        for company in self.companies.values() {
            companies.push(serde_json::to_string(company)?);
        }
        replace(&self.dir.join("companies.jsonl"), &companies)?;
        let stored: Vec<String> = self.stored.iter().cloned().collect();
        replace(&self.dir.join("stored.txt"), &stored)
    }
}

fn lines(path: &PathBuf) -> Result<Vec<String>> {
    match fs::File::open(path) {
        Ok(f) => Ok(BufReader::new(f)
            .lines()
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn replace(path: &PathBuf, lines: &[String]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::io::BufWriter::new(fs::File::create(&tmp)?);
    for line in lines {
        writeln!(f, "{line}")?;
    }
    f.into_inner()
        .map_err(|e| anyhow!("{}: {e}", tmp.display()))?
        .sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// A company as listed: its public deeds the bucket lacks, and its latest statutes.
fn listed(siren: &str, deeds: &[Deed], stored: &HashSet<String>, today: NaiveDate) -> Company {
    let public: Vec<&Deed> = deeds
        .iter()
        .filter(|d| d.siren == siren && d.public())
        .collect();
    let statutes = public
        .iter()
        .filter(|d| d.statutes())
        .max_by(|a, b| a.filed().cmp(b.filed()))
        .map(|d| d.id.clone());
    Company {
        siren: siren.to_string(),
        listed: today,
        statutes,
        pending: public
            .into_iter()
            .filter(|d| !stored.contains(&format!("{siren}/{}", d.id)))
            .cloned()
            .collect(),
    }
}

/// The company's deeds a pass reads, its latest statutes first, then the newest filed.
fn due(company: &Company, first_pass: bool, recent: &str) -> Vec<Deed> {
    let statutes = |d: &Deed| company.statutes.as_deref() == Some(d.id.as_str());
    let mut due: Vec<Deed> = company
        .pending
        .iter()
        .filter(|d| (statutes(d) || d.filed() >= recent) == first_pass)
        .cloned()
        .collect();
    due.sort_by(|a, b| {
        statutes(b)
            .cmp(&statutes(a))
            .then_with(|| b.filed().cmp(a.filed()))
    });
    due
}

/// The ids of the company's stored deeds that its listing no longer holds as public.
fn withdrawn<'a>(siren: &str, deeds: &[Deed], held: &'a [String]) -> Vec<&'a str> {
    let public: HashSet<&str> = deeds
        .iter()
        .filter(|d| d.siren == siren && d.public())
        .map(|d| d.id.as_str())
        .collect();
    held.iter()
        .map(String::as_str)
        .filter(|id| !public.contains(id))
        .collect()
}

/// A deed's page count and the start of its text layer, `None` for a scan, from pdftotext's
/// output, a form feed closing each page.
fn text_layer(out: &str) -> (i32, Option<String>) {
    let pages = out.matches('\u{c}').count().max(1);
    let letters = out.chars().filter(|c| c.is_alphabetic()).count();
    let body =
        (letters >= LETTERS_PER_PAGE * pages).then(|| out.chars().take(BODY_CHARS).collect());
    (pages as i32, body)
}

async fn read_pdf(pdf: Vec<u8>) -> Result<(i32, Option<String>)> {
    let out =
        tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&pdf)).await??;
    Ok(text_layer(&out))
}

/// The rows of `deeds`, each with its label and types.
fn rows<'a>(deeds: &'a [(&'a Deed, String, String)]) -> Vec<InpiDeedRow<'a>> {
    deeds
        .iter()
        .map(|(d, title, kinds)| InpiDeedRow {
            inpi_id: &d.id,
            siren: &d.siren,
            filed: NaiveDate::parse_from_str(d.filed(), "%Y-%m-%d").ok(),
            title,
            kinds,
        })
        .collect()
}

fn labelled<'a>(deeds: impl Iterator<Item = &'a Deed>) -> Vec<(&'a Deed, String, String)> {
    deeds.map(|d| (d, d.label(), d.kinds())).collect()
}

struct Run {
    conn: deadpool_postgres::Object,
    client: InpiClient,
    bucket: Bucket,
    cache: Cache,
    puts: JoinSet<(String, String, usize, Result<()>)>,
    calls: u64,
    deadline: Option<Instant>,
    listed: usize,
    relisted: usize,
    stored: usize,
    bytes: usize,
    dropped: usize,
    removed: usize,
}

impl Run {
    fn spent(&self) -> bool {
        self.client.spent.calls() >= self.calls
            || self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    /// Lists again, the oldest listed first, the companies listed more than [`RELIST`] ago: a
    /// stored deed the listing no longer holds as public leaves the bucket.
    async fn relist(&mut self, today: NaiveDate) -> Result<()> {
        let mut stale: Vec<(NaiveDate, String)> = self
            .cache
            .companies
            .values()
            .filter(|c| c.listed + RELIST <= today)
            .map(|c| (c.listed, c.siren.clone()))
            .collect();
        stale.sort();
        let mut held: HashMap<String, Vec<String>> = stale
            .iter()
            .map(|(_, siren)| (siren.clone(), Vec::new()))
            .collect();
        for stored in &self.cache.stored {
            if let Some((siren, id)) = stored.split_once('/') {
                if let Some(ids) = held.get_mut(siren) {
                    ids.push(id.to_string());
                }
            }
        }
        let budget = self.calls / RELIST_SHARE;
        for batch in stale.chunks(PAGE) {
            if self.client.spent.calls() >= budget {
                break;
            }
            let sirens: Vec<String> = batch.iter().map(|(_, siren)| siren.clone()).collect();
            let deeds = self.client.deeds(&sirens).await?;
            self.index(&sirens, &deeds).await?;
            for siren in &sirens {
                for id in withdrawn(siren, &deeds, &held[siren]) {
                    self.bucket.delete(&key::inpi(siren, "acte", id)).await?;
                    self.cache.stored.remove(&format!("{siren}/{id}"));
                    self.removed += 1;
                }
                let company = listed(siren, &deeds, &self.cache.stored, today);
                self.cache.keep(company)?;
            }
            self.relisted += sirens.len();
        }
        Ok(())
    }

    async fn harvest(&mut self, ranking: &[String], today: NaiveDate) -> Result<()> {
        let recent = (today - RECENT).to_string();
        for first_pass in [true, false] {
            for (i, siren) in ranking.iter().enumerate() {
                if self.spent() {
                    return Ok(());
                }
                if !self.cache.companies.contains_key(siren) {
                    let batch: Vec<String> = ranking[i..]
                        .iter()
                        .filter(|s| !self.cache.companies.contains_key(*s))
                        .take(PAGE)
                        .cloned()
                        .collect();
                    let deeds = self.client.deeds(&batch).await?;
                    self.index(&batch, &deeds).await?;
                    for listed_siren in &batch {
                        let company = listed(listed_siren, &deeds, &self.cache.stored, today);
                        self.cache.keep(company)?;
                    }
                    self.listed += batch.len();
                }
                let mut fresh = false;
                'company: loop {
                    for deed in due(&self.cache.companies[siren], first_pass, &recent) {
                        if self.spent() {
                            return Ok(());
                        }
                        if !self.fetch(&deed).await? && !fresh {
                            while !self.puts.is_empty() {
                                self.settle_one().await?;
                            }
                            let deeds = self.client.deeds(std::slice::from_ref(siren)).await?;
                            self.index(std::slice::from_ref(siren), &deeds).await?;
                            self.cache
                                .keep(listed(siren, &deeds, &self.cache.stored, today))?;
                            self.relisted += 1;
                            fresh = true;
                            continue 'company;
                        }
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    /// The listing of `sirens` written to `inpi_deed`: a row per public deed, the others deleted.
    async fn index(&self, sirens: &[String], deeds: &[Deed]) -> Result<()> {
        let public = labelled(
            deeds
                .iter()
                .filter(|d| d.public() && sirens.contains(&d.siren)),
        );
        let rows = rows(&public);
        let kept: Vec<&str> = rows.iter().map(|r| r.inpi_id).collect();
        let repo = DecisionRepository::new(&self.conn);
        repo.inpi_deeds_prune(sirens, &kept).await?;
        for chunk in rows.chunks(1_000) {
            repo.inpi_deeds_upsert(chunk).await?;
        }
        Ok(())
    }

    /// Whether the INPI served the deed. A refused deed is left out: the INPI files some deeds
    /// again under a new id, and the old one answers 403.
    async fn fetch(&mut self, deed: &Deed) -> Result<bool> {
        let (siren, id) = (deed.siren.as_str(), deed.id.as_str());
        let pdf = match self.client.download(id).await {
            Ok(Some(pdf)) => pdf,
            Ok(None) | Err(SourceError::Invalid(_)) => {
                tracing::warn!(siren, id, "inpi: no PDF for a listed deed, left out");
                self.dropped += 1;
                if let Some(company) = self.cache.companies.get_mut(siren) {
                    company.pending.retain(|d| d.id != id);
                }
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        };
        let read = labelled(std::iter::once(deed));
        let repo = DecisionRepository::new(&self.conn);
        repo.inpi_deeds_upsert(&rows(&read)).await?;
        match read_pdf(pdf.clone()).await {
            Ok((pages, body)) => {
                repo.inpi_deed_read(id, pages, body.as_deref()).await?;
            }
            Err(e) => tracing::warn!(siren, id, error = %e, "inpi: a deed's text layer unread"),
        }
        while self.puts.len() >= PUTS {
            self.settle_one().await?;
        }
        let bucket = self.bucket.clone();
        let (siren, id) = (siren.to_string(), id.to_string());
        self.puts.spawn(async move {
            let len = pdf.len();
            let put = bucket.put(&key::inpi(&siren, "acte", &id), pdf).await;
            (siren, id, len, put.map_err(anyhow::Error::from))
        });
        Ok(true)
    }

    async fn settle_one(&mut self) -> Result<()> {
        let Some(done) = self.puts.join_next().await else {
            return Ok(());
        };
        let (siren, id, len, put) = done.map_err(|e| anyhow!("bucket put task: {e}"))?;
        match put {
            Ok(()) => {
                self.cache.mark_stored(&siren, &id)?;
                self.stored += 1;
                self.bytes += len;
            }
            Err(e) => tracing::warn!(siren, id, error = %e, "inpi: a deed's put failed"),
        }
        Ok(())
    }

    async fn finish(&mut self) -> Result<()> {
        while !self.puts.is_empty() {
            self.settle_one().await?;
        }
        self.cache.compact()?;
        let spent: Vec<String> = self
            .client
            .spent
            .0
            .iter()
            .map(|(kind, (calls, bytes))| format!("{kind} {calls} calls {} MB", bytes >> 20))
            .collect();
        let pending: usize = self.cache.companies.values().map(|c| c.pending.len()).sum();
        tracing::info!(
            calls = self.client.spent.calls(),
            spent = spent.join(", "),
            listed = self.listed,
            relisted = self.relisted,
            stored = self.stored,
            mb = self.bytes >> 20,
            dropped = self.dropped,
            removed = self.removed,
            companies = self.cache.companies.len(),
            pending,
            "inpi deeds: done"
        );
        Ok(())
    }
}

/// A connection holding the lock one run at a time takes, `None` when another run holds it.
async fn locked() -> Result<Option<deadpool_postgres::Object>> {
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn).inpi_deeds_lock().await? {
        tracing::info!("inpi deeds: another run holds the lock");
        return Ok(None);
    }
    Ok(Some(conn))
}

/// Lists again the companies due, then downloads, one call at a time, until `calls` INPI calls are
/// spent, `minutes` have passed or the INPI answers 429.
pub async fn inpi_deeds(calls: u64, minutes: Option<u64>) -> Result<()> {
    let deadline = minutes.map(|m| Instant::now() + Duration::from_secs(m * 60));
    let settings = Settings::from_env()?;
    let client = InpiClient::new(
        &settings.egress_proxy,
        &settings.inpi_username,
        &settings.inpi_password,
    )?;
    let Some(conn) = locked().await? else {
        return Ok(());
    };
    let ranking = DecisionRepository::new(&conn)
        .litigating_companies()
        .await?;
    let today = Utc::now().date_naive();
    let mut run = Run {
        conn,
        client,
        bucket: settings.archive()?,
        cache: Cache::open(settings.paths().inpi())?,
        puts: JoinSet::new(),
        calls,
        deadline,
        listed: 0,
        relisted: 0,
        stored: 0,
        bytes: 0,
        dropped: 0,
        removed: 0,
    };
    let outcome = match run.relist(today).await {
        Ok(()) => run.harvest(&ranking, today).await,
        Err(e) => Err(e),
    };
    run.finish().await?;
    match outcome {
        Err(e) => match e.downcast_ref::<SourceError>() {
            Some(SourceError::Stopped { status: 429, .. }) => {
                tracing::warn!(
                    calls = run.client.spent.calls(),
                    budget = calls,
                    "inpi deeds: the INPI answered 429, the run stops before its budget"
                );
                Ok(())
            }
            _ => bail!(e),
        },
        Ok(()) => Ok(()),
    }
}

/// Writes to `inpi_deed`, without an INPI call, a row per deed the cache has pending and the text
/// of each stored deed whose row is unread. A company whose stored deed has no row is listed
/// again by the next run, as if 30 days had passed, and the command run again reads its text.
pub async fn inpi_deeds_index() -> Result<()> {
    let settings = Settings::from_env()?;
    let Some(conn) = locked().await? else {
        return Ok(());
    };
    let repo = DecisionRepository::new(&conn);
    let mut cache = Cache::open(settings.paths().inpi())?;
    let pending = labelled(cache.companies.values().flat_map(|c| c.pending.iter()));
    for chunk in rows(&pending).chunks(1_000) {
        repo.inpi_deeds_upsert(chunk).await?;
    }
    let listed = pending.len();
    drop(pending);
    let stored: Vec<(String, String)> = cache
        .stored
        .iter()
        .filter_map(|s| s.split_once('/'))
        .map(|(siren, id)| (siren.to_string(), id.to_string()))
        .collect();
    let mut held = HashMap::new();
    for chunk in stored.chunks(5_000) {
        let ids: Vec<&str> = chunk.iter().map(|(_, id)| id.as_str()).collect();
        held.extend(repo.inpi_deeds_held(&ids).await?);
    }
    let today = Utc::now().date_naive();
    let mut unlisted = HashSet::new();
    let mut unread = Vec::new();
    for (siren, id) in stored {
        match held.get(&id) {
            None => {
                unlisted.insert(siren);
            }
            Some(false) => unread.push((siren, id)),
            Some(true) => {}
        }
    }
    for siren in &unlisted {
        if let Some(mut company) = cache.companies.remove(siren) {
            company.listed = today - RELIST;
            cache.keep(company)?;
        }
    }
    cache.compact()?;
    let bucket = settings.archive()?;
    let mut reads = JoinSet::new();
    let (mut read, mut missing) = (0, 0);
    let mut queue = unread.into_iter();
    loop {
        while reads.len() < READS {
            let Some((siren, id)) = queue.next() else {
                break;
            };
            let bucket = bucket.clone();
            reads.spawn(async move {
                let pdf = bucket.get(&key::inpi(&siren, "acte", &id)).await?;
                let text = match pdf {
                    Some(pdf) => Some(read_pdf(pdf.to_vec()).await?),
                    None => None,
                };
                anyhow::Ok((id, text))
            });
        }
        let Some(done) = reads.join_next().await else {
            break;
        };
        match done?? {
            (id, Some((pages, body))) => {
                repo.inpi_deed_read(&id, pages, body.as_deref()).await?;
                read += 1;
            }
            (id, None) => {
                tracing::warn!(id, "inpi: a stored deed is missing from the bucket");
                missing += 1;
            }
        }
    }
    tracing::info!(
        listed,
        unlisted = unlisted.len(),
        read,
        missing,
        "inpi deeds index: done"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deed(id: &str, filed: &str, libelle: &str) -> Deed {
        serde_json::from_value(serde_json::json!({
            "id": id, "siren": "552081317", "dateDepot": filed, "confidentiality": "Public",
            "deleted": false, "libelle": libelle,
        }))
        .unwrap()
    }

    #[test]
    fn the_latest_statutes_and_the_recent_deeds_go_first_the_rest_after() {
        let mut deeds = vec![
            deed("old-statutes", "2010-05-01", "Statuts mis à jour"),
            deed("statutes", "2015-03-01", "Copie des statuts mis à jour"),
            deed("pv", "2025-06-01", "Procès-verbal d'assemblée"),
            deed("newer-pv", "2026-01-10", "Procès-verbal d'assemblée"),
            deed("old-pv", "2012-01-01", "Procès-verbal d'assemblée"),
        ];
        let mut hidden = deed("confidential", "2026-02-01", "Statuts");
        hidden.confidentiality = Some("Confidentiel".into());
        deeds.push(hidden);
        let stored = HashSet::from(["552081317/old-pv".to_string()]);
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let company = listed("552081317", &deeds, &stored, today);
        assert_eq!(company.statutes.as_deref(), Some("statutes"));
        let recent = (today - RECENT).to_string();
        let ids = |pass| -> Vec<String> {
            due(&company, pass, &recent)
                .into_iter()
                .map(|d| d.id)
                .collect()
        };
        assert_eq!(ids(true), ["statutes", "newer-pv", "pv"]);
        assert_eq!(ids(false), ["old-statutes"]);
    }

    #[test]
    fn a_stored_deed_leaves_once_its_listing_no_longer_holds_it_as_public() {
        let mut hidden = deed("hidden", "2024-01-01", "Statuts");
        hidden.confidentiality = Some("Confidentiel".into());
        let mut gone = deed("gone", "2023-01-01", "Procès-verbal d'assemblée");
        gone.deleted = true;
        let deeds = vec![deed("kept", "2025-01-01", "Statuts"), hidden, gone];
        let held = ["kept", "hidden", "gone", "absent"].map(String::from);
        assert_eq!(
            withdrawn("552081317", &deeds, &held),
            ["hidden", "gone", "absent"]
        );
    }

    #[test]
    fn a_scan_has_no_text_and_a_text_is_searched_on_its_start_with_its_pages() {
        let stamp = "Greffe\u{c}\u{c}\u{c}";
        assert_eq!(text_layer(stamp), (3, None));
        let page = format!("{}\u{c}", "statuts ".repeat(1_000));
        let (pages, body) = text_layer(&page.repeat(5));
        let body = body.expect("a text layer");
        assert_eq!(pages, 5);
        assert_eq!(body.chars().count(), BODY_CHARS);
        assert_eq!(body.matches('\u{c}').count(), 2);
    }
}
