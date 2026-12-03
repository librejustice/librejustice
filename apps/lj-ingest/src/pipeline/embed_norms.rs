//! Cuts and embeds the article versions the norms search reads whose passages are missing or were cut from another version of their text.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::stream::{self, StreamExt};
use rayon::prelude::*;

use lj_chunk::{norm_embedded, norm_passages, reaches_context, Chunk, EMBED_CONTEXT_TOKENS};
use lj_llm::backend::{cut_dims, AnyEmbedder, Embedder, NORM_EMBEDDING_DIM};
use lj_llm::openai_http::NORM_PASSAGE_PRIORITY;
use lj_store::repository::{
    DecisionRepository, NormPassageInput, NormPassageWrite, NormQueued, NormVectors,
};

use super::embed::{build_embedder, build_local_strict, get_tokenizer};
use crate::config::Settings;

/// Article versions a batch cuts and writes at most.
const BATCH: usize = 128;
/// Text bytes a batch carries at most, a longer version alone, so that its passages fit about one
/// request.
const BATCH_BYTES: usize = 384 * 1024;
/// Passage bytes one request carries at most, about 150,000 tokens.
pub(super) const REQUEST_BYTES: usize = 512 * 1024;
/// Batches in flight per host.
pub(super) const IN_FLIGHT: usize = 2;

/// Embeds the queue of [`DecisionRepository::norm_embed_queue`] for `vectors`, one transaction
/// per batch, `limit` bounding the versions visited. `stock` embeds on the local
/// hosts alone; `whole` takes the texts of 4 MiB or more too.
/// Past `stop_after`, no batch is started and the run ends with success.
pub async fn embed_norms(
    limit: Option<usize>,
    stock: bool,
    whole: bool,
    vectors: NormVectors,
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
    for c in [&conn, &reader] {
        c.batch_execute("SET statement_timeout = 0")
            .await
            .map_err(|e| anyhow!("set statement_timeout: {e}"))?;
    }
    let repo = DecisionRepository::new(&conn);
    let reader = DecisionRepository::new(&reader);

    let mut queue = repo.norm_embed_queue(whole, vectors).await?;
    queue.truncate(limit.unwrap_or(usize::MAX));
    tracing::info!(queued = queue.len(), ?vectors, "embed-norms: start");

    let stop_at = stop_after.map(|after| Instant::now() + after);
    let batches: Vec<Vec<i64>> = runs(&queue, |q: &NormQueued| q.bytes, BATCH, BATCH_BYTES)
        .into_iter()
        .map(|b| b.iter().map(|q| q.article_id).collect())
        .collect();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let (conn, queue, embedder, reader) = (&conn, &queue, &embedder, &reader);
    let produce = async move {
        let mut batches = stream::iter(&batches)
            .take_while(|_| std::future::ready(stop_at.is_none_or(|at| Instant::now() < at)))
            .map(|ids| embed_batch(reader, embedder, ids))
            // Written as they come back: a slower host's batch holds none of a faster one's.
            .buffer_unordered(IN_FLIGHT * embedder.width());
        while let Some(batch) = batches.next().await {
            if tx.send(batch).await.is_err() {
                break;
            }
        }
    };
    let write = async move {
        let (mut visited, mut passages, mut blank, mut tables) = (0usize, 0u64, 0usize, 0usize);
        while let Some(batch) = rx.recv().await {
            let batch = batch?;
            visited += batch.visited;
            blank += batch.blank;
            tables += batch.tables;
            if batch.writes.is_empty() {
                continue;
            }
            conn.batch_execute("BEGIN").await?;
            match repo.replace_norm_passages(&batch.writes, vectors).await {
                Ok(n) => {
                    conn.batch_execute("COMMIT").await?;
                    passages += n;
                }
                Err(e) => {
                    let _ = conn.batch_execute("ROLLBACK").await;
                    return Err(anyhow!("embed-norms write: {e}"));
                }
            }
            tracing::info!(visited, passages, "embed-norms progress");
        }
        tracing::warn!(
            visited,
            passages,
            blank,
            tables,
            left = queue.len() - visited,
            "embed-norms"
        );
        Ok(())
    };
    let ((), written) = tokio::join!(produce, write);
    written
}

/// One version's passages, cut, and those left without a vector.
struct Cut {
    input: NormPassageInput,
    chunks: Vec<Chunk>,
    tables: usize,
}

/// One batch of the queue: the versions written, those whose text cuts into no passage, and
/// the passages of tables of data left without a vector.
struct Batch {
    visited: usize,
    writes: Vec<NormPassageWrite>,
    blank: usize,
    tables: usize,
}

async fn embed_batch(
    repo: &DecisionRepository<'_>,
    embedder: &AnyEmbedder,
    ids: &[i64],
) -> Result<Batch> {
    let inputs = repo.norm_embed_inputs(ids).await?;
    let cuts = tokio::task::spawn_blocking(move || cut(inputs))
        .await
        .map_err(|e| anyhow!("embed-norms cut: {e}"))??;
    let found = cuts.len();
    let tables = cuts.iter().map(|c| c.tables).sum();
    let cuts: Vec<Cut> = cuts.into_iter().filter(|c| !c.chunks.is_empty()).collect();
    let blank = found - cuts.len();
    if cuts.is_empty() {
        return Ok(Batch {
            visited: ids.len(),
            writes: Vec::new(),
            blank,
            tables,
        });
    }
    let texts: Vec<String> = cuts
        .iter()
        .flat_map(|c| c.chunks.iter().map(Chunk::embedding_text))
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
        .map(|c| NormPassageWrite {
            article_id: c.input.article_id,
            content_checksum: c.input.content_checksum,
            embeddings: rows.by_ref().take(c.chunks.len()).collect(),
        })
        .collect();
    Ok(Batch {
        visited: ids.len(),
        writes,
        blank,
        tables,
    })
}

/// Cuts each version in char mode, and again in exact BPE one whose passage the
/// char estimate leaves at the host's context or above, and keeps the passages
/// [`norm_embedded`] embeds.
fn cut(inputs: Vec<NormPassageInput>) -> Result<Vec<Cut>> {
    inputs
        .into_par_iter()
        .map(|input| {
            let passages = |tokenizer| {
                norm_passages(
                    &input.title,
                    &input.title_path,
                    &input.num,
                    &input.texte,
                    tokenizer,
                )
                .map_err(|e| anyhow!("norm_passages {}: {e}", input.article_id))
            };
            let mut chunks = passages(None)?;
            // A token holds a byte at least, and the tokenizer adds two at most.
            let long = chunks
                .iter()
                .any(|c| c.prefix.len() + c.body.len() + 2 >= EMBED_CONTEXT_TOKENS);
            if long && reaches_context(std::slice::from_ref(&chunks), get_tokenizer())? {
                chunks = passages(Some(get_tokenizer()))?;
            }
            let cut = chunks.len();
            let chunks = norm_embedded(chunks);
            let tables = cut - chunks.len();
            Ok(Cut {
                input,
                chunks,
                tables,
            })
        })
        .collect()
}

/// `items` in order, in runs of at most `count` items weighing `bytes` at most, a heavier item
/// alone.
pub(super) fn runs<T>(
    items: &[T],
    weight: impl Fn(&T) -> usize,
    count: usize,
    bytes: usize,
) -> Vec<&[T]> {
    let mut parts = Vec::new();
    let (mut start, mut held) = (0, 0);
    for (i, item) in items.iter().enumerate() {
        if i > start && (i - start == count || held + weight(item) > bytes) {
            parts.push(&items[start..i]);
            (start, held) = (i, 0);
        }
        held += weight(item);
    }
    if start < items.len() {
        parts.push(&items[start..]);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_keep_the_order_under_the_count_and_the_byte_budget() {
        let weights = [100, 900, 1, 2_000, 5, 6, 7, 8];
        let parts = runs(&weights, |&w| w, 3, 1_000);
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [2, 1, 1, 3, 1]
        );
        assert_eq!(parts.concat(), weights);
        assert!(runs(&[] as &[usize], |&w| w, 3, 1_000).is_empty());
    }
}
