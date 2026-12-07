//! Parliamentary documents cut into passages, each page read from the bucket, else fetched once and
//! kept there, a document's passages rewritten when its cut changed.

use anyhow::{anyhow, bail, Result};
use lj_bucket::key;
use lj_parse::parliament_text::{self, Passage};
use lj_sources::parliament::ParliamentClient;
use lj_store::repository::{DecisionRepository, ParliamentPassageRow};

use crate::config::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum TextKind {
    /// The Sénat's reports, opinions and information reports, one page each.
    SenatReports,
    /// The Assemblée's reports, opinions and information reports from its 15th legislature.
    AnReports,
}

impl TextKind {
    fn chamber(self) -> &'static str {
        match self {
            TextKind::SenatReports => "senat",
            TextKind::AnReports => "an",
        }
    }

    /// The document's page as the base records it, the id its fetch and its object take captured.
    fn url(self) -> &'static str {
        match self {
            TextKind::SenatReports => r"^https://www\.senat\.fr/rap/([a-z0-9-]+)/[a-z0-9-]+\.html$",
            TextKind::AnReports => {
                r"^https://www\.assemblee-nationale\.fr/dyn/opendata/((?:RAPP|AVIS|RINF)ANR5L1[5-9]B\d+)\.html$"
            }
        }
    }

    fn page(self, id: &str) -> String {
        match self {
            TextKind::SenatReports => format!("https://www.senat.fr/rap/{id}/{id}_mono.html"),
            TextKind::AnReports => {
                format!("https://www.assemblee-nationale.fr/dyn/opendata/{id}.html")
            }
        }
    }

    fn object(self, id: &str) -> String {
        match self {
            TextKind::SenatReports => key::senat_report(id),
            TextKind::AnReports => key::an_document(id),
        }
    }

    fn cut(self, html: &str) -> Vec<Passage> {
        match self {
            TextKind::SenatReports => parliament_text::senat_report(html),
            TextKind::AnReports => parliament_text::an_document(html),
        }
    }
}

const WRITE_CHUNK: usize = 50;

pub async fn sync_parliament_texts(
    kind: TextKind,
    recut_before: Option<chrono::DateTime<chrono::Utc>>,
    limit: usize,
    dry_run: bool,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ParliamentClient::new(&settings.egress_proxy)
        .map_err(|e| anyhow!("parliament client: {e}"))?;
    let bucket = settings.archive()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let id_of = regex::Regex::new(kind.url())?;
    let queue = repo
        .parliament_texts_to_read(kind.chamber(), kind.url(), recut_before, limit as i64)
        .await
        .map_err(|e| anyhow!("parliament_texts_to_read: {e}"))?;
    tracing::info!(
        ?kind,
        ?recut_before,
        queued = queue.len(),
        "parliament texts: documents to read"
    );

    let (mut from_bucket, mut fetched, mut absent, mut unchanged) = (0, 0, 0, 0);
    let (mut passages, mut articles) = (0, 0);
    let mut pending: Vec<Visit> = Vec::new();
    for (uid, url) in &queue {
        let id = id_of
            .captures(url)
            .map(|c| c[1].to_string())
            .ok_or_else(|| anyhow!("{uid}: {url} names no page"))?;
        let object = kind.object(&id);
        let page = match bucket.get_zstd(&object).await? {
            Some(page) => {
                from_bucket += 1;
                Some(page)
            }
            None if recut_before.is_some() => bail!("{uid}: {object} is not in the bucket"),
            None => {
                let address = kind.page(&id);
                let page = client
                    .page(&address)
                    .await
                    .map_err(|e| anyhow!("{address}: {e}"))?;
                if let Some(page) = &page {
                    bucket.put_zstd(&object, page).await?;
                    fetched += 1;
                }
                page
            }
        };
        let Some(page) = page else {
            absent += 1;
            if !dry_run {
                pending.push((uid.clone(), None, Some(Vec::new())));
            }
            continue;
        };
        let html = String::from_utf8_lossy(&page);
        let cut = kind.cut(&html);
        passages += cut.len();
        articles += cut.iter().filter(|p| p.bill_article.is_some()).count();
        let rows: Vec<_> = cut.into_iter().map(|p| row(p, None)).collect();
        let stored = repo
            .parliament_passage_shape(uid)
            .await
            .map_err(|e| anyhow!("parliament_passage_shape {uid}: {e}"))?;
        let same = stored.len() == rows.len()
            && stored.iter().zip(&rows).all(|((heading, checksum), r)| {
                *heading == r.heading && *checksum == r.content_checksum
            });
        unchanged += usize::from(same);
        if dry_run {
            continue;
        }
        let checksum = xxhash_rust::xxh3::xxh3_64(&page) as i64;
        pending.push((uid.clone(), Some(checksum), (!same).then_some(rows)));
        if pending.len() >= WRITE_CHUNK {
            write(&conn, &repo, std::mem::take(&mut pending)).await?;
        }
    }
    if !dry_run {
        write(&conn, &repo, pending).await?;
    }
    tracing::info!(
        ?kind,
        documents = queue.len(),
        from_bucket,
        fetched,
        absent,
        unchanged,
        passages,
        articles,
        dry_run,
        "parliament texts: documents read"
    );
    Ok(())
}

pub(super) fn row(p: Passage, dossier_uid: Option<String>) -> ParliamentPassageRow {
    let speakers = p
        .speakers
        .iter()
        .map(|s| serde_json::json!({"actor": s.actor, "name": s.name, "quality": s.quality}))
        .collect();
    ParliamentPassageRow {
        content_checksum: xxhash_rust::xxh3::xxh3_64(p.text.as_bytes()) as i64,
        zone: p.zone.to_string(),
        label: p.label,
        bill_article: p.bill_article,
        amendments: p.amendments,
        speakers: serde_json::Value::Array(speakers),
        heading: Some(p.heading),
        text: p.text,
        dossier_uid,
    }
}

/// A document visited: its uid, its page's checksum, its passages unless its cut is unchanged.
type Visit = (String, Option<i64>, Option<Vec<ParliamentPassageRow>>);

async fn write(
    conn: &lj_pg::db::Connection,
    repo: &DecisionRepository<'_>,
    documents: Vec<Visit>,
) -> Result<()> {
    conn.batch_execute("BEGIN").await?;
    for (uid, checksum, rows) in &documents {
        let written = match rows {
            Some(rows) => repo.write_parliament_passages(uid, *checksum, rows).await,
            None => repo.stamp_parliament_text_visit(uid, *checksum).await,
        };
        if let Err(e) = written {
            conn.batch_execute("ROLLBACK").await?;
            return Err(anyhow!("parliament passages {uid}: {e}"));
        }
    }
    conn.batch_execute("COMMIT").await?;
    Ok(())
}
