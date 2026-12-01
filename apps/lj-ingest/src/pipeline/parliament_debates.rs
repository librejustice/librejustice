//! The floor debates of both chambers, each sitting a document cut into passages: the Assemblée's
//! from its Syceron archives, the Sénat's from its record's archive, one file per day.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, ensure, Result};
use lj_parse::parliament_debate::{an_sitting, senat_day, DebatePassage, Sitting};
use lj_sources::parliament::{
    an_debates_archive, Members, ParliamentClient, AN_REPOSITORY, SENAT_DEBATES,
};
use lj_store::repository::{DecisionRepository, ParliamentDocumentRow, ParliamentPassageRow};

use super::parliament::chrono_date;
use super::parliament_slugs::assign_parliament_slugs;
use super::parliament_texts::row;
use crate::config::Settings;

const AN_LEGISLATURES: [u16; 3] = [15, 16, 17];
const WRITE_CHUNK: usize = 20;

/// The Sénat's days from 2004 and the Assemblée's current legislature, or with `full` every
/// legislature since the 15th, each sitting whose file changed.
pub async fn sync_parliament_debates(full: bool, dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ParliamentClient::new(&settings.egress_proxy)
        .map_err(|e| anyhow!("parliament client: {e}"))?;
    let dir = settings.cache_dir().join("parliament");
    tokio::fs::create_dir_all(&dir).await?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let run = Run {
        conn: &conn,
        repo: &repo,
        dry_run,
    };

    let legislatures = if full {
        &AN_LEGISLATURES[..]
    } else {
        &AN_LEGISLATURES[AN_LEGISLATURES.len() - 1..]
    };
    let known = repo
        .parliament_checksums("an")
        .await
        .map_err(|e| anyhow!("parliament_checksums: {e}"))?;
    for &legislature in legislatures {
        let path = an_debates_archive(legislature);
        let dest = dir.join(path.replace('/', "_"));
        client
            .file(&format!("{AN_REPOSITORY}/{path}"), &dest)
            .await
            .map_err(|e| anyhow!("{path}: {e}"))?;
        let dossiers = repo
            .parliament_dossiers_by_number("an", legislature as i16)
            .await
            .map_err(|e| anyhow!("parliament_dossiers_by_number: {e}"))?;
        let stats = run
            .archive(&dest, &known, str::to_string, |name, xml| {
                let sitting = an_sitting(&decode(xml)).map_err(|e| anyhow!("{name}: {e}"))?;
                ensure!(
                    sitting.uid == stem(name),
                    "{name} holds the sitting {}",
                    sitting.uid
                );
                let rows = sitting
                    .passages
                    .iter()
                    .map(|d| {
                        let dossier = sitting.items.get(&d.item).and_then(|numbers| {
                            numbers.iter().find_map(|n| dossiers.get(n).cloned())
                        });
                        row(d.passage.clone(), dossier)
                    })
                    .collect();
                Ok(Some((an_document(&sitting), rows)))
            })
            .await?;
        stats.log("an", &legislature.to_string(), dry_run);
    }

    let dest = dir.join("senat-cri.zip");
    client
        .file(SENAT_DEBATES, &dest)
        .await
        .map_err(|e| anyhow!("Sénat debates: {e}"))?;
    let known = repo
        .parliament_checksums("senat")
        .await
        .map_err(|e| anyhow!("parliament_checksums: {e}"))?;
    let mut signets = HashMap::new();
    for (uid, aliases, _) in repo
        .parliament_dossier_ids()
        .await
        .map_err(|e| anyhow!("parliament_dossier_ids: {e}"))?
    {
        for alias in aliases {
            signets.insert(alias, uid.clone());
        }
        signets.insert(uid.clone(), uid);
    }
    let stats = run
        .archive(&dest, &known, senat_uid, |name, xml| {
            let day = stem(name);
            let Some(date) = day
                .strip_prefix('d')
                .and_then(|d| jiff::civil::Date::strptime("%Y%m%d", d).ok())
            else {
                anyhow::bail!("{name}: no day in the file's name");
            };
            let html = decode(xml);
            if !html.contains("<cri:corps") {
                return Ok(None);
            }
            let rows = senat_day(&html)
                .into_iter()
                .map(|DebatePassage { item, passage }| {
                    let dossier = signets.get(&item).cloned();
                    row(passage, dossier)
                })
                .collect();
            Ok(Some((senat_document(day, date), rows)))
        })
        .await?;
    stats.log("senat", "", dry_run);
    if !dry_run {
        assign_parliament_slugs(&repo).await?;
    }
    Ok(())
}

/// A record's text: UTF-8, else Latin-1, which most Sénat files declare and some are not.
fn decode(xml: &[u8]) -> String {
    match std::str::from_utf8(xml) {
        Ok(text) => text.to_string(),
        Err(_) => xml.iter().map(|&b| b as char).collect(),
    }
}

fn stem(name: &str) -> &str {
    name.rsplit('/')
        .next()
        .unwrap_or(name)
        .trim_end_matches(".xml")
}

/// The Sénat's day `d20261124` is the site's sitting `s20261124`.
fn senat_uid(stem: &str) -> String {
    format!("s{}", stem.trim_start_matches('d'))
}

type Cut = Option<(ParliamentDocumentRow, Vec<ParliamentPassageRow>)>;

pub(super) struct Run<'a> {
    pub(super) conn: &'a lj_pg::db::Connection,
    pub(super) repo: &'a DecisionRepository<'a>,
    pub(super) dry_run: bool,
}

#[derive(Default)]
struct Stats {
    read: usize,
    unchanged: usize,
    other_format: usize,
    passages: usize,
    chars: usize,
    linked_chars: usize,
    on_article: usize,
    on_amendment: usize,
}

impl Stats {
    fn log(&self, chamber: &str, legislature: &str, dry_run: bool) {
        tracing::info!(
            chamber,
            legislature,
            read = self.read,
            unchanged = self.unchanged,
            other_format = self.other_format,
            passages = self.passages,
            chars = self.chars,
            linked_chars = self.linked_chars,
            on_article = self.on_article,
            on_amendment = self.on_amendment,
            dry_run,
            "parliament debates: sittings read"
        );
    }
}

impl Run<'_> {
    /// Each file of `zip` whose xxh3-64 its sitting's document lacks, cut by `cut`, `None` for a
    /// format it does not read, and written `WRITE_CHUNK` sittings a transaction.
    async fn archive(
        &self,
        zip: &Path,
        known: &HashMap<String, u64>,
        uid_of: impl Fn(&str) -> String,
        mut cut: impl FnMut(&str, &[u8]) -> Result<Cut>,
    ) -> Result<Stats> {
        let mut members =
            Members::open(zip, ".xml").map_err(|e| anyhow!("{}: {e}", zip.display()))?;
        let mut stats = Stats::default();
        let mut pending = Vec::new();
        while let Some((name, xml)) = members
            .next_member()
            .map_err(|e| anyhow!("{}: {e}", zip.display()))?
        {
            stats.read += 1;
            let checksum = xxhash_rust::xxh3::xxh3_64(&xml);
            if known.get(&uid_of(stem(&name))) == Some(&checksum) {
                stats.unchanged += 1;
                continue;
            }
            let Some((mut document, rows)) = cut(&name, &xml)? else {
                stats.other_format += 1;
                continue;
            };
            document.content_checksum = checksum;
            for r in &rows {
                let chars = r.text.chars().count();
                stats.passages += 1;
                stats.chars += chars;
                if r.dossier_uid.is_some() {
                    stats.linked_chars += chars;
                }
                stats.on_article += usize::from(r.bill_article.is_some());
                stats.on_amendment += usize::from(!r.amendments.is_empty());
            }
            if self.dry_run {
                continue;
            }
            pending.push((document, rows));
            if pending.len() == WRITE_CHUNK {
                self.write(std::mem::take(&mut pending)).await?;
            }
        }
        self.write(pending).await?;
        Ok(stats)
    }

    pub(super) async fn write(
        &self,
        sittings: Vec<(ParliamentDocumentRow, Vec<ParliamentPassageRow>)>,
    ) -> Result<()> {
        if sittings.is_empty() || self.dry_run {
            return Ok(());
        }
        self.conn.batch_execute("BEGIN").await?;
        for (doc, rows) in &sittings {
            let checksum = Some(doc.content_checksum as i64);
            let done = match self.repo.upsert_parliament_document(doc).await {
                Ok(()) => {
                    self.repo
                        .write_parliament_passages(&doc.uid, checksum, rows)
                        .await
                }
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                self.conn.batch_execute("ROLLBACK").await?;
                return Err(anyhow!("{}: {e}", doc.uid));
            }
        }
        self.conn.batch_execute("COMMIT").await?;
        Ok(())
    }
}

fn an_document(s: &Sitting) -> ParliamentDocumentRow {
    let legislature = s.legislature.map_or(String::new(), |l| l.to_string());
    ParliamentDocumentRow {
        uid: s.uid.clone(),
        aliases: Vec::new(),
        chamber: "an".to_string(),
        kind: "CRSA".to_string(),
        legislature: s.legislature,
        session: s.session.clone(),
        number: s.number.clone(),
        title: s.title.clone(),
        analysis: None,
        authors: serde_json::json!([]),
        ministry: None,
        dated: s.dated.and_then(chrono_date),
        printings: serde_json::json!([]),
        url: Some(format!(
            "https://www.assemblee-nationale.fr/dyn/{legislature}/comptes-rendus/seance/{}",
            s.uid
        )),
        dossier_uid: None,
        fate: None,
        text_uid: None,
        source: "an".to_string(),
        source_uid: s.uid.clone(),
        content_checksum: 0,
    }
}

fn senat_document(day: &str, date: jiff::civil::Date) -> ParliamentDocumentRow {
    let ymd = date.strftime("%Y%m%d").to_string();
    ParliamentDocumentRow {
        uid: senat_uid(day),
        aliases: Vec::new(),
        chamber: "senat".to_string(),
        kind: "CRSA".to_string(),
        legislature: None,
        session: None,
        number: None,
        title: Some(format!(
            "Séance du {}",
            lj_core::titles::format_fr_date(&date.to_string())
        )),
        analysis: None,
        authors: serde_json::json!([]),
        ministry: None,
        dated: chrono_date(date),
        printings: serde_json::json!([]),
        url: Some(format!(
            "https://www.senat.fr/seances/s{}/s{ymd}/s{ymd}_mono.html",
            &ymd[..6]
        )),
        dossier_uid: None,
        fate: None,
        text_uid: None,
        source: "senat".to_string(),
        source_uid: day.to_string(),
        content_checksum: 0,
    }
}
