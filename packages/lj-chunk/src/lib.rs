//! Chunker: a dynamic programme over the cut points of a text.
//!
//! Two entries: [`chunk_char`] (character mode, the nominal fast path) and
//! [`chunk_bpe`] (exact BPE mode through the HF tokenizer, the fallback when the
//! embedder overflows), and [`chunk_aligned`], which cuts the translations of
//! one decision in the same number of chunks. The layer-by-layer DP and the
//! assembly are shared; only the candidates differ.
//!
//! Everything is indexed in **char units**, never bytes. The BPE offsets come
//! from `encode_char_offsets`.
//!
//! Kept out of `lj-ingest`, its only consumer, which compiles at opt-0: the
//! dynamic programme is the ingest's CPU hot path.

use anyhow::{anyhow, Result};
use lj_vocab::passage_zones::{ANNEXES, SUMMARY, TEXT};
use lj_vocab::tokens::chars_per_token_safe;
use std::collections::{BTreeMap, HashSet};

pub const DEFAULT_CHUNK_TOKENS: usize = 8192;

/// The embedding host's context length: a passage at or above it is an overflow.
pub const EMBED_CONTEXT_TOKENS: usize = 10_240;

/// Chunk and embed generation, persisted in `decisions.embed_version` when
/// embeddings are written: `embed-missing --stock` rebuilds the passages of
/// every decision below it. Bumped on any change of the chunker, the prefix or
/// the model.
pub const EMBED_VERSION: i16 = 4;

/// Separator penalties ρ (lower is better).
pub const DEFAULT_SEP_PENALTIES: &[(&str, f64)] = &[
    ("\n\n", 0.0),
    ("\n", 1.0),
    (". ", 3.0),
    (".", 5.0),
    (";", 7.0),
    (",", 9.0),
];
pub const DEFAULT_LAMBDA_SIZE: f64 = 1.0;

/// HF tokenizer of the exact BPE mode. `lj-ingest` loads it.
pub type Tokenizer = tokenizers::Tokenizer;

/// The cost of a cut: `cost_i = λ_size·((own_i − T/n)/K)² + ρ(q_{i+1})`.
#[derive(Debug, Clone)]
pub struct ChunkerParams {
    pub lambda_size: f64,
    pub sep_penalties: Vec<(String, f64)>,
}

impl Default for ChunkerParams {
    fn default() -> Self {
        Self {
            lambda_size: DEFAULT_LAMBDA_SIZE,
            sep_penalties: DEFAULT_SEP_PENALTIES
                .iter()
                .map(|(s, p)| (s.to_string(), *p))
                .collect(),
        }
    }
}

impl ChunkerParams {
    /// The default separators, then markup and spaces, for a body they cannot cut.
    fn wide() -> Self {
        let mut params = Self::default();
        params
            .sep_penalties
            .extend([("><".to_string(), 11.0), (" ".to_string(), 13.0)]);
        params
    }
}

/// What every chunk of a decision is embedded behind: its metadata header,
/// then its summary.
pub fn embedding_prefix(metadata_header: &str, summary: Option<&str>) -> String {
    let mut prefix = String::new();
    for part in [Some(metadata_header), summary].into_iter().flatten() {
        let part = part.trim();
        if !part.is_empty() {
            prefix.push_str(part);
            prefix.push_str("\n\n");
        }
    }
    prefix
}

/// A norm's passage in tokens, past which an article is cut into several.
pub const NORM_PASSAGE_TOKENS: usize = 4096;

/// What every passage of an article is embedded behind: its text's title, then
/// its title path.
pub fn norm_prefix(title: &str, title_path: &str) -> String {
    embedding_prefix(&format!("{title}\n{title_path}"), None)
}

/// An article as embedded: its number, then its text; a piece, its text alone.
pub fn norm_body(num: &str, texte: &str) -> String {
    match num {
        "" => texte.to_string(),
        num => format!("Article {num}\n{texte}"),
    }
}

/// The passages of one article version behind [`norm_prefix`], cut past
/// [`NORM_PASSAGE_TOKENS`] by [`cut_norm`].
pub fn norm_passages(
    title: &str,
    title_path: &str,
    num: &str,
    texte: &str,
    tokenizer: Option<&Tokenizer>,
) -> Result<Vec<Chunk>> {
    cut_norm(
        &norm_body(num, texte),
        &norm_prefix(title, title_path),
        NORM_PASSAGE_TOKENS,
        tokenizer,
    )
}

/// Share of a passage's bytes on rows of cells split by ` | ` from which it is a table.
const TABLE_ROWS: f64 = 0.5;
/// Share of a table's bytes in distinct cells of [`PROSE_WORDS`] words under which it is data:
/// 9% of the passages of the norms past 64 KB fall under it, tables of descriptions from 0.18.
const TABLE_PROSE: f64 = 0.15;
const PROSE_WORDS: usize = 4;

/// The passages of a version worth a vector: its first, which names it, and each
/// following one but a table of data, rows of codes, figures and repeated labels.
pub fn norm_embedded(passages: Vec<Chunk>) -> Vec<Chunk> {
    passages
        .into_iter()
        .enumerate()
        .filter(|(i, c)| *i == 0 || !data_table(&c.body))
        .map(|(_, c)| c)
        .collect()
}

fn data_table(body: &str) -> bool {
    let mut seen = HashSet::new();
    let (mut rows, mut prose) = (0, 0);
    for line in body.split('\n') {
        if line.contains(" | ") {
            rows += line.len();
        }
        for cell in line.split(" | ") {
            if words(cell) >= PROSE_WORDS
                && seen.insert(
                    cell.to_lowercase()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            {
                prose += cell.len();
            }
        }
    }
    let bytes = body.len() as f64;
    rows as f64 >= TABLE_ROWS * bytes && (prose as f64) < TABLE_PROSE * bytes
}

/// Runs of two letters or more.
fn words(cell: &str) -> usize {
    let (mut n, mut run) = (0, 0);
    for c in cell.chars() {
        run = if c.is_alphabetic() { run + 1 } else { 0 };
        if run == 2 {
            n += 1;
        }
    }
    n
}

/// `body` cut behind `prefix` as a decision is, in passages of `tokens`: in
/// exact BPE with `tokenizer`, in char mode without. A body the separators
/// cannot cut, an HTML table of 29,000 characters, is cut on markup and spaces.
pub fn cut_norm(
    body: &str,
    prefix: &str,
    tokens: usize,
    tokenizer: Option<&Tokenizer>,
) -> Result<Vec<Chunk>> {
    let cut = |params: Option<&ChunkerParams>| match tokenizer {
        Some(tokenizer) => chunk_bpe(body, prefix, tokens, tokenizer, params),
        None => chunk_char(body, "fr", prefix, tokens, params),
    };
    cut(None).or_else(|_| cut(Some(&ChunkerParams::wide())))
}

/// What separates two acts printed under one heading, where a cut costs least.
const ACT_SEPARATOR: &str = "\n\n\n";

/// A passage of acts printed under one heading, and the span `[start, end)` in chars it covers
/// of each act, by the act's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActsPassage {
    pub chunk: Chunk,
    pub spans: Vec<(usize, usize, usize)>,
}

/// Cuts `acts`, printed in that order under one heading, into passages of `tokens` behind
/// `header`, a cut falling between two acts where it can and in an act longer than a passage
/// as a decision's does. An act holds no blank line run longer than one.
pub fn acts_passages(
    header: &str,
    acts: &[&str],
    tokens: usize,
    tokenizer: Option<&Tokenizer>,
) -> Result<Vec<ActsPassage>> {
    let prefix = embedding_prefix(header, None);
    let mut text = String::new();
    let mut bounds = Vec::with_capacity(acts.len());
    let mut at = 0usize;
    for (i, act) in acts.iter().enumerate() {
        if i > 0 {
            text.push_str(ACT_SEPARATOR);
            at += ACT_SEPARATOR.len();
        }
        let len = act.chars().count();
        text.push_str(act);
        bounds.push((at, at + len));
        at += len;
    }
    let mut params = ChunkerParams::default();
    params
        .sep_penalties
        .push((ACT_SEPARATOR.to_string(), -20.0));
    let chunks = match tokenizer {
        Some(tokenizer) => chunk_bpe(&text, &prefix, tokens, tokenizer, Some(&params))?,
        None => chunk_char(&text, "fr", &prefix, tokens, Some(&params))?,
    };
    Ok(chunks
        .into_iter()
        .map(|chunk| {
            let spans = bounds
                .iter()
                .enumerate()
                .filter(|(_, (start, end))| chunk.char_start < *end && *start < chunk.char_end)
                .map(|(i, (start, end))| {
                    (
                        i,
                        chunk.char_start.max(*start) - start,
                        chunk.char_end.min(*end) - start,
                    )
                })
                .collect();
            ActsPassage { chunk, spans }
        })
        .collect())
}

/// A chunk ready to embed. Its embedding text is assembled on demand, never
/// stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub chunk_index: usize,
    pub char_start: usize,
    pub char_end: usize,
    /// `x[char_start:char_end]`.
    pub body: String,
    /// The [`embedding_prefix`] of its decision.
    pub prefix: String,
}

impl Chunk {
    /// What the embedder reads: the prefix, then the body.
    pub fn embedding_text(&self) -> String {
        format!("{}{}", self.prefix, self.body)
    }

    /// The tags of what the chunk holds, see [`zones`].
    pub fn zones(&self, summary: bool, annex_start: Option<usize>) -> Vec<&'static str> {
        zones(self.char_start, self.char_end, summary, annex_start)
    }
}

/// The tags of a passage `[char_start, char_end)`: `summary` when its prefix
/// carries one, `text` when it crosses the text before `annex_start`,
/// `annexes` when it crosses the annexes.
pub fn zones(
    char_start: usize,
    char_end: usize,
    summary: bool,
    annex_start: Option<usize>,
) -> Vec<&'static str> {
    let boundary = annex_start.unwrap_or(usize::MAX);
    let mut zones = Vec::with_capacity(3);
    if summary {
        zones.push(SUMMARY);
    }
    if char_start < boundary {
        zones.push(TEXT);
    }
    if char_end > boundary {
        zones.push(ANNEXES);
    }
    zones
}

// ---------------------------------------------------------------------------
// Candidate cut points S
// ---------------------------------------------------------------------------

/// Char mode: the position right after each separator, plus 0 and len(text).
///
/// `chars` is `text` split into chars (positions are char indices).
fn build_candidates_chars(
    chars: &[char],
    sep_penalties: &[(String, f64)],
) -> (Vec<usize>, Vec<f64>) {
    let n = chars.len();
    let mut cand: BTreeMap<usize, f64> = BTreeMap::new();
    cand.insert(0, 0.0);
    cand.insert(n, 0.0);

    for (sep, rho) in sep_penalties {
        let sep_chars: Vec<char> = sep.chars().collect();
        let sep_len = sep_chars.len();
        if sep_len == 0 {
            continue;
        }
        let mut start = 0usize;
        loop {
            let i = find_char(chars, &sep_chars, start);
            let Some(i) = i else { break };
            let after = i + sep_len;
            if after > 0 && after < n {
                cand.entry(after)
                    .and_modify(|cur| {
                        if *rho < *cur {
                            *cur = *rho;
                        }
                    })
                    .or_insert(*rho);
            }
            start = i + 1;
        }
    }

    let sorted_pos: Vec<usize> = cand.keys().copied().collect();
    let rhos: Vec<f64> = sorted_pos.iter().map(|p| cand[p]).collect();
    (sorted_pos, rhos)
}

/// Recherche du sous-slice `needle` dans `haystack` à partir de `start` (indices char).
/// Renvoie l'indice char du premier match, comme `str.find`.
fn find_char(haystack: &[char], needle: &[char], start: usize) -> Option<usize> {
    let n = haystack.len();
    let m = needle.len();
    if m == 0 {
        return Some(start.min(n));
    }
    if start + m > n {
        return None;
    }
    for i in start..=(n - m) {
        if haystack[i..i + m] == *needle {
            return Some(i);
        }
    }
    None
}

/// BPE-mode : pour chaque token, vérifie si son span char contient un séparateur.
///
/// La frontière `t+1` est marquée avec la pénalité du séparateur de plus haute
/// priorité trouvé dans le span char `chars[char_starts[t]..char_starts[t+1]]`.
fn build_candidates_bpe(
    chars: &[char],
    n_tok: usize,
    char_starts: &[usize],
    sep_penalties: &[(String, f64)],
) -> (Vec<usize>, Vec<f64>) {
    let mut cand: BTreeMap<usize, f64> = BTreeMap::new();
    cand.insert(0, 0.0);
    cand.insert(n_tok, 0.0);

    for t in 0..n_tok.saturating_sub(1) {
        // Le post-processor Qwen ajoute `<|endoftext|>` en fin (offset (0,0)) →
        // `char_starts` n'est pas monotone sur ce token : `a >= b` ⇒ span vide,
        // aucun candidat.
        let (a, b) = (char_starts[t], char_starts[t + 1]);
        let span: &[char] = if a < b { &chars[a..b] } else { &[] };
        for (sep, rho) in sep_penalties {
            let sep_chars: Vec<char> = sep.chars().collect();
            if contains_subslice(span, &sep_chars) {
                let boundary = t + 1;
                cand.entry(boundary)
                    .and_modify(|cur| {
                        if *rho < *cur {
                            *cur = *rho;
                        }
                    })
                    .or_insert(*rho);
                break;
            }
        }
    }

    let sorted_pos: Vec<usize> = cand.keys().copied().collect();
    let rhos: Vec<f64> = sorted_pos.iter().map(|p| cand[p]).collect();
    (sorted_pos, rhos)
}

fn contains_subslice(haystack: &[char], needle: &[char]) -> bool {
    find_char(haystack, needle, 0).is_some()
}

// ---------------------------------------------------------------------------
// Layer-by-layer DP
// ---------------------------------------------------------------------------

/// `bisect_right`: the first index `i` with `arr[i] > x`.
fn bisect_right(arr: &[usize], x: usize) -> usize {
    arr.partition_point(|&v| v <= x)
}

/// The cuts `q_0 = 0 < … < q_n = t` among the candidates `s` that minimise the
/// summed cost, each chunk holding at most `room` units; `None` when `n` chunks
/// cannot hold the text.
fn dp_for_n(
    s: &[usize],
    rho: &[f64],
    n: usize,
    t: usize,
    k: usize,
    room: usize,
    params: &ChunkerParams,
) -> Option<Vec<usize>> {
    let m = s.len();
    if m < 2 || s[0] != 0 || s[m - 1] != t {
        return None;
    }
    let last = m - 1;
    let tau = t as f64 / n as f64;
    let k_inv = 1.0 / k as f64;
    let mut f = vec![vec![f64::INFINITY; m]; n + 1];
    let mut parent = vec![vec![usize::MAX; m]; n + 1];
    f[0][0] = 0.0;

    for i in 0..n {
        let closing = i + 1 == n;
        for j in 0..m {
            let base = f[i][j];
            if !base.is_finite() {
                continue;
            }
            let q = s[j];
            let reach = bisect_right(s, q + room);
            let targets = if closing {
                if reach <= last {
                    continue;
                }
                last..last + 1
            } else {
                j + 1..reach.min(last)
            };
            for jt in targets {
                let z = ((s[jt] - q) as f64 - tau) * k_inv;
                let cost = base + params.lambda_size * z * z + rho[jt];
                if cost < f[i + 1][jt] {
                    f[i + 1][jt] = cost;
                    parent[i + 1][jt] = j;
                }
            }
        }
    }
    if !f[n][last].is_finite() {
        return None;
    }

    let mut cuts = vec![0usize; n + 1];
    let mut j = last;
    for layer in (1..=n).rev() {
        cuts[layer] = s[j];
        j = parent[layer][j];
    }
    Some(cuts)
}

// ---------------------------------------------------------------------------
// Chunker
// ---------------------------------------------------------------------------

/// A text made ready for the shared DP, in chars or in tokens.
struct Prepared {
    chars: Vec<char>,
    t_total: usize,
    k: usize,
    /// The prefix, in units.
    pi: usize,
    cands: Vec<usize>,
    rhos: Vec<f64>,
    /// BPE mode: maps a token boundary to its char index. `None` in char mode.
    char_starts_bpe: Option<Vec<usize>>,
}

/// Cuts `text` in **char mode** (the nominal fast path), each chunk budgeted
/// with `prefix` through the chars per token of `lang`, without a tokenizer.
pub fn chunk_char(
    text: &str,
    lang: &str,
    prefix: &str,
    chunk_tokens: usize,
    params: Option<&ChunkerParams>,
) -> Result<Vec<Chunk>> {
    if text.is_empty() {
        return Ok(vec![]);
    }
    let default_params = ChunkerParams::default();
    let params = params.unwrap_or(&default_params);
    let prep = prepare_char(text, lang, prefix, chunk_tokens, params);
    let cuts = least_cuts(&prep, params)?;
    Ok(assemble(prefix, &prep, &cuts))
}

/// Cuts `text` in **exact BPE mode**: one unit is one Qwen token, so no
/// `embedding_text` exceeds `chunk_tokens`. The fallback when the char
/// estimate falls short and a chunk overflows the embedder's context.
pub fn chunk_bpe(
    text: &str,
    prefix: &str,
    chunk_tokens: usize,
    tokenizer: &Tokenizer,
    params: Option<&ChunkerParams>,
) -> Result<Vec<Chunk>> {
    if text.is_empty() {
        return Ok(vec![]);
    }
    let default_params = ChunkerParams::default();
    let params = params.unwrap_or(&default_params);
    let prep = prepare_bpe(text, prefix, chunk_tokens, tokenizer, params)?;
    let cuts = least_cuts(&prep, params)?;
    Ok(assemble(prefix, &prep, &cuts))
}

/// Cuts each of `texts`, translations of one decision each with its language
/// and the prefix its passages are embedded behind, in the same number of
/// chunks: the fewest every text fits in, each text cut by the DP for that
/// number, so that chunk `i` covers about the same ground in every language.
/// In exact BPE mode with `tokenizer`, in char mode without. Without `params`,
/// texts the separators cannot cut are cut on markup and spaces.
pub fn chunk_aligned(
    texts: &[(&str, &str, &str)],
    chunk_tokens: usize,
    tokenizer: Option<&Tokenizer>,
    params: Option<&ChunkerParams>,
) -> Result<Vec<Vec<Chunk>>> {
    let align = |params: &ChunkerParams| align(texts, chunk_tokens, tokenizer, params);
    match params {
        Some(params) => align(params),
        None => align(&ChunkerParams::default()).or_else(|_| align(&ChunkerParams::wide())),
    }
}

fn align(
    texts: &[(&str, &str, &str)],
    chunk_tokens: usize,
    tokenizer: Option<&Tokenizer>,
    params: &ChunkerParams,
) -> Result<Vec<Vec<Chunk>>> {
    let preps = texts
        .iter()
        .map(|(text, lang, prefix)| match tokenizer {
            Some(tokenizer) => prepare_bpe(text, prefix, chunk_tokens, tokenizer, params),
            None => Ok(prepare_char(text, lang, prefix, chunk_tokens, params)),
        })
        .collect::<Result<Vec<_>>>()?;
    let mut cuts = preps
        .iter()
        .map(|prep| least_cuts(prep, params))
        .collect::<Result<Vec<_>>>()?;
    let n = cuts.iter().map(|c| c.len() - 1).max().unwrap_or(0);
    for (c, prep) in cuts.iter_mut().zip(&preps) {
        if c.len() - 1 < n {
            *c = dp_for_n(
                &prep.cands,
                &prep.rhos,
                n,
                prep.t_total,
                prep.k,
                room(prep)?,
                params,
            )
            .ok_or_else(|| {
                anyhow!(
                    "chunker: a text of {} units does not cut in {n}",
                    prep.t_total
                )
            })?;
        }
    }
    Ok(texts
        .iter()
        .zip(preps.iter().zip(&cuts))
        .map(|((_, _, prefix), (prep, cuts))| assemble(prefix, prep, cuts))
        .collect())
}

/// Whether a passage of `chunks` counts `EMBED_CONTEXT_TOKENS` or more by `tokenizer`.
pub fn reaches_context(chunks: &[Vec<Chunk>], tokenizer: &Tokenizer) -> Result<bool> {
    for chunk in chunks.iter().flatten() {
        let encoding = tokenizer
            .encode(chunk.embedding_text(), true)
            .map_err(|e| anyhow!("tokenizer encode: {e}"))?;
        if encoding.get_ids().len() >= EMBED_CONTEXT_TOKENS {
            return Ok(true);
        }
    }
    Ok(false)
}

fn prepare_char(
    text: &str,
    lang: &str,
    prefix: &str,
    chunk_tokens: usize,
    params: &ChunkerParams,
) -> Prepared {
    let chars: Vec<char> = text.chars().collect();
    let (cands, rhos) = build_candidates_chars(&chars, &params.sep_penalties);
    Prepared {
        t_total: chars.len(),
        chars,
        k: (chunk_tokens as f64 * chars_per_token_safe(lang)) as usize,
        pi: prefix.chars().count(),
        cands,
        rhos,
        char_starts_bpe: None,
    }
}

fn prepare_bpe(
    text: &str,
    prefix: &str,
    chunk_tokens: usize,
    tokenizer: &Tokenizer,
    params: &ChunkerParams,
) -> Result<Prepared> {
    let chars: Vec<char> = text.chars().collect();
    let encoding = tokenizer
        .encode_char_offsets(text, true)
        .map_err(|e| anyhow!("tokenizer encode: {e}"))?;
    let t_tok = encoding.get_ids().len();
    let mut starts: Vec<usize> = encoding.get_offsets().iter().map(|o| o.0).collect();
    starts.push(chars.len());
    let pi = if prefix.is_empty() {
        0
    } else {
        tokenizer
            .encode_char_offsets(prefix, true)
            .map_err(|e| anyhow!("tokenizer encode: {e}"))?
            .get_ids()
            .len()
    };
    let (cands, rhos) = build_candidates_bpe(&chars, t_tok, &starts, &params.sep_penalties);
    Ok(Prepared {
        chars,
        t_total: t_tok,
        k: chunk_tokens,
        pi,
        cands,
        rhos,
        char_starts_bpe: Some(starts),
    })
}

/// The units a chunk holds behind the prefix.
fn room(prep: &Prepared) -> Result<usize> {
    prep.k
        .checked_sub(prep.pi)
        .filter(|&room| room > 0)
        .ok_or_else(|| {
            anyhow!(
                "chunker: a prefix of {} units leaves no room in K={}",
                prep.pi,
                prep.k
            )
        })
}

/// Rooms past which a text is cut span by span, the DP growing with the square of
/// a text: 4.25M chars take 31 s and 400 MB whole, 3 s in spans.
const SPAN_ROOMS: usize = 64;

/// The cuts of the DP at the smallest feasible number of chunks, made span by
/// span past [`SPAN_ROOMS`] rooms.
fn least_cuts(prep: &Prepared, params: &ChunkerParams) -> Result<Vec<usize>> {
    let room = room(prep)?;
    let infeasible = || {
        anyhow!(
            "chunker DP infeasible: T={} K={} prefix={}",
            prep.t_total,
            prep.k,
            prep.pi
        )
    };
    let mut cuts = vec![0];
    for (a, b) in spans(&prep.cands, &prep.rhos, prep.t_total, room).ok_or_else(infeasible)? {
        let (lo, hi) = (
            prep.cands.partition_point(|&s| s < a),
            bisect_right(&prep.cands, b),
        );
        let s: Vec<usize> = prep.cands[lo..hi].iter().map(|&s| s - a).collect();
        let span = span_cuts(&s, &prep.rhos[lo..hi], b - a, prep.k, room, params)
            .ok_or_else(infeasible)?;
        cuts.extend(span[1..].iter().map(|&c| c + a));
    }
    Ok(cuts)
}

/// `[0, t]` in spans of at most [`SPAN_ROOMS`] rooms, each ending on the least-penalty candidate
/// of its last room; `None` when that room holds none, which no chunk can cross.
fn spans(s: &[usize], rho: &[f64], t: usize, room: usize) -> Option<Vec<(usize, usize)>> {
    let width = SPAN_ROOMS * room;
    let mut spans = Vec::new();
    let mut a = 0;
    while t - a > width {
        let b = (bisect_right(s, a + width - room)..bisect_right(s, a + width))
            .min_by(|&x, &y| rho[x].total_cmp(&rho[y]).then(y.cmp(&x)))
            .map(|j| s[j])?;
        spans.push((a, b));
        a = b;
    }
    spans.push((a, t));
    Some(spans)
}

/// The cuts of `[0, t]` among the candidates `s` at the smallest feasible
/// number of chunks.
fn span_cuts(
    s: &[usize],
    rho: &[f64],
    t: usize,
    k: usize,
    room: usize,
    params: &ChunkerParams,
) -> Option<Vec<usize>> {
    if t <= room {
        return Some(vec![0, t]);
    }
    let n_lo = t.div_ceil(room).max(2);
    (n_lo..n_lo + 50).find_map(|n| dp_for_n(s, rho, n, t, k, room, params))
}

/// The `Chunk`s of `cuts`, units turned into chars.
fn assemble(prefix: &str, prep: &Prepared, cuts: &[usize]) -> Vec<Chunk> {
    let to_char = |unit: usize| match &prep.char_starts_bpe {
        Some(starts) => starts[unit],
        None => unit,
    };
    cuts.windows(2)
        .enumerate()
        .map(|(i, w)| {
            let (char_start, char_end) = (to_char(w[0]), to_char(w[1]));
            Chunk {
                chunk_index: i,
                char_start,
                char_end,
                body: prep.chars[char_start..char_end].iter().collect(),
                prefix: prefix.to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn acts_pack_into_passages_cut_between_them() {
        let short = ["Décret 1\n\nArticle 1\nUn.", "Décret 2\n\nArticle 1\nDeux."];
        let one = acts_passages("JO\nDécrets", &short, DEFAULT_CHUNK_TOKENS, None).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(
            one[0].spans,
            [
                (0, 0, short[0].chars().count()),
                (1, 0, short[1].chars().count())
            ]
        );
        assert!(one[0]
            .chunk
            .embedding_text()
            .starts_with("JO\nDécrets\n\nDécret 1"));

        let act = "Le ministre arrête. ".repeat(40);
        let len = act.chars().count();
        let cut = acts_passages("JO", &[act.as_str(); 6], 600, None).unwrap();
        assert_eq!(cut.len(), 3);
        for passage in &cut {
            assert_eq!(passage.spans.len(), 2);
            assert!(passage
                .spans
                .iter()
                .all(|&(_, start, end)| (start, end) == (0, len)));
        }
    }

    #[test]
    fn an_article_is_one_passage_and_a_body_with_spaces_alone_is_cut() {
        let short = norm_passages("Code civil", "Livre Ier", "9", "Chacun a droit.", None).unwrap();
        assert_eq!(
            short.iter().map(Chunk::embedding_text).collect::<Vec<_>>(),
            ["Code civil\nLivre Ier\n\nArticle 9\nChacun a droit."]
        );
        let table = "<td>cellule</td> ".repeat(3_000);
        let cut = norm_passages("Arrêté", "", "", &table, None).unwrap();
        assert!(cut.len() > 1);
        assert!(cut.iter().all(|c| c.prefix == "Arrêté\n\n"));
    }

    #[test]
    fn empty_text_yields_no_chunks() {
        assert!(chunk_char("", "fr", "", DEFAULT_CHUNK_TOKENS, None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn short_text_single_chunk_char_mode() {
        let text = "Le tribunal administratif rejette la requête.\n\nFin.";
        let out = chunk_char(text, "fr", "HDR\n\n", DEFAULT_CHUNK_TOKENS, None).unwrap();
        assert_eq!(out.len(), 1);
        let c = &out[0];
        assert_eq!((c.chunk_index, c.char_start), (0, 0));
        assert_eq!(c.char_end, text.chars().count());
        assert_eq!(c.body, text);
        assert_eq!(c.embedding_text(), format!("HDR\n\n{text}"));
    }

    #[test]
    fn the_prefix_is_the_header_then_the_summary() {
        assert_eq!(
            embedding_prefix("CE | 2026-04-01", Some(" Le Conseil rejette. ")),
            "CE | 2026-04-01\n\nLe Conseil rejette.\n\n"
        );
        assert_eq!(embedding_prefix("", Some("Résumé")), "Résumé\n\n");
        assert_eq!(embedding_prefix("HDR", None), "HDR\n\n");
        assert_eq!(embedding_prefix("", None), "");
    }

    #[test]
    fn a_chunk_is_tagged_with_what_it_holds() {
        let chunk = |char_start, char_end| Chunk {
            chunk_index: 0,
            char_start,
            char_end,
            body: String::new(),
            prefix: String::new(),
        };
        assert_eq!(chunk(0, 10).zones(true, None), [SUMMARY, TEXT]);
        assert_eq!(chunk(0, 10).zones(false, Some(10)), [TEXT]);
        assert_eq!(chunk(0, 10).zones(true, Some(5)), [SUMMARY, TEXT, ANNEXES]);
        assert_eq!(chunk(5, 10).zones(false, Some(5)), [ANNEXES]);
    }

    #[test]
    fn candidates_chars_marks_after_each_separator() {
        let chars: Vec<char> = "a\n\nbb. c".chars().collect();
        let n = chars.len();
        let pen: Vec<(String, f64)> = DEFAULT_SEP_PENALTIES
            .iter()
            .map(|(s, p)| (s.to_string(), *p))
            .collect();
        let (pos, rho) = build_candidates_chars(&chars, &pen);
        assert_eq!(pos[0], 0);
        assert_eq!(*pos.last().unwrap(), n);
        assert!(pos.iter().all(|&p| p <= n));
        assert_eq!(pos.len(), rho.len());
    }

    #[test]
    fn multi_chunk_char_mode_covers_full_text_without_gaps() {
        let mut text = String::new();
        for i in 0..400 {
            text.push_str(&format!("Phrase numero {i} du corps de la decision.\n\n"));
        }
        let prefix = embedding_prefix("HDR", Some("Le tribunal rejette la requête."));
        let chunk_tokens = 200;
        let out = chunk_char(&text, "fr", &prefix, chunk_tokens, None).unwrap();
        assert!(out.len() >= 2, "several chunks expected, got {}", out.len());
        let chars: Vec<char> = text.chars().collect();
        assert_eq!(out[0].char_start, 0);
        assert_eq!(out.last().unwrap().char_end, chars.len());
        for w in out.windows(2) {
            assert_eq!(w[0].char_end, w[1].char_start);
        }
        let budget = (chunk_tokens as f64 * chars_per_token_safe("fr")) as usize;
        for (i, c) in out.iter().enumerate() {
            assert_eq!(c.chunk_index, i);
            assert_eq!(
                c.body,
                chars[c.char_start..c.char_end].iter().collect::<String>()
            );
            assert!(c.embedding_text().starts_with(&prefix));
            assert!(c.embedding_text().chars().count() <= budget);
        }
    }

    #[test]
    fn a_language_running_fewer_characters_a_token_is_cut_in_shorter_chunks() {
        let text: String = (0..400)
            .map(|i| format!("Phrase numero {i} du corps de la decision.\n\n"))
            .collect();
        let (prefix, chunk_tokens) = ("HDR\n\n", 200);
        let fr = chunk_char(&text, "fr", prefix, chunk_tokens, None).unwrap();
        let cs = chunk_char(&text, "cs", prefix, chunk_tokens, None).unwrap();
        assert!(cs.len() > fr.len());
        let budget = (chunk_tokens as f64 * chars_per_token_safe("cs")) as usize;
        assert!(cs
            .iter()
            .all(|c| c.embedding_text().chars().count() <= budget));
    }

    #[test]
    fn translations_are_cut_in_as_many_chunks_as_the_longest_needs_at_the_same_points() {
        let text = |sentence: &str| -> String {
            (0..150).map(|i| format!("{sentence} {i}.\n\n")).collect()
        };
        let short = text("Phrase numero du corps");
        let long = text("Ein viel laengerer Satz aus dem Hauptteil der Entscheidung");
        let (prefix, other_prefix, chunk_tokens) = ("HDR\n\n", "HDR\n\nZusammenfassung.\n\n", 200);
        let alone = chunk_char(&short, "fr", prefix, chunk_tokens, None).unwrap();
        let out = chunk_aligned(
            &[(&short, "fr", prefix), (&long, "fr", other_prefix)],
            chunk_tokens,
            None,
            None,
        )
        .unwrap();
        assert_eq!(out[0].len(), out[1].len());
        assert!(out[0].len() > alone.len());
        let budget = (chunk_tokens as f64 * chars_per_token_safe("fr")) as usize;
        for ((text, prefix), chunks) in [(&short, prefix), (&long, other_prefix)]
            .into_iter()
            .zip(&out)
        {
            assert!(chunks.iter().all(|c| c.prefix == prefix));
            assert_eq!(chunks[0].char_start, 0);
            assert_eq!(chunks.last().unwrap().char_end, text.chars().count());
            for w in chunks.windows(2) {
                assert_eq!(w[0].char_end, w[1].char_start);
            }
            assert!(chunks
                .iter()
                .all(|c| c.embedding_text().chars().count() <= budget));
        }
        let share = |chunks: &[Chunk], text: &str| -> Vec<f64> {
            let len = text.chars().count() as f64;
            chunks.iter().map(|c| c.char_end as f64 / len).collect()
        };
        for (a, b) in share(&out[0], &short).iter().zip(share(&out[1], &long)) {
            assert!(
                (a - b).abs() < 0.05,
                "cut at {a:.2} of one text, {b:.2} of the other"
            );
        }
    }

    #[test]
    fn a_stretch_without_separators_longer_than_a_chunk_is_cut_on_spaces() {
        let looped: String = (1907..2100).map(|y| format!("de {y}$^{{re}}$ ")).collect();
        let text = format!("Vu la requête.\n\n{looped}\n\nLe Secrétaire.");
        let (prefix, chunk_tokens) = ("HDR\n\n", 200);
        let texts = [(text.as_str(), "fr", prefix)];
        assert!(align(&texts, chunk_tokens, None, &ChunkerParams::default()).is_err());
        let chunks = &chunk_aligned(&texts, chunk_tokens, None, None).unwrap()[0];
        let budget = (chunk_tokens as f64 * chars_per_token_safe("fr")) as usize;
        assert!(chunks.len() > 1);
        assert_eq!(chunks.last().unwrap().char_end, text.chars().count());
        for w in chunks.windows(2) {
            assert_eq!(w[0].char_end, w[1].char_start);
        }
        assert!(chunks
            .iter()
            .all(|c| c.embedding_text().chars().count() <= budget));
    }

    #[test]
    fn a_text_past_the_span_is_cut_span_by_span_on_line_ends_and_a_shorter_one_whole() {
        let lines = |n: usize| -> String {
            (0..n)
                .map(|i| format!("Phrase numero {i} du corps.\n"))
                .collect()
        };
        let params = ChunkerParams::default();
        let prep = |text: &str| prepare_char(text, "fr", "HDR\n\n", 64, &params);
        let long = prep(&lines(3_000));
        let room = room(&long).unwrap();
        let parts = spans(&long.cands, &long.rhos, long.t_total, room).unwrap();
        assert!(parts.len() > 3);
        assert_eq!((parts[0].0, parts.last().unwrap().1), (0, long.t_total));
        for w in parts.windows(2) {
            assert_eq!(w[0].1, w[1].0);
            assert_eq!(long.chars[w[0].1 - 1], '\n');
        }
        assert!(parts.iter().all(|(a, b)| b - a <= SPAN_ROOMS * room));
        let cuts = least_cuts(&long, &params).unwrap();
        assert!(parts.iter().all(|(_, b)| cuts.contains(b)));
        assert!(cuts.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] <= room));

        let short = prep(&lines(SPAN_ROOMS * room / 30));
        assert_eq!(
            spans(&short.cands, &short.rhos, short.t_total, room).unwrap(),
            [(0, short.t_total)]
        );
        let whole = span_cuts(
            &short.cands,
            &short.rhos,
            short.t_total,
            short.k,
            room,
            &params,
        );
        assert_eq!(Some(least_cuts(&short, &params).unwrap()), whole);
    }

    #[test]
    fn a_passage_past_the_first_is_embedded_unless_a_table_of_data() {
        let rows =
            |n: usize, row: &dyn Fn(usize) -> String| -> String { (0..n).map(row).collect() };
        let data = rows(200, &|i| {
            format!("SMER_{i:04}_CR | Risque de crédit et positions de négociation | IE | Note {i} | Sans objet | Sans objet\n")
        });
        let grid = rows(200, &|i| {
            format!("{i} | {} | {},37 €\n", 100 + i, 1_400 + i)
        });
        let table = rows(60, &|i| {
            format!("Tableau {i} | Affections provoquées par le produit numéro {i} | Travaux exposant aux poussières du type {i}\n")
        });
        let prose = rows(100, &|i| {
            format!("Le preneur du bail {i} est informé par écrit de la cession.\n")
        });
        let passage = |body: &str| Chunk {
            chunk_index: 0,
            char_start: 0,
            char_end: 0,
            body: body.to_string(),
            prefix: String::new(),
        };
        let kept = norm_embedded(
            [&data, &data, &grid, &table, &prose]
                .map(|b| passage(b))
                .to_vec(),
        );
        let kept: Vec<&str> = kept.iter().map(|c| c.body.as_str()).collect();
        assert_eq!(kept, [&data, &table, &prose]);
    }

    #[test]
    fn candidates_bpe_tolerates_non_monotonic_char_starts() {
        let chars: Vec<char> = "a\n\nbb".chars().collect();
        let pen: Vec<(String, f64)> = DEFAULT_SEP_PENALTIES
            .iter()
            .map(|(s, p)| (s.to_string(), *p))
            .collect();
        let n_tok = 4;
        let char_starts = vec![0usize, 1, 3, 0, 5];
        let (pos, rho) = build_candidates_bpe(&chars, n_tok, &char_starts, &pen);
        assert_eq!(pos[0], 0);
        assert_eq!(*pos.last().unwrap(), n_tok);
        assert_eq!(pos.len(), rho.len());
    }

    // Frozen char-mode golden. A boundary drift in the DP is invisible to the
    // eye: its output is pinned on a deterministic input (varied separators,
    // accents for codepoint offsets, a non-trivial prefix). Not edited by hand;
    // regenerated from `chunk_char` when the behaviour changes on purpose.
    #[derive(Deserialize)]
    struct Fixture {
        input: GoldenInput,
        chunks: Vec<ExpectedChunk>,
    }

    #[derive(Deserialize)]
    struct GoldenInput {
        text: String,
        prefix: String,
        chunk_tokens: usize,
    }

    #[derive(Deserialize)]
    struct ExpectedChunk {
        chunk_index: usize,
        char_start: usize,
        char_end: usize,
        body: String,
    }

    #[test]
    fn chunking_char_mode_golden() {
        let raw = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/golden/chunking_char_mode.json"
        ));
        let fix: Fixture = serde_json::from_str(raw).expect("fixture chunking_char_mode");
        let chunks = chunk_char(
            &fix.input.text,
            "fr",
            &fix.input.prefix,
            fix.input.chunk_tokens,
            None,
        )
        .expect("chunk_char on the golden input");
        assert_eq!(
            chunks.len(),
            fix.chunks.len(),
            "chunk count (the DP drifted)"
        );
        for (c, e) in chunks.iter().zip(&fix.chunks) {
            let idx = e.chunk_index;
            assert_eq!(c.chunk_index, e.chunk_index, "chunk[{idx}].chunk_index");
            assert_eq!(c.char_start, e.char_start, "chunk[{idx}].char_start");
            assert_eq!(c.char_end, e.char_end, "chunk[{idx}].char_end");
            assert_eq!(c.body, e.body, "chunk[{idx}].body");
        }
    }
}
