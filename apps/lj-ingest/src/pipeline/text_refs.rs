//! Cross-references and citations of the referential: one `doc_extract` pass
//! over every `legal_article` version feeds `text_case_citation` (norm to
//! decision) and `text_legal_citation` (norm to article, resolved spans, never
//! a self-reference). Written by replacement per `owner_text_uid`; pending
//! case keys are resolved at the end of the pass.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use lj_pg::db::Connection;
use tokio::sync::mpsc;

use lj_store::repository::DecisionRepository;

use crate::config::Settings;
use lj_extract_rows::{build_declared, owner_rows, Declared, OwnerRows};

/// Article versions per keyset page, extracted in parallel by rayon.
const PAGE: i64 = 2_000;

/// The pass is idempotent, a crash replays it, and its foreign keys aim at the
/// catalogue read from the same base.
const SESSION: &str = "SET statement_timeout = 0; \
                       SET session_replication_role = replica; \
                       SET synchronous_commit = off";

/// One full extraction: article versions to `text_case_citation` and
/// `text_legal_citation`.
pub async fn extract_text_refs() -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    conn.batch_execute(SESSION)
        .await
        .map_err(|e| anyhow!("session setup: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let ctx = super::extract_ctx(&conn).await?;
    let declared_rows = repo.declared_article_cites().await?;
    let n_declared = declared_rows.len();
    let declared: &'static Declared = Box::leak(Box::new(build_declared(declared_rows)));
    tracing::info!(
        edges = n_declared,
        keys = declared.len(),
        "declared cross-reference oracle loaded"
    );

    let writer_conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    writer_conn
        .batch_execute(SESSION)
        .await
        .map_err(|e| anyhow!("session setup: {e}"))?;
    let (to_writer, from_reader) = mpsc::channel(2);
    let writer = tokio::spawn(write_texts(writer_conn, from_reader));

    // The keyset's low sentinel: the empty `text_uid` sorts first, and
    // `NaiveDate::MIN` overflows Postgres' DATE.
    let mut after = (
        String::new(),
        String::new(),
        NaiveDate::from_ymd_opt(1, 1, 1).unwrap(),
    );
    let (mut read, mut extract) = (Duration::ZERO, Duration::ZERO);
    let started = Instant::now();
    let mut page = repo
        .legal_article_versions_page((&after.0, &after.1, after.2), PAGE)
        .await?;
    read += started.elapsed();
    // A page cuts a text anywhere: the last text of a page waits for the next.
    let mut current: Option<(String, OwnerRows)> = None;
    let mut versions = 0usize;
    let mut texts = 0usize;
    while let Some(last) = page.last() {
        after = (last.0.clone(), last.1.clone(), last.2);
        versions += page.len();
        let extraction = tokio::task::spawn_blocking(move || {
            use rayon::prelude::*;
            let started = Instant::now();
            let rows: Vec<(String, OwnerRows)> = page
                .into_par_iter()
                .map(|(text_uid, num_key, date_debut, texte)| {
                    let rows = owner_rows(
                        &texte,
                        &text_uid,
                        Some(num_key),
                        Some(date_debut),
                        &ctx.link,
                        &ctx.vocab,
                        &ctx.chrono,
                        declared,
                    );
                    (text_uid, rows)
                })
                .collect();
            (rows, started.elapsed())
        });
        let reading = async {
            let started = Instant::now();
            let next = repo
                .legal_article_versions_page((&after.0, &after.1, after.2), PAGE)
                .await;
            next.map(|next| (next, started.elapsed()))
        };
        let (extracted, next) = tokio::join!(extraction, reading);
        let (extracted, took) = extracted.map_err(|e| anyhow!("join extract articles: {e}"))?;
        extract += took;
        let (next, took) = next?;
        read += took;

        let mut done = Vec::new();
        for (text_uid, rows) in extracted {
            match &mut current {
                Some((uid, acc)) if *uid == text_uid => {
                    acc.cases.extend(rows.cases);
                    acc.cites.extend(rows.cites);
                }
                _ => done.extend(current.replace((text_uid, rows))),
            }
        }
        texts += done.len();
        if !done.is_empty() && to_writer.send(done).await.is_err() {
            break;
        }
        if versions % 100_000 < PAGE as usize {
            tracing::info!(versions, texts, "extract_text_refs running");
        }
        page = next;
    }
    if let Some(last) = current.take() {
        texts += 1;
        let _ = to_writer.send(vec![last]).await;
    }
    drop(to_writer);
    let (spans, write) = writer
        .await
        .map_err(|e| anyhow!("join text citations writer: {e}"))??;

    let resolved = repo
        .resolve_pending_text_case_citations()
        .await
        .map_err(|e| anyhow!("resolve_pending_text_case_citations: {e}"))?;

    tracing::info!(
        versions,
        texts,
        case_spans = spans.0,
        cite_spans = spans.1,
        resolved,
        read_s = read.as_secs(),
        extract_s = extract.as_secs(),
        write_s = write.as_secs(),
        "extract_text_refs"
    );
    Ok(())
}

/// Commits each batch of whole texts it receives in one transaction, while the
/// reader goes on; returns the case and cite spans written and the time spent.
async fn write_texts(
    conn: Connection,
    mut batches: mpsc::Receiver<Vec<(String, OwnerRows)>>,
) -> Result<((usize, usize), Duration)> {
    let repo = DecisionRepository::new(&conn);
    let mut spans = (0usize, 0usize);
    let mut busy = Duration::ZERO;
    while let Some(batch) = batches.recv().await {
        let started = Instant::now();
        let texts: Vec<&str> = batch.iter().map(|(uid, _)| uid.as_str()).collect();
        let cases: Vec<_> = batch
            .iter()
            .flat_map(|(uid, rows)| rows.cases.iter().map(move |r| (uid.as_str(), r)))
            .collect();
        let cites: Vec<_> = batch
            .iter()
            .flat_map(|(uid, rows)| rows.cites.iter().map(move |r| (uid.as_str(), r)))
            .collect();
        repo.replace_texts_citations(&texts, &cases, &cites)
            .await
            .map_err(|e| anyhow!("replace_texts_citations from {}: {e}", texts[0]))?;
        spans.0 += cases.len();
        spans.1 += cites.len();
        busy += started.elapsed();
    }
    Ok((spans, busy))
}
