//! The amendments of both chambers, a document and its passage each: the Assemblée's JSON
//! archives since its 15th legislature, the Sénat's Ameli base since 2001.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, Result};
use lj_parse::parliament_amendment::{an_amendment, Ameli, Amendment};
use lj_parse::questions::{copy_header, copy_values, CopyRow};
use lj_sources::parliament::{
    an_amendments_archive, senat_lines, Members, ParliamentClient, AN_REPOSITORY, SENAT_AMENDMENTS,
};
use lj_store::repository::{DecisionRepository, ParliamentDocumentRow, ParliamentPassageRow};
use serde_json::{json, Value};

use super::parliament::chrono_date;
use super::parliament_debates::Run;
use super::parliament_slugs::assign_parliament_slugs;
use super::parliament_texts::row;
use crate::config::Settings;

const AN_LEGISLATURES: [u16; 3] = [15, 16, 17];
const WRITE_CHUNK: usize = 500;
const AMELI_SQL: &str = "var/opt/opendata/ameli.sql";

/// The Sénat's amendments and the Assemblée's current legislature, or with `full` every
/// legislature since the 15th, each amendment whose record changed.
pub async fn sync_parliament_amendments(full: bool, dry_run: bool) -> Result<()> {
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
    let mut dossiers = HashMap::new();
    for (uid, aliases, _) in repo
        .parliament_dossier_ids()
        .await
        .map_err(|e| anyhow!("parliament_dossier_ids: {e}"))?
    {
        for alias in aliases {
            dossiers.insert(alias, uid.clone());
        }
        dossiers.insert(uid.clone(), uid);
    }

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
        let path = an_amendments_archive(legislature);
        let dest = dir.join(path.replace('/', "_"));
        client
            .file(&format!("{AN_REPOSITORY}/{path}"), &dest)
            .await
            .map_err(|e| anyhow!("{path}: {e}"))?;
        let mut members =
            Members::open(&dest, ".json").map_err(|e| anyhow!("{}: {e}", dest.display()))?;
        let mut stats = Stats::default();
        let mut pending = Vec::new();
        while let Some((name, bytes)) = members
            .next_member()
            .map_err(|e| anyhow!("{}: {e}", dest.display()))?
        {
            stats.read += 1;
            let checksum = xxhash_rust::xxh3::xxh3_64(&bytes);
            let uid = name
                .rsplit('/')
                .next()
                .unwrap_or(&name)
                .trim_end_matches(".json");
            if known.get(uid) == Some(&checksum) {
                stats.unchanged += 1;
                continue;
            }
            let mut record: Value =
                serde_json::from_slice(&bytes).map_err(|e| anyhow!("{name}: {e}"))?;
            let record = record
                .get_mut("amendement")
                .map(Value::take)
                .ok_or_else(|| anyhow!("{name}: no amendement"))?;
            let dossier = name.split('/').nth(1).unwrap_or_default();
            let amendment = an_amendment(&record, dossier).map_err(|e| anyhow!("{name}: {e}"))?;
            pending.push(stats.cut(amendment, "an", checksum, &dossiers));
            if pending.len() == WRITE_CHUNK {
                run.write(std::mem::take(&mut pending)).await?;
            }
        }
        run.write(pending).await?;
        stats.log("an", &legislature.to_string(), dry_run);
    }

    let dest = dir.join("senat-ameli.zip");
    client
        .file(SENAT_AMENDMENTS, &dest)
        .await
        .map_err(|e| anyhow!("Sénat amendments: {e}"))?;
    let known = repo
        .parliament_checksums("senat")
        .await
        .map_err(|e| anyhow!("parliament_checksums: {e}"))?;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1024);
    let reader = tokio::task::spawn_blocking(move || {
        let mut base = Ameli::default();
        dump_rows(&dest, |table, row| base.row(table, row))?;
        dump_rows(&dest, |table, row| {
            if table == "amd" && !tx.is_closed() {
                if let Some(amendment) = base.amendment(row) {
                    // Closed only when the writer failed, which returns its own error.
                    let _ = tx.blocking_send(amendment);
                }
            }
        })
    });
    let mut stats = Stats::default();
    let mut pending = Vec::new();
    while let Some(amendment) = rx.recv().await {
        let amendment = amendment.map_err(|e| anyhow!("Sénat ameli: {e}"))?;
        stats.read += 1;
        let checksum = xxhash_rust::xxh3::xxh3_64(format!("{amendment:?}").as_bytes());
        if known.get(&amendment.uid) == Some(&checksum) {
            stats.unchanged += 1;
            continue;
        }
        pending.push(stats.cut(amendment, "senat", checksum, &dossiers));
        if pending.len() == WRITE_CHUNK {
            run.write(std::mem::take(&mut pending)).await?;
        }
    }
    reader.await??;
    run.write(pending).await?;
    stats.log("senat", "", dry_run);
    if !dry_run {
        assign_parliament_slugs(&repo).await?;
    }
    Ok(())
}

/// Each row of each `COPY` block of the Ameli dump, with its table.
fn dump_rows(zip: &Path, mut each: impl FnMut(&str, &CopyRow)) -> Result<()> {
    let mut table: Option<(String, Vec<String>)> = None;
    senat_lines(zip, AMELI_SQL, |line| {
        if let Some(header) = copy_header(line) {
            table = Some(header);
        } else if line.starts_with("\\.") {
            table = None;
        } else if let Some((name, columns)) = &table {
            each(
                name,
                &CopyRow {
                    columns,
                    values: copy_values(line),
                },
            );
        }
    })
    .map_err(|e| anyhow!("Sénat ameli: {e}"))
}

#[derive(Default)]
struct Stats {
    read: usize,
    unchanged: usize,
    written: usize,
    with_dossier: usize,
    on_article: usize,
    without_text: usize,
    with_fate: usize,
    passages: usize,
    chars: usize,
}

impl Stats {
    fn cut(
        &mut self,
        a: Amendment,
        chamber: &str,
        checksum: u64,
        dossiers: &HashMap<String, String>,
    ) -> (ParliamentDocumentRow, Vec<ParliamentPassageRow>) {
        let dossier_uid = a.dossier.as_ref().and_then(|d| dossiers.get(d)).cloned();
        self.written += 1;
        self.with_dossier += usize::from(dossier_uid.is_some());
        self.with_fate += usize::from(a.fate.is_some());
        self.without_text += usize::from(a.passages.is_empty());
        self.on_article += usize::from(a.passages.iter().any(|p| p.bill_article.is_some()));
        self.passages += a.passages.len();
        self.chars += a
            .passages
            .iter()
            .map(|p| p.text.chars().count())
            .sum::<usize>();
        let authors = a
            .authors
            .iter()
            .map(|x| json!({"name": x.name, "actor": x.actor, "quality": x.quality, "organ": x.organ}))
            .collect::<Vec<_>>();
        let document = ParliamentDocumentRow {
            uid: a.uid.clone(),
            aliases: Vec::new(),
            chamber: chamber.to_string(),
            kind: "AMEN".to_string(),
            legislature: a.legislature.map(|l| l as i16),
            session: a.session,
            number: Some(a.number),
            title: Some(a.title),
            analysis: None,
            authors: json!(authors),
            ministry: None,
            dated: a.dated.and_then(chrono_date),
            printings: json!([]),
            url: Some(a.url),
            dossier_uid,
            fate: a.fate,
            text_uid: None,
            source: chamber.to_string(),
            source_uid: a.uid,
            content_checksum: checksum,
        };
        (
            document,
            a.passages.into_iter().map(|p| row(p, None)).collect(),
        )
    }

    fn log(&self, chamber: &str, legislature: &str, dry_run: bool) {
        tracing::info!(
            chamber,
            legislature,
            read = self.read,
            unchanged = self.unchanged,
            written = self.written,
            with_dossier = self.with_dossier,
            on_article = self.on_article,
            without_text = self.without_text,
            with_fate = self.with_fate,
            passages = self.passages,
            chars = self.chars,
            dry_run,
            "parliament amendments: read"
        );
    }
}
