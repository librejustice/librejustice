//! Cuts and embeds the JORF issues whose acts changed since their passages were cut.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::stream::{self, StreamExt};
use serde_json::Value;

use lj_chunk::{
    acts_passages, reaches_context, ActsPassage, DEFAULT_CHUNK_TOKENS, EMBED_CONTEXT_TOKENS,
};
use lj_llm::backend::{AnyEmbedder, Embedder};
use lj_llm::openai_http::NORM_PASSAGE_PRIORITY;
use lj_store::repository::{
    DecisionRepository, IssueToEmbed, PublicationAct, PublicationPassage, PublicationPassageWrite,
};

use super::embed::{build_embedder, build_local_strict, get_tokenizer};
use super::publication_text::act_text;
use crate::config::Settings;

/// Passages a request carries: about 260,000 tokens at most.
const REQUEST_PASSAGES: usize = 32;
/// Issues in flight per embedding host.
const IN_FLIGHT: usize = 2;

/// Embeds the queue of [`DecisionRepository::publication_embed_queue`], one transaction per
/// issue, `limit` bounding the issues visited. `stock` embeds on the local hosts alone. Past
/// `stop_after`, counted from the start with the queue's read, no issue is started and the run
/// ends with success.
pub async fn embed_publications(
    limit: Option<usize>,
    stock: bool,
    stop_after: Option<Duration>,
) -> Result<()> {
    let stop_at = stop_after.map(|after| Instant::now() + after);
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

    let mut queue = repo.publication_embed_queue().await?;
    queue.truncate(limit.unwrap_or(usize::MAX));
    tracing::info!(queued = queue.len(), "embed-publications: start");

    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let (conn, queue, embedder, reader) = (&conn, &queue, &embedder, &reader);
    let produce = async move {
        let mut issues = stream::iter(queue.iter())
            .take_while(|_| std::future::ready(stop_at.is_none_or(|at| Instant::now() < at)))
            .map(|issue| embed_issue(reader, embedder, issue))
            .buffered(IN_FLIGHT * embedder.width());
        while let Some(issue) = issues.next().await {
            if tx.send(issue).await.is_err() {
                break;
            }
        }
    };
    let write = async move {
        let (mut visited, mut passages) = (0usize, 0u64);
        while let Some(issue) = rx.recv().await {
            let issue = issue?;
            visited += 1;
            conn.batch_execute("BEGIN").await?;
            match repo.replace_publication_passages(&issue).await {
                Ok(n) => {
                    conn.batch_execute("COMMIT").await?;
                    passages += n;
                }
                Err(e) => {
                    let _ = conn.batch_execute("ROLLBACK").await;
                    return Err(anyhow!("embed-publications write: {e}"));
                }
            }
            if visited % 100 == 0 {
                tracing::info!(visited, passages, "embed-publications progress");
            }
        }
        tracing::warn!(
            visited,
            passages,
            left = queue.len() - visited,
            "embed-publications"
        );
        Ok(())
    };
    let ((), written) = tokio::join!(produce, write);
    written
}

async fn embed_issue(
    repo: &DecisionRepository<'_>,
    embedder: &AnyEmbedder,
    issue: &IssueToEmbed,
) -> Result<PublicationPassageWrite> {
    let read = repo.publication_embed_input(issue).await?;
    let version = read.version;
    let passages =
        tokio::task::spawn_blocking(move || issue_passages(&read.title, &read.toc, &read.acts))
            .await
            .map_err(|e| anyhow!("embed-publications cut: {e}"))??;
    let mut vectors = Vec::with_capacity(passages.len());
    for batch in passages.chunks(REQUEST_PASSAGES) {
        let texts: Vec<String> = batch
            .iter()
            .map(|(p, _)| p.chunk.embedding_text())
            .collect();
        let embedded = embedder
            .embed_passages(&texts)
            .await
            .map_err(|e| anyhow!("embed_passages {}: {e}", issue.issue_uid))?;
        vectors.extend(embedded.outer_iter().map(|v| v.to_vec()));
    }
    Ok(PublicationPassageWrite {
        issue: issue.clone(),
        version,
        passages: passages
            .into_iter()
            .zip(vectors)
            .map(|((p, uids), embedding)| PublicationPassage {
                acts: p
                    .spans
                    .iter()
                    .map(|(i, start, end)| (uids[*i].clone(), *start, *end))
                    .collect(),
                embedding,
            })
            .collect(),
    })
}

/// The passages of an issue, each with the uids of the acts its spans index: its acts grouped
/// under their headings, a protected act left out.
fn issue_passages(
    title: &str,
    toc: &Value,
    acts: &[PublicationAct],
) -> Result<Vec<(ActsPassage, Vec<String>)>> {
    let kept: Vec<&PublicationAct> = acts
        .iter()
        .filter(|a| !lj_norm::individual::is_protected_act(&a.title))
        .collect();
    let uids: Vec<&str> = kept.iter().map(|a| a.text_uid.as_str()).collect();
    let mut out = Vec::new();
    for (headings, members) in toc_groups(toc, &uids) {
        let (uids, texts): (Vec<String>, Vec<String>) = members
            .iter()
            .filter_map(|uid| kept.iter().find(|a| a.text_uid == *uid))
            .map(|a| (a.text_uid.clone(), act_text(a)))
            .filter(|(_, text)| !text.is_empty())
            .unzip();
        if texts.is_empty() {
            continue;
        }
        let header = std::iter::once(title.trim())
            .chain(headings.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let cut = |tokenizer| acts_passages(&header, &texts, DEFAULT_CHUNK_TOKENS, tokenizer);
        let mut passages = cut(None)?;
        let chunks: Vec<_> = passages.iter().map(|p| p.chunk.clone()).collect();
        // A token holds a byte at least, and the tokenizer adds two at most.
        let long = chunks
            .iter()
            .any(|c| c.prefix.len() + c.body.len() + 2 >= EMBED_CONTEXT_TOKENS);
        if long && reaches_context(&[chunks], get_tokenizer())? {
            passages = cut(Some(get_tokenizer()))?;
        }
        out.extend(passages.into_iter().map(|p| (p, uids.clone())));
    }
    Ok(out)
}

/// The issue's acts grouped under the headings of `toc` in printed order, each group the path
/// of its headings and the acts printed under its last one; the acts of `acts` the table does
/// not place come last, under none.
fn toc_groups(toc: &Value, acts: &[&str]) -> Vec<(Vec<String>, Vec<String>)> {
    fn walk(items: &Value, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Vec<String>)>) {
        let mut run: Vec<String> = Vec::new();
        for item in items.as_array().into_iter().flatten() {
            if let Some(uid) = item["text"].as_str() {
                run.push(uid.to_string());
                continue;
            }
            if !run.is_empty() {
                out.push((path.clone(), std::mem::take(&mut run)));
            }
            let heading = item["heading"].as_str().map(str::trim).unwrap_or("");
            if !heading.is_empty() {
                path.push(heading.to_string());
            }
            walk(&item["items"], path, out);
            if !heading.is_empty() {
                path.pop();
            }
        }
        if !run.is_empty() {
            out.push((path.clone(), run));
        }
    }
    let mut out = Vec::new();
    walk(toc, &mut Vec::new(), &mut out);
    for (_, run) in &mut out {
        run.retain(|uid| acts.contains(&uid.as_str()));
    }
    out.retain(|(_, run)| !run.is_empty());
    let placed: Vec<&String> = out.iter().flat_map(|(_, run)| run).collect();
    let rest: Vec<String> = acts
        .iter()
        .filter(|uid| !placed.iter().any(|p| p == uid))
        .map(|uid| uid.to_string())
        .collect();
    if !rest.is_empty() {
        out.push((Vec::new(), rest));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_acts_group_under_their_last_heading_and_the_unplaced_come_last() {
        let toc = json!([
            {"heading": "Décrets", "level": 1, "items": [
                {"text": "T1", "title": "a"},
                {"heading": "Ministère", "level": 2, "items": [{"text": "T2", "title": "b"}, {"text": "T3", "title": "c"}]},
                {"text": "T4", "title": "d"}
            ]}
        ]);
        let groups = toc_groups(&toc, &["T1", "T2", "T4", "T5"]);
        let decrets = vec!["Décrets".to_string()];
        assert_eq!(
            groups,
            vec![
                (decrets.clone(), vec!["T1".to_string()]),
                (
                    vec!["Décrets".to_string(), "Ministère".to_string()],
                    vec!["T2".to_string()]
                ),
                (decrets, vec!["T4".to_string()]),
                (Vec::new(), vec!["T5".to_string()]),
            ]
        );
    }
}
