//! LLM reranker: listwise self-consistent scoring over each decision's header and
//! summary. The top 50 go through three passes (seeds 0, 1, 2), each cut into
//! stratified batches of about ten documents scored 0-100 in one call, fused by the
//! mean of a document's scores.
//!
//! A score belongs to the (query, document) pair: a pass scores only the documents
//! short of their count, and a short batch is filled with anchors already scored.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use opentelemetry::KeyValue;
use tokio::time::Instant;

use regex::Regex;
use tracing::instrument;

use crate::error::ApiError;
use crate::rerank_pool::Grant;

/// Rerank depth: the number of documents reordered. The caller slices
/// `ranked[:RERANK_K]`.
pub const RERANK_K: usize = 50;
/// Scores aimed at per document before fusion, one a pass.
///
/// Without a deadline, a second pass buys nothing over one and a third lifts the
/// ranking significantly.
pub const TARGET_SCORES: usize = 3;
/// Documents per listwise call.
const BATCH_SIZE: usize = 10;
/// Hedged request: past this, a second call leaves without cancelling the first,
/// and the first answer back wins. Set only when `deadline` is.
///
/// Above the p90 of the call latency: lower, the single hedge of
/// [`HEDGES_PER_PASS`] would leave on most calls and none on the real straggler.
const HEDGE_AFTER: Duration = Duration::from_millis(1500);

/// Hedges allowed per pass.
const HEDGES_PER_PASS: usize = 1;

/// End-to-end latency deadline of the rerank on the live path, passed as
/// `deadline` by [`crate::search`]. Past it, the calls not back are dropped and
/// the fusion runs on what arrived ([`fuse_scores`]).
///
/// Covers the model's whole latency distribution: a shorter cut falls in its
/// normal regime and degrades the ranking.
pub const RERANK_BUDGET: Duration = Duration::from_secs(3);

/// Same deadline for an MCP caller, whose assistant turn already costs seconds:
/// a burst of searches slows the model, and the live deadline would then serve
/// the retrieval order rather than the ranking.
pub const RERANK_BUDGET_MCP: Duration = Duration::from_secs(5);

/// Model the prompt below was written and measured against. Moving one without
/// the other measures something else, so the pair is held here.
pub const RERANK_MODEL: &str = "mistral-small-2603";

/// Listwise scoring system prompt.
const LISTWISE_SCORE_SYS: &str = concat!(
    "Tu es juriste. Pour chaque décision listée, donne un score de ",
    "pertinence 0-100 par rapport à la requête. ",
    "Barème :\n",
    "- 90 : pile-sujet, exactement ce que cherche le juriste\n",
    "- 70 : voisinage strict (même question, variante mineure)\n",
    "- 50 : adjacent, utile mais à côté\n",
    "- 30 : tangentiellement lié\n",
    "- 10 : hors sujet / faux ami (homonymie, autre branche du droit)\n\n",
    "Réponds STRICTEMENT au format :\n1: <score>\n2: <score>\n...\n",
    "Pas d'explication, pas de markdown."
);

/// What the reranker reads of a decision.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RerankDoc {
    pub decision_id: i64,
    /// The lines the summary was written under: `[Décision]`, `[Nom d'usage]`, the
    /// decision's classification.
    pub header: String,
    pub summary: String,
    /// Codepoint bounds of the summary's body, between its opening and its outcome.
    pub body: Option<std::ops::Range<usize>>,
}

/// How much of a summary the reranker reads.
#[derive(Debug, Clone, Copy)]
pub struct InputForm {
    /// Characters of summary read, at most.
    pub clip: usize,
    /// Whether the model's opening sentence is read, or the summary from its body on.
    pub opening: bool,
}

/// The form the live path sends.
pub const INPUT: InputForm = InputForm {
    clip: 2_000,
    opening: true,
};

impl RerankDoc {
    pub fn item(&self, form: InputForm) -> RerankItem {
        let from = match (form.opening, &self.body) {
            (false, Some(body)) => self
                .summary
                .char_indices()
                .nth(body.start)
                .map_or(self.summary.len(), |(i, _)| i),
            _ => 0,
        };
        RerankItem {
            decision_id: self.decision_id,
            head: self.header.clone(),
            body: clip(self.summary[from..].trim_start(), form.clip).to_string(),
        }
    }
}

/// The first `max` characters of `text`, ending on the last sentence they close
/// past half of them, else on the last space.
pub fn clip(text: &str, max: usize) -> &str {
    let Some((cut, _)) = text.char_indices().nth(max) else {
        return text;
    };
    let head = &text[..cut];
    let half = head.char_indices().nth(max / 2).map_or(0, |(i, _)| i);
    let end = match head
        .rmatch_indices(['\n', '.'])
        .map(|(i, _)| i)
        .take_while(|&i| i >= half)
        .find(|&i| ends_sentence(&text[i..]))
    {
        Some(i) => i + 1,
        None => head.rfind(char::is_whitespace).unwrap_or(cut),
    };
    head[..end].trim_end()
}

/// Whether the stop opening `rest` closes a sentence: a line break, or a full stop
/// before a space and a capital, which « article L. 223-23 » is not.
fn ends_sentence(rest: &str) -> bool {
    let mut chars = rest.chars();
    if chars.next() == Some('\n') {
        return true;
    }
    match chars.next() {
        None => true,
        Some(c) if c.is_whitespace() => chars.next().is_none_or(char::is_uppercase),
        Some(_) => false,
    }
}

/// A document as one listwise call shows it: its head line, then its body.
#[derive(Debug, Clone)]
pub struct RerankItem {
    pub decision_id: i64,
    pub head: String,
    pub body: String,
}

/// Parses `1: <score>\n2: <score>...` into `k` scores, `None` when not exactly `k`.
fn parse_listwise_scores(content: &str, k: usize) -> Option<Vec<f64>> {
    let re = Regex::new(r"^\s*(\d+)\s*[:.\-]\s*(\d+(?:\.\d+)?)").expect("valid static regex");
    let mut scores: HashMap<usize, f64> = HashMap::new();
    for line in content.lines() {
        let line = line.trim();
        if let Some(m) = re.captures(line) {
            let idx: usize = m[1].parse().ok()?;
            let val: f64 = m[2].parse().ok()?;
            if (1..=k).contains(&idx) {
                scores.insert(idx, val);
            }
        }
    }
    if scores.len() != k {
        return None;
    }
    Some((1..=k).map(|i| scores[&i]).collect())
}

fn build_listwise_prompt(query: &str, items: &[RerankItem]) -> String {
    let mut lines: Vec<String> = vec![
        format!("Requête : {query}"),
        String::new(),
        "Décisions :".to_string(),
    ];
    for (i, item) in items.iter().enumerate() {
        lines.push(format!("\n[{}] {}", i + 1, item.head));
        lines.push(item.body.clone());
    }
    lines.join("\n")
}

/// One listwise call over `batch`, `{decision_id: score}`. An answer that does not
/// parse scores the batch by its reversed input order.
#[instrument(skip(grant, batch), fields(n = batch.len()))]
async fn listwise_score_batch(
    grant: &Grant,
    query: &str,
    batch: &[RerankItem],
) -> Result<HashMap<i64, f64>, ApiError> {
    let prompt = build_listwise_prompt(query, batch);
    let content = grant.call(LISTWISE_SCORE_SYS, &prompt).await?;
    match parse_listwise_scores(&content, batch.len()) {
        None => {
            tracing::warn!(
                n = batch.len(),
                "listwise scoring parse fail, falling back to the input order"
            );
            Ok(batch
                .iter()
                .enumerate()
                .map(|(i, it)| (it.decision_id, (batch.len() - i) as f64))
                .collect())
        }
        Some(scores) => Ok(batch
            .iter()
            .zip(scores)
            .map(|(it, s)| (it.decision_id, s))
            .collect()),
    }
}

/// A pass's scores, with the coverage that produced them.
struct PassScores {
    scores: HashMap<i64, f64>,
    batches_ok: usize,
    batches_total: usize,
    /// Hedges fired on this pass, [`HEDGES_PER_PASS`] at most.
    hedges_fired: usize,
    /// Hedges that beat the call they doubled.
    hedges_won: usize,
}

/// A document's scores for a given query, oldest first.
#[derive(Clone, Debug)]
pub struct DocScores {
    /// [`TARGET_SCORES`] at most: past that, the oldest leaves.
    pub scores: Vec<f64>,
    /// Round the last score was set at. Orders the choice of anchors.
    pub stamped: Instant,
}

impl DocScores {
    /// Pours `fresh` into the existing scores and keeps the last [`TARGET_SCORES`].
    /// The window rule's single point.
    pub fn merged(existing: Option<DocScores>, fresh: &[f64], at: Instant) -> DocScores {
        let mut scores = existing.map(|d| d.scores).unwrap_or_default();
        scores.extend_from_slice(fresh);
        if scores.len() > TARGET_SCORES {
            scores.drain(..scores.len() - TARGET_SCORES);
        }
        DocScores {
            scores,
            stamped: at,
        }
    }
}

/// Documents to score at pass `pass`: those whose cached count is still under
/// [`TARGET_SCORES`] at that rank.
fn pass_pool<'a>(
    items: &'a [RerankItem],
    cached: &HashMap<i64, DocScores>,
    pass: usize,
) -> Vec<&'a RerankItem> {
    items
        .iter()
        .filter(|it| {
            let have = cached.get(&it.decision_id).map_or(0, |d| d.scores.len());
            have + pass < TARGET_SCORES
        })
        .collect()
}

/// Shuffles `pool` (deterministic seed), stratifies it into vertical slices of
/// about [`BATCH_SIZE`] documents, and fills each short batch with `anchors`, given
/// oldest first.
fn build_batches(pool: &[&RerankItem], anchors: &[&RerankItem], seed: u64) -> Vec<Vec<RerankItem>> {
    if pool.is_empty() {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..pool.len()).collect();
    shuffle_deterministic(&mut order, seed);
    let shuffled: Vec<&RerankItem> = order.iter().map(|&i| pool[i]).collect();

    let n_batches = shuffled.len().div_ceil(BATCH_SIZE);
    let mut batches = Vec::with_capacity(n_batches);
    let mut cursor = 0usize;
    for j in 0..n_batches {
        let mut members: Vec<&RerankItem> = shuffled
            .iter()
            .skip(j)
            .step_by(n_batches)
            .copied()
            .collect();
        let missing = BATCH_SIZE.saturating_sub(members.len()).min(anchors.len());
        for _ in 0..missing {
            members.push(anchors[cursor % anchors.len()]);
            cursor += 1;
        }
        if missing > 0 {
            let mut positions: Vec<usize> = (0..members.len()).collect();
            shuffle_deterministic(&mut positions, seed.wrapping_add(j as u64 + 1));
            members = positions.into_iter().map(|i| members[i]).collect();
        }
        batches.push(members.into_iter().cloned().collect());
    }
    batches
}

/// The calls a rerank will make, pass by pass, laid out before any leaves so that
/// the account is chosen on what they cost.
pub struct Shortlist {
    items: Vec<RerankItem>,
    /// `(seed, batches)` of each pass with documents to score.
    passes: Vec<(u64, Vec<Vec<RerankItem>>)>,
}

impl Shortlist {
    /// The first [`RERANK_K`] of `items`, each scored until it holds
    /// [`TARGET_SCORES`] with `cached`. Fewer than three documents make no call.
    pub fn new(items: Vec<RerankItem>, cached: &HashMap<i64, DocScores>) -> Shortlist {
        let items: Vec<RerankItem> = items.into_iter().take(RERANK_K).collect();
        let mut passes = Vec::new();
        if items.len() >= 3 {
            for pass in 0..TARGET_SCORES {
                let pool = pass_pool(&items, cached, pass);
                if pool.is_empty() {
                    continue;
                }
                let needy: std::collections::HashSet<i64> =
                    pool.iter().map(|it| it.decision_id).collect();
                let mut anchors: Vec<&RerankItem> = items
                    .iter()
                    .filter(|it| !needy.contains(&it.decision_id))
                    .collect();
                anchors.sort_by_key(|it| cached.get(&it.decision_id).map(|d| d.stamped));
                passes.push((pass as u64, build_batches(&pool, &anchors, pass as u64)));
            }
        }
        Shortlist { items, passes }
    }

    /// The first `n` passes alone: from an empty cache, `n` scores a document.
    pub fn first_passes(mut self, n: usize) -> Shortlist {
        self.passes.truncate(n);
        self
    }

    pub fn calls(&self) -> usize {
        self.passes.iter().map(|(_, batches)| batches.len()).sum()
    }

    /// Bytes of prompt the calls send in all.
    pub fn prompt_bytes(&self, query: &str) -> usize {
        self.passes
            .iter()
            .flat_map(|(_, batches)| batches)
            .map(|batch| LISTWISE_SCORE_SYS.len() + build_listwise_prompt(query, batch).len())
            .sum()
    }
}

/// Why a batch gave back no scores. `Deadline` is the expected regime under load,
/// `Upstream` a reranker failure: two distinct log lines.
enum BatchLost {
    Deadline,
    Upstream(ApiError),
}

/// Scores a pass's batches in parallel: one score per document sent, anchors
/// included. A lost batch (a Mistral failure or `deadline` reached) leaves the
/// count, and the others are kept.
#[instrument(skip(grant, query, batches, sink), fields(n = batches.len()))]
async fn score_pass(
    grant: &Grant,
    query: &str,
    batches: Vec<Vec<RerankItem>>,
    seed: u64,
    deadline: Option<Instant>,
    sink: &ScoreSink,
) -> PassScores {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let hedges = AtomicUsize::new(HEDGES_PER_PASS);
    let hedges_won = AtomicUsize::new(0);
    let (hedges, hedges_won) = (&hedges, &hedges_won);
    let handles = batches.into_iter().map(|b| async move {
        let scored = async {
            let primary = listwise_score_batch(grant, query, &b);
            let Some(hedge_after) = deadline.map(|_| HEDGE_AFTER) else {
                return primary.await;
            };
            tokio::pin!(primary);
            tokio::select! {
                r = &mut primary => r,
                _ = tokio::time::sleep(hedge_after) => {
                    if hedges.fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_err() {
                        return (&mut primary).await;
                    }
                    let bytes = LISTWISE_SCORE_SYS.len() + build_listwise_prompt(query, &b).len();
                    if !grant.try_more(bytes) {
                        hedges.fetch_add(1, Relaxed);
                        return (&mut primary).await;
                    }
                    tracing::debug!(seed, n = b.len(), "rerank batch retried");
                    let hedge = listwise_score_batch(grant, query, &b);
                    tokio::pin!(hedge);
                    tokio::select! {
                        r = &mut primary => r,
                        r = &mut hedge => {
                            hedges_won.fetch_add(1, Relaxed);
                            r
                        }
                    }
                }
            }
        };
        match deadline {
            Some(t) => match tokio::time::timeout_at(t, scored).await {
                Ok(r) => r.map_err(BatchLost::Upstream),
                Err(_) => Err(BatchLost::Deadline),
            },
            None => scored.await.map_err(BatchLost::Upstream),
        }
        .inspect(|m: &HashMap<i64, f64>| sink(m.clone()))
    });
    let results = futures::future::join_all(handles).await;

    let batches_total = results.len();
    let mut batches_ok = 0usize;
    let mut scores: HashMap<i64, f64> = HashMap::new();
    for r in results {
        match r {
            Ok(m) => {
                batches_ok += 1;
                scores.extend(m);
            }
            Err(BatchLost::Deadline) => tracing::warn!(
                seed,
                "rerank batch cut on the latency deadline, merging on the remaining scores"
            ),
            Err(BatchLost::Upstream(err)) => tracing::warn!(
                error = %err,
                seed,
                "rerank batch lost on a reranker error, merging on the remaining scores"
            ),
        }
    }
    PassScores {
        scores,
        batches_ok,
        batches_total,
        hedges_fired: HEDGES_PER_PASS - hedges.load(Relaxed),
        hedges_won: hedges_won.load(Relaxed),
    }
}

/// Fuses the scores of each document into a decreasing relevance order.
///
/// Mean per document over the scores it holds: the scale being absolute (0-100), a
/// document scored twice out of three stays comparable to one scored three times,
/// and scores from different rounds mix.
///
/// A document with no score keeps its retrieval rank, and the scored ones reorder
/// around it. `Err` only if no document has a score.
///
/// Stable sort from the input order: on equal means, the RRF order decides.
pub fn fuse_scores(ids: &[i64], scores: &HashMap<i64, Vec<f64>>) -> Result<Vec<i64>, ApiError> {
    let noted = |d: &i64| scores.get(d).is_some_and(|v| !v.is_empty());

    let means: HashMap<i64, f64> = ids
        .iter()
        .filter(|d| noted(d))
        .map(|d| {
            let v = &scores[d];
            (*d, v.iter().sum::<f64>() / v.len() as f64)
        })
        .collect();
    if means.is_empty() {
        return Err(ApiError::Internal(format!(
            "rerank: none of the {} documents has a score",
            ids.len()
        )));
    }

    let mut ranked: Vec<i64> = ids.iter().copied().filter(noted).collect();
    ranked.sort_by(|a, b| {
        means[b]
            .partial_cmp(&means[a])
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut next = ranked.into_iter();
    Ok(ids
        .iter()
        .map(|d| {
            if noted(d) {
                next.next().expect("one scored per scored slot")
            } else {
                *d
            }
        })
        .collect())
}

/// Fused order on the cached scores alone, if **every** one of `ids` holds its
/// [`TARGET_SCORES`]. `None` as soon as one call is still due.
pub fn cached_order(ids: &[i64], cached: &HashMap<i64, DocScores>) -> Option<Vec<i64>> {
    let full = |d: &i64| {
        cached
            .get(d)
            .is_some_and(|s| s.scores.len() >= TARGET_SCORES)
    };
    if ids.len() < 3 || !ids.iter().all(full) {
        return None;
    }
    let scores = cached
        .iter()
        .map(|(did, d)| (*did, d.scores.clone()))
        .collect();
    fuse_scores(ids, &scores).ok()
}

/// Score sink: takes a batch's scores as soon as it is back, without waiting for its
/// siblings or the end of the rerank. Called from the batch futures, so
/// `Send + Sync`, and non-blocking.
pub type ScoreSink = Arc<dyn Fn(HashMap<i64, f64>) + Send + Sync>;

/// A sink that drops everything.
pub fn discard_scores() -> ScoreSink {
    Arc::new(|_| {})
}

/// Reranks a [`Shortlist`] on the account `grant` holds, and returns the
/// `decision_id`s in the new order. A shortlist under three documents comes back as
/// it is.
///
/// `cached` holds the scores the shortlist was laid out with. `sink` takes each
/// batch's scores as it comes back, and feeds the caller's cache. `deadline` is end
/// to end, `Some` on the live path ([`RERANK_BUDGET`]): past it, the calls in flight
/// are dropped and the fusion runs on the scores that arrived.
#[instrument(skip(shortlist, grant, cached, sink), fields(
    n = shortlist.items.len(),
    librejustice.rerank.outcome = tracing::field::Empty,
    librejustice.rerank.batches_ok = tracing::field::Empty,
    librejustice.rerank.batches_total = tracing::field::Empty,
    librejustice.rerank.docs_cached = tracing::field::Empty,
    librejustice.rerank.docs_unscored = tracing::field::Empty,
    librejustice.rerank.hedges_fired = tracing::field::Empty,
    librejustice.rerank.hedges_won = tracing::field::Empty,
    librejustice.rerank.lane = tracing::field::Empty,
    librejustice.rerank.tokens = tracing::field::Empty,
))]
pub async fn rerank_shortlist(
    shortlist: Shortlist,
    query: &str,
    grant: &Grant,
    deadline: Option<Instant>,
    cached: &HashMap<i64, DocScores>,
    sink: ScoreSink,
) -> Result<Vec<i64>, ApiError> {
    let Shortlist { items, passes } = shortlist;
    if items.len() < 3 {
        return Ok(items.into_iter().map(|it| it.decision_id).collect());
    }

    let passes = futures::future::join_all(
        passes
            .into_iter()
            .map(|(seed, batches)| score_pass(grant, query, batches, seed, deadline, &sink)),
    )
    .await;

    let batches_ok: usize = passes.iter().map(|s| s.batches_ok).sum();
    let batches_total: usize = passes.iter().map(|s| s.batches_total).sum();
    let hedges_fired: usize = passes.iter().map(|s| s.hedges_fired).sum();
    let hedges_won: usize = passes.iter().map(|s| s.hedges_won).sum();
    let mut fresh: HashMap<i64, Vec<f64>> = HashMap::new();
    for p in passes {
        for (did, s) in p.scores {
            fresh.entry(did).or_default().push(s);
        }
    }

    let mut all: HashMap<i64, Vec<f64>> = cached
        .iter()
        .map(|(did, d)| (*did, d.scores.clone()))
        .collect();
    for (did, s) in &fresh {
        all.entry(*did).or_default().extend(s);
    }
    let docs_cached = items
        .iter()
        .filter(|it| cached.contains_key(&it.decision_id))
        .count();
    let ids: Vec<i64> = items.iter().map(|it| it.decision_id).collect();
    let fused = fuse_scores(&ids, &all);

    let docs_unscored = ids
        .iter()
        .filter(|d| all.get(d).is_none_or(Vec::is_empty))
        .count();
    let outcome = match (&fused, batches_ok == batches_total) {
        (Err(_), _) => "abandon",
        (Ok(_), true) => "complet",
        (Ok(_), false) => "degrade",
    };
    let span = tracing::Span::current();
    span.record("librejustice.rerank.outcome", outcome);
    lj_telemetry::meter()
        .u64_counter("search.rerank.outcome")
        .with_description("Search reranks, by quality of the outcome.")
        .build()
        .add(1, &[KeyValue::new("outcome", outcome)]);
    span.record("librejustice.rerank.batches_ok", batches_ok);
    span.record("librejustice.rerank.batches_total", batches_total);
    span.record("librejustice.rerank.docs_cached", docs_cached);
    span.record("librejustice.rerank.docs_unscored", docs_unscored);
    span.record("librejustice.rerank.hedges_fired", hedges_fired);
    span.record("librejustice.rerank.hedges_won", hedges_won);
    span.record("librejustice.rerank.lane", grant.lane());
    span.record("librejustice.rerank.tokens", grant.billed());

    let order = fused?;
    let query_head: String = query.chars().take(80).collect();
    tracing::info!(query = %query_head, n = items.len(), docs_cached, "rerank");
    Ok(order)
}

/// Deterministic shuffle of `slice` from `seed`: backward Fisher-Yates driven by a
/// SplitMix64 generator.
fn shuffle_deterministic(slice: &mut [usize], seed: u64) {
    let mut state = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let n = slice.len();
    if n <= 1 {
        return;
    }
    for i in (1..n).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        slice.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(ids: &[i64]) -> Vec<RerankItem> {
        ids.iter()
            .map(|&decision_id| RerankItem {
                decision_id,
                head: String::new(),
                body: String::new(),
            })
            .collect()
    }

    fn notes(pairs: &[(i64, &[f64])]) -> HashMap<i64, Vec<f64>> {
        pairs.iter().map(|(id, v)| (*id, v.to_vec())).collect()
    }

    #[test]
    fn fuse_orders_by_mean_across_passes() {
        let s = notes(&[
            (1, &[30.0, 30.0, 30.0]),
            (2, &[90.0, 90.0, 90.0]),
            (3, &[50.0, 50.0, 50.0]),
        ]);
        assert_eq!(fuse_scores(&[1, 2, 3], &s).unwrap(), vec![2, 3, 1]);
    }

    #[test]
    fn fuse_averages_partial_coverage_instead_of_penalising_it() {
        let s = notes(&[(1, &[90.0]), (2, &[50.0, 50.0, 50.0])]);
        assert_eq!(fuse_scores(&[1, 2], &s).unwrap(), vec![1, 2]);
    }

    #[test]
    fn fuse_freezes_an_unscored_document_at_its_retrieval_rank() {
        let s = notes(&[(1, &[50.0]), (2, &[]), (4, &[90.0])]);
        assert_eq!(fuse_scores(&[1, 2, 4], &s).unwrap(), vec![4, 2, 1]);
    }

    #[test]
    fn fuse_keeps_ranking_the_scored_when_most_documents_are_unscored() {
        let s = notes(&[(1, &[10.0]), (2, &[]), (3, &[]), (4, &[90.0])]);
        assert_eq!(fuse_scores(&[1, 2, 3, 4], &s).unwrap(), vec![4, 2, 3, 1]);
    }

    #[test]
    fn fuse_with_every_batch_lost_is_an_error_not_an_empty_ranking() {
        assert!(fuse_scores(&[1, 2], &HashMap::new()).is_err());
        assert!(fuse_scores(&[1, 2], &notes(&[(1, &[]), (2, &[])])).is_err());
    }

    #[test]
    fn fuse_keeps_retrieval_order_on_ties() {
        let s = notes(&[(7, &[50.0]), (3, &[50.0]), (5, &[50.0])]);
        assert_eq!(fuse_scores(&[7, 3, 5], &s).unwrap(), vec![7, 3, 5]);
    }

    /// Cached scores, all stamped at the same round.
    fn cache(pairs: &[(i64, &[f64])]) -> HashMap<i64, DocScores> {
        let now = Instant::now();
        pairs
            .iter()
            .map(|(id, v)| {
                (
                    *id,
                    DocScores {
                        scores: v.to_vec(),
                        stamped: now,
                    },
                )
            })
            .collect()
    }

    fn ids(batch: &[RerankItem]) -> std::collections::HashSet<i64> {
        batch.iter().map(|it| it.decision_id).collect()
    }

    fn pool_ids(items: &[RerankItem], cached: &HashMap<i64, DocScores>, pass: usize) -> Vec<i64> {
        pass_pool(items, cached, pass)
            .iter()
            .map(|it| it.decision_id)
            .collect()
    }

    #[test]
    fn cold_shortlist_is_scored_by_every_pass() {
        let it = items(&(1..=50).collect::<Vec<_>>());
        let empty = HashMap::new();
        for pass in 0..TARGET_SCORES {
            assert_eq!(pool_ids(&it, &empty, pass).len(), 50);
        }
        let shortlist = Shortlist::new(it, &empty);
        assert_eq!(shortlist.calls(), 15);
        assert!(shortlist
            .passes
            .iter()
            .flat_map(|(_, b)| b)
            .all(|b| b.len() == BATCH_SIZE));
    }

    #[test]
    fn a_document_is_in_exactly_as_many_passes_as_notes_it_lacks() {
        let it = items(&[1, 2, 3, 4]);
        let cached = cache(&[(2, &[50.0]), (3, &[50.0, 60.0]), (4, &[50.0, 60.0, 70.0])]);
        for pass in 0..TARGET_SCORES {
            let expected: Vec<i64> = (1..=(TARGET_SCORES - pass) as i64).collect();
            assert_eq!(pool_ids(&it, &cached, pass), expected);
        }
    }

    #[test]
    fn short_batches_are_padded_to_full_size_with_anchors() {
        let all = items(&(1..=23).collect::<Vec<_>>());
        let pool: Vec<&RerankItem> = all[..3].iter().collect();
        let anchors: Vec<&RerankItem> = all[3..].iter().collect();
        let batches = build_batches(&pool, &anchors, 0);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].len(), BATCH_SIZE);
        assert!(ids(&batches[0]).is_superset(&[1, 2, 3].into_iter().collect()));
    }

    #[test]
    fn anchors_are_taken_oldest_first_and_never_twice_in_a_pass() {
        // `build_batches` takes the anchors in the order given, never going back
        // while some are left: two short batches do not see the same neighbours.
        let all = items(&(1..=40).collect::<Vec<_>>());
        let pool: Vec<&RerankItem> = all[..12].iter().collect();
        let anchors: Vec<&RerankItem> = all[12..].iter().collect();
        let batches = build_batches(&pool, &anchors, 0);
        assert_eq!(batches.len(), 2);
        let needy: std::collections::HashSet<i64> = (1..=12).collect();
        let padding: Vec<std::collections::HashSet<i64>> = batches
            .iter()
            .map(|b| ids(b).difference(&needy).copied().collect())
            .collect();
        assert!(padding[0].is_disjoint(&padding[1]));
        let served: std::collections::HashSet<i64> =
            padding[0].union(&padding[1]).copied().collect();
        assert_eq!(served, (13..=20).collect());
    }

    #[test]
    fn a_fully_cached_shortlist_needs_no_call() {
        let it = items(&[1, 2, 3]);
        let full = |v: f64| vec![v; TARGET_SCORES];
        let cached = cache(&[(1, &full(10.0)), (2, &full(90.0)), (3, &full(50.0))]);
        assert_eq!(cached_order(&[1, 2, 3], &cached), Some(vec![2, 3, 1]));
        assert_eq!(Shortlist::new(it.clone(), &cached).calls(), 0);
        let short = full(10.0)[1..].to_vec();
        let partial = cache(&[(1, &short), (2, &full(90.0)), (3, &full(50.0))]);
        assert_eq!(cached_order(&[1, 2, 3], &partial), None);
    }

    #[test]
    fn merged_keeps_the_most_recent_notes() {
        let t0 = Instant::now();
        let first: Vec<f64> = (1..=TARGET_SCORES).map(|i| 10.0 * i as f64).collect();
        let d = DocScores::merged(None, &first, t0);
        assert_eq!(d.scores, first);
        // The extra note evicts the oldest, so a document often taken as an
        // anchor does not weigh more than another.
        let d = DocScores::merged(Some(d), &[99.0], t0);
        assert_eq!(d.scores, [&first[1..], &[99.0][..]].concat());
    }

    #[test]
    fn clip_ends_on_a_sentence_past_half_else_on_a_word() {
        let text = "La cour casse. Le pourvoi soulevait la question de la prescription.";
        assert_eq!(clip(text, 200), text);
        assert_eq!(clip(text, 20), "La cour casse.");
        assert_eq!(clip(text, 30), "La cour casse. Le pourvoi");
        assert_eq!(
            clip(text, 50),
            "La cour casse. Le pourvoi soulevait la question"
        );
        let cite = "Le délai court selon l'article L. 223-23 du code de commerce. Le gérant";
        assert_eq!(
            clip(cite, 45),
            "Le délai court selon l'article L. 223-23 du"
        );
    }

    #[test]
    fn an_item_reads_from_the_body_when_the_opening_is_left_out() {
        let doc = RerankDoc {
            decision_id: 1,
            header: "[Décision] Cour de cassation".into(),
            summary: "Ouverture. Corps de la règle. Issue.".into(),
            body: Some(11..29),
        };
        let with = doc.item(InputForm {
            clip: 100,
            opening: true,
        });
        assert_eq!(with.body, "Ouverture. Corps de la règle. Issue.");
        let without = doc.item(InputForm {
            clip: 100,
            opening: false,
        });
        assert_eq!(without.body, "Corps de la règle. Issue.");
        assert_eq!(without.head, "[Décision] Cour de cassation");
    }

    #[test]
    fn parse_ok_colon() {
        let content = "1: 90\n2: 30\n3: 70";
        let scores = parse_listwise_scores(content, 3).unwrap();
        assert_eq!(scores, vec![90.0, 30.0, 70.0]);
    }

    #[test]
    fn parse_ok_dot_and_dash_separators() {
        let content = "1. 50\n2- 10\n3: 80.5";
        let scores = parse_listwise_scores(content, 3).unwrap();
        assert_eq!(scores, vec![50.0, 10.0, 80.5]);
    }

    #[test]
    fn parse_fail_wrong_count() {
        assert!(parse_listwise_scores("1: 90\n2: 30", 3).is_none());
    }

    #[test]
    fn parse_ignores_out_of_range_index() {
        assert!(parse_listwise_scores("1: 90\n2: 30\n5: 70", 3).is_none());
    }

    #[test]
    fn parse_ignores_garbage_lines() {
        let content = "blah\n1: 90\n  markdown ?\n2: 30\n3 : 70";
        let scores = parse_listwise_scores(content, 3).unwrap();
        assert_eq!(scores, vec![90.0, 30.0, 70.0]);
    }

    #[test]
    fn build_prompt_numbers_from_one() {
        let item = |head: &str, body: &str| RerankItem {
            decision_id: 0,
            head: head.into(),
            body: body.into(),
        };
        let prompt = build_listwise_prompt(
            "expulsion",
            &[item("CE 2024", "corps A"), item("CA 2023", "corps B")],
        );
        assert!(prompt.starts_with("Requête : expulsion\n\nDécisions :"));
        assert!(prompt.contains("[1] CE 2024"));
        assert!(prompt.contains("[2] CA 2023"));
        assert!(prompt.contains("corps A"));
    }

    #[test]
    fn shuffle_is_deterministic_and_a_permutation() {
        let mut a: Vec<usize> = (0..50).collect();
        let mut b: Vec<usize> = (0..50).collect();
        shuffle_deterministic(&mut a, 0);
        shuffle_deterministic(&mut b, 0);
        assert_eq!(a, b, "same seed, same order");
        let mut sorted = a.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>(), "a valid permutation");
        let mut c: Vec<usize> = (0..50).collect();
        shuffle_deterministic(&mut c, 1);
        assert_ne!(a, c);
    }

    // The listwise parser's tolerance contract, held in tests/fixtures/oracle/rerank_parse.json.
    #[derive(serde::Deserialize)]
    struct RerankCase {
        content: String,
        k: usize,
        scores: Option<Vec<f64>>,
    }
    #[derive(serde::Deserialize)]
    struct RerankFixture {
        cases: Vec<RerankCase>,
    }

    #[test]
    fn listwise_parse_parity_oracle() {
        let raw = include_str!("../tests/fixtures/oracle/rerank_parse.json");
        let fix: RerankFixture = serde_json::from_str(raw).expect("fixture rerank_parse");
        for c in &fix.cases {
            assert_eq!(
                parse_listwise_scores(&c.content, c.k),
                c.scores,
                "parse {:?} k={}",
                c.content,
                c.k
            );
        }
    }
}
