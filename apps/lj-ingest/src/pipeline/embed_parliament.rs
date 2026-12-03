//! Cuts and embeds the parliamentary passages with a text and no vector.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::stream::{self, StreamExt};
use rayon::prelude::*;

use lj_chunk::{norm_embedded, norm_passages, reaches_context, Chunk, EMBED_CONTEXT_TOKENS};
use lj_llm::backend::{cut_dims, AnyEmbedder, Embedder, NORM_EMBEDDING_DIM};
use lj_llm::openai_http::NORM_PASSAGE_PRIORITY;
use lj_norm::parliament::{full_title, Named};
use lj_store::repository::{
    DecisionRepository, ParliamentQueued, ParliamentVectorInput, ParliamentVectorWrite,
};

use super::embed::{build_embedder, build_local_strict, get_tokenizer};
use super::embed_norms::{runs, IN_FLIGHT, REQUEST_BYTES};
use crate::config::Settings;

/// Passages a batch cuts and writes at most.
const BATCH: usize = 128;
/// Text bytes a batch carries at most, a passage weighing 20,000 at most.
const BATCH_BYTES: usize = 384 * 1024;

/// Embeds the queue, a transaction per batch; `stock` on the local hosts alone.
pub async fn embed_parliament(
    limit: Option<usize>,
    stock: bool,
    stop_after: Option<Duration>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let embedder = if stock {
        build_local_strict(&settings).await?
    } else {
        build_embedder(&settings).await?
    }
    .with_passage_priority(NORM_PASSAGE_PRIORITY);
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let reader = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    for c in [&conn, &reader] {
        c.batch_execute("SET statement_timeout = 0")
            .await
            .map_err(|e| anyhow!("set statement_timeout: {e}"))?;
    }
    let repo = DecisionRepository::new(&conn);
    let reader = DecisionRepository::new(&reader);

    let mut queue = repo.parliament_embed_queue().await?;
    queue.truncate(limit.unwrap_or(usize::MAX));
    tracing::info!(queued = queue.len(), "embed-parliament: start");

    let stop_at = stop_after.map(|after| Instant::now() + after);
    let batches: Vec<Vec<i64>> = runs(&queue, |q: &ParliamentQueued| q.bytes, BATCH, BATCH_BYTES)
        .into_iter()
        .map(|b| b.iter().map(|q| q.passage_id).collect())
        .collect();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let (conn, queue, embedder, reader) = (&conn, &queue, &embedder, &reader);
    let produce = async move {
        let mut batches = stream::iter(&batches)
            .take_while(|_| std::future::ready(stop_at.is_none_or(|at| Instant::now() < at)))
            .map(|ids| embed_batch(reader, embedder, ids))
            .buffer_unordered(IN_FLIGHT * embedder.width());
        while let Some(batch) = batches.next().await {
            if tx.send(batch).await.is_err() {
                break;
            }
        }
    };
    let write = async move {
        let (mut visited, mut pieces, mut tables) = (0usize, 0u64, 0usize);
        let started = Instant::now();
        while let Some(batch) = rx.recv().await {
            let (count, writes, left_out) = batch?;
            visited += count;
            tables += left_out;
            if writes.is_empty() {
                continue;
            }
            conn.batch_execute("BEGIN").await?;
            match repo.replace_parliament_vectors(&writes).await {
                Ok(n) => {
                    conn.batch_execute("COMMIT").await?;
                    pieces += n;
                }
                Err(e) => {
                    let _ = conn.batch_execute("ROLLBACK").await;
                    return Err(anyhow!("embed-parliament write: {e}"));
                }
            }
            let rate = visited as f64 / started.elapsed().as_secs_f64().max(1.0);
            tracing::info!(visited, pieces, rate, "embed-parliament progress");
        }
        tracing::warn!(
            visited,
            pieces,
            tables,
            left = queue.len() - visited,
            "embed-parliament"
        );
        Ok(())
    };
    let ((), written) = tokio::join!(produce, write);
    written
}

/// One batch: the passages visited, their vectors, and the pieces of tables of data left out.
async fn embed_batch(
    repo: &DecisionRepository<'_>,
    embedder: &AnyEmbedder,
    ids: &[i64],
) -> Result<(usize, Vec<ParliamentVectorWrite>, usize)> {
    let inputs = repo.parliament_embed_inputs(ids).await?;
    let cuts = tokio::task::spawn_blocking(move || cut(inputs))
        .await
        .map_err(|e| anyhow!("embed-parliament cut: {e}"))??;
    let tables = cuts.iter().map(|(_, _, t)| t).sum();
    let texts: Vec<String> = cuts
        .iter()
        .flat_map(|(_, chunks, _)| chunks.iter().map(Chunk::embedding_text))
        .collect();
    let mut vectors = Vec::with_capacity(texts.len());
    for part in runs(&texts, String::len, usize::MAX, REQUEST_BYTES) {
        let part = embedder
            .embed_passages(part)
            .await
            .map_err(|e| anyhow!("embed_passages: {e}"))?;
        vectors.extend(
            part.outer_iter()
                .map(|v| cut_dims(&v.to_vec(), NORM_EMBEDDING_DIM)),
        );
    }
    let mut rows = vectors.into_iter();
    let writes = cuts
        .into_iter()
        .map(|(passage_id, chunks, _)| ParliamentVectorWrite {
            passage_id,
            embeddings: rows.by_ref().take(chunks.len()).collect(),
        })
        .collect();
    Ok((ids.len(), writes, tables))
}

/// Each passage cut as a norm's article under its document's title and its heading, the pieces
/// [`norm_embedded`] embeds kept and those it leaves out counted.
fn cut(inputs: Vec<ParliamentVectorInput>) -> Result<Vec<(i64, Vec<Chunk>, usize)>> {
    inputs
        .into_par_iter()
        .map(|p| {
            let title = full_title(&Named {
                chamber: &p.chamber,
                kind: &p.kind,
                number: p.number.as_deref(),
                session: p.session.as_deref(),
                legislature: p.legislature,
                title: p.title.as_deref(),
                dossier: p.dossier_title.as_deref(),
            });
            let heading = p.heading.as_deref().unwrap_or_default();
            let pieces = |tokenizer| {
                norm_passages(&title, heading, "", &p.text, tokenizer)
                    .map_err(|e| anyhow!("norm_passages {}: {e}", p.passage_id))
            };
            let mut chunks = pieces(None)?;
            // A token holds a byte at least, and the tokenizer adds two at most.
            let long = chunks
                .iter()
                .any(|c| c.prefix.len() + c.body.len() + 2 >= EMBED_CONTEXT_TOKENS);
            if long && reaches_context(std::slice::from_ref(&chunks), get_tokenizer())? {
                chunks = pieces(Some(get_tokenizer()))?;
            }
            let cut = chunks.len();
            let chunks = norm_embedded(chunks);
            let left_out = cut - chunks.len();
            Ok((p.passage_id, chunks, left_out))
        })
        .collect()
}
