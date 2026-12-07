//! Summaries on a Responses route at a configured URL, each key paced on its own. The
//! answer arrives as server-sent events, read whole.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use reqwest_middleware::{ClientBuilder, ClientWithMiddleware};
use reqwest_tracing::{SpanBackendWithUrl, TracingMiddleware};
use serde_json::{json, Value};

use crate::ratelimit::{now_unix, Ledger, Quota, Reservation};

/// Longest wait a caller is asked to hold rather than being handed back its job.
const MAX_WAIT_S: f64 = 90.0;

/// Seeds of the bucket. They only keep the first wave from being blind; the
/// bucket learns from the outcomes.
const SEED_RATE_PER_MIN: f64 = 60.0;
const SEED_LATENCY_S: f64 = 8.0;
/// A ceiling rather than a seed: the route reports no token counter.
const SEED_TOKENS_PER_MIN: u32 = 2_000_000;

/// Park of a throttled key that states no `retry-after`.
const THROTTLE_PARK_S: f64 = 60.0;

/// What the route answers once it has nothing left to serve. It shows no reset, so the
/// key rests longer than any caller waits.
const SPENT: &str = "usage limit";
const SPENT_PARK_S: f64 = 900.0;

/// Park of a key the route refuses: nothing mends it within the run.
const KEY_REFUSED_PARK_S: f64 = 3600.0;

/// A key's calls go out this far apart, five a second.
const GAP_S: f64 = 0.2;

/// Calls a key holds at once when its credential names no other count.
pub const DEFAULT_IN_FLIGHT: usize = 3;

/// A call counted on its key until it ends, however it ends.
struct Outstanding<'a>(&'a AtomicUsize);

impl<'a> Outstanding<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Outstanding<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What the store hands over for one key.
#[derive(Debug, Clone)]
pub struct ResponsesKey {
    pub fingerprint: String,
    /// Base of the route, `/responses` appended.
    pub url: String,
    pub key: String,
    pub in_flight: usize,
}

#[derive(Debug)]
pub enum ResponsesError {
    /// No key can pay yet; the wait is how long until one could.
    Busy(f64),
    /// Every key is parked past any wait, so the pool takes no further job.
    Exhausted,
    Status(u16),
    Transport(String),
    Body(String),
}

impl std::fmt::Display for ResponsesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy(wait) => write!(f, "responses busy, {wait:.1} s"),
            Self::Exhausted => write!(f, "every responses key is parked"),
            Self::Status(code) => write!(f, "responses HTTP {code}"),
            Self::Transport(e) => write!(f, "responses transport: {e}"),
            Self::Body(e) => write!(f, "responses answer: {e}"),
        }
    }
}

impl std::error::Error for ResponsesError {}

pub struct ResponsesClient {
    http: ClientWithMiddleware,
    keys: Vec<String>,
    fingerprints: Vec<String>,
    /// Same index as `fingerprints`: the route of each key.
    urls: Vec<String>,
    /// Same index as `fingerprints`: unix instant before which the key is mute.
    parked_until: Mutex<Vec<f64>>,
    /// Same index as `fingerprints`: unix instant the key's next call may leave.
    next_turn: Mutex<Vec<f64>>,
    /// Same index as `fingerprints`: calls sent or waiting their turn, and how many it holds.
    in_flight: Vec<AtomicUsize>,
    in_flight_cap: Vec<usize>,
    ledger: Ledger,
    refusals: AtomicU64,
    /// Same index as `fingerprints`: calls served, then tokens billed.
    served: Vec<AtomicU64>,
    spent: Vec<[AtomicU64; 4]>,
}

/// Tokens of one answer: `cached` is the share of `input` read from the prefix cache,
/// `cache_write` the share written to it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub cache_write: u64,
    pub output: u64,
}

/// What one key served in this process.
pub struct KeySpent {
    pub fingerprint: String,
    pub calls: u64,
    pub usage: Usage,
}

impl ResponsesClient {
    pub fn new(keys: Vec<ResponsesKey>) -> anyhow::Result<Self> {
        if keys.is_empty() {
            anyhow::bail!("no responses key");
        }
        let n = keys.len();
        let plain = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self {
            http: ClientBuilder::new(plain)
                .with(TracingMiddleware::<SpanBackendWithUrl>::new())
                .build(),
            fingerprints: keys.iter().map(|k| k.fingerprint.clone()).collect(),
            urls: keys
                .iter()
                .map(|k| format!("{}/responses", k.url.trim_end_matches('/')))
                .collect(),
            in_flight_cap: keys.iter().map(|k| k.in_flight).collect(),
            keys: keys.into_iter().map(|k| k.key).collect(),
            parked_until: Mutex::new(vec![0.0; n]),
            next_turn: Mutex::new(vec![0.0; n]),
            in_flight: (0..n).map(|_| AtomicUsize::new(0)).collect(),
            ledger: Ledger::learned(n, SEED_RATE_PER_MIN, SEED_LATENCY_S, SEED_TOKENS_PER_MIN),
            refusals: AtomicU64::new(0),
            served: (0..n).map(|_| AtomicU64::new(0)).collect(),
            spent: (0..n).map(|_| Default::default()).collect(),
        })
    }

    pub fn key_count(&self) -> usize {
        self.fingerprints.len()
    }

    /// Keys not parked right now.
    pub fn live_key_count(&self) -> usize {
        let now = now_unix();
        self.parked_until
            .lock()
            .expect("parks lock")
            .iter()
            .filter(|&&until| until <= now)
            .count()
    }

    pub fn refusals(&self) -> u64 {
        self.refusals.load(Ordering::Relaxed)
    }

    /// What each key served and what it was billed, in the order the keys were
    /// handed over.
    pub fn spent_per_key(&self) -> Vec<KeySpent> {
        (0..self.fingerprints.len())
            .map(|i| {
                let [input, cached, cache_write, output] = &self.spent[i];
                KeySpent {
                    fingerprint: self.fingerprints[i].clone(),
                    calls: self.served[i].load(Ordering::Relaxed),
                    usage: Usage {
                        input: input.load(Ordering::Relaxed),
                        cached: cached.load(Ordering::Relaxed),
                        cache_write: cache_write.load(Ordering::Relaxed),
                        output: output.load(Ordering::Relaxed),
                    },
                }
            })
            .collect()
    }

    pub fn rate_per_min(&self) -> f64 {
        self.ledger.rate_per_min()
    }

    pub fn demand(&self) -> (f64, usize) {
        self.ledger.demand()
    }

    /// Keys that could pay, and the soonest a parked one comes back.
    fn live_order(&self, now: f64) -> (Vec<usize>, f64) {
        let parked = self.parked_until.lock().expect("parks lock");
        let turns = self.next_turn.lock().expect("turns lock");
        let n = self.fingerprints.len();
        let mut order = Vec::with_capacity(n);
        let mut soonest = f64::MAX;
        for i in 0..n {
            let full = self.in_flight[i].load(Ordering::Relaxed) >= self.in_flight_cap[i];
            let back = parked[i]
                .max(turns[i])
                .max(if full { now + GAP_S } else { 0.0 });
            if back <= now {
                order.push(i);
            } else {
                soonest = soonest.min(back);
            }
        }
        (order, soonest)
    }

    /// The instant a call on `key` may leave, booked [`GAP_S`] after the last.
    fn take_turn(&self, key: usize, now: f64) -> f64 {
        let mut turns = self.next_turn.lock().expect("turns lock");
        let at = turns[key].max(now);
        turns[key] = at + GAP_S;
        at
    }

    fn park(&self, key: usize, delay_s: f64) {
        self.parked_until.lock().expect("parks lock")[key] = now_unix() + delay_s;
        tracing::warn!(key = %self.fingerprints[key], delay_s, "responses_key_parked");
    }

    fn body(model: &str, effort: &str, instructions: &str, user: &str) -> Value {
        json!({
            "model": model,
            "instructions": instructions,
            "input": [{"type": "message", "role": "user",
                       "content": [{"type": "input_text", "text": user}]}],
            "tools": [],
            "tool_choice": "auto",
            "parallel_tool_calls": false,
            "reasoning": {"effort": effort},
            "store": false,
            "stream": true,
            "prompt_cache_key": cache_key(instructions),
            "include": [],
        })
    }

    /// One admission attempt and no wait, [`ResponsesError::Busy`] carrying how long
    /// until a key could pay.
    pub async fn generate_now(
        &self,
        model: &str,
        effort: &str,
        instructions: &str,
        user: &str,
    ) -> Result<String, ResponsesError> {
        let now = now_unix();
        let (order, soonest) = self.live_order(now);
        if order.is_empty() {
            let wait = soonest - now;
            return Err(if wait > MAX_WAIT_S {
                ResponsesError::Exhausted
            } else {
                ResponsesError::Busy(wait.max(0.0))
            });
        }
        let payload_chars = instructions.len() + user.len();
        let reservation = match self.ledger.reserve(&order, payload_chars, now) {
            Ok(r) => r,
            Err(wait) => return Err(ResponsesError::Busy(wait.as_secs_f64())),
        };
        let key = reservation.key_idx();
        let body = Self::body(model, effort, instructions, user);
        let (status, headers, text) = self.post(key, &body).await?;
        self.settle(reservation, key, status, &headers, &text)
    }

    /// Waits its own turn rather than handing the job back.
    pub async fn generate(
        &self,
        model: &str,
        effort: &str,
        instructions: &str,
        user: &str,
    ) -> Result<String, ResponsesError> {
        loop {
            match self.generate_now(model, effort, instructions, user).await {
                Err(ResponsesError::Busy(wait)) => {
                    tokio::time::sleep(Duration::from_secs_f64(wait.max(0.05))).await;
                }
                other => return other,
            }
        }
    }

    fn settle(
        &self,
        reservation: Reservation<'_>,
        key: usize,
        status: u16,
        headers: &reqwest::header::HeaderMap,
        text: &str,
    ) -> Result<String, ResponsesError> {
        if status == 401 {
            tracing::warn!(key = %self.fingerprints[key], body = %truncate(text), "responses_key_refused");
            self.park(key, KEY_REFUSED_PARK_S);
            reservation.refused(Quota::default(), now_unix());
            return Err(ResponsesError::Busy(0.0));
        }
        if status == 429 || status == 503 {
            self.refusals.fetch_add(1, Ordering::Relaxed);
            let delay = if status == 503 && text.contains(SPENT) {
                SPENT_PARK_S
            } else {
                retry_after(headers).unwrap_or(THROTTLE_PARK_S)
            };
            tracing::warn!(key = %self.fingerprints[key], status, body = %truncate(text), "responses_unavailable");
            self.park(key, delay);
            reservation.refused(Quota::default(), now_unix());
            return Err(ResponsesError::Busy(0.0));
        }
        if status != 200 {
            reservation.refused(Quota::default(), now_unix());
            tracing::warn!(
                key = %self.fingerprints[key],
                status,
                body = %truncate(text),
                "responses_refused"
            );
            return Err(ResponsesError::Status(status));
        }
        let (answer, usage) = parse_events(text)?;
        self.served[key].fetch_add(1, Ordering::Relaxed);
        if let Some(usage) = usage {
            let [input, cached, cache_write, output] = &self.spent[key];
            input.fetch_add(usage.input, Ordering::Relaxed);
            cached.fetch_add(usage.cached, Ordering::Relaxed);
            cache_write.fetch_add(usage.cache_write, Ordering::Relaxed);
            output.fetch_add(usage.output, Ordering::Relaxed);
        }
        let billed = usage.and_then(|u| u32::try_from(u.input + u.output).ok());
        reservation.settle(Quota::default(), billed, now_unix());
        if answer.trim().is_empty() {
            return Err(ResponsesError::Body("empty answer".to_string()));
        }
        Ok(answer.trim().to_string())
    }

    async fn post(
        &self,
        key: usize,
        body: &Value,
    ) -> Result<(u16, reqwest::header::HeaderMap, String), ResponsesError> {
        let _outstanding = Outstanding::new(&self.in_flight[key]);
        let now = now_unix();
        let at = self.take_turn(key, now);
        if at > now {
            tokio::time::sleep(Duration::from_secs_f64(at - now)).await;
        }
        let response = self
            .http
            .post(&self.urls[key])
            .bearer_auth(&self.keys[key])
            .header("Accept", "text/event-stream")
            .json(body)
            .send()
            .await
            .map_err(|e| ResponsesError::Transport(e.to_string()))?;
        let status = response.status().as_u16();
        let headers = response.headers().clone();
        let text = response
            .text()
            .await
            .map_err(|e| ResponsesError::Transport(e.to_string()))?;
        Ok((status, headers, text))
    }
}

/// The prefix is cached per routing key, so every call carrying the same
/// instructions shares one entry and a prompt variant opens its own.
fn cache_key(instructions: &str) -> String {
    format!(
        "{:016x}",
        xxhash_rust::xxh3::xxh3_64(instructions.as_bytes())
    )
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<f64> {
    headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok())
}

/// The answer text and the tokens billed, out of the event stream. Reasoning is
/// not emitted as text, so what accumulates is the summary alone.
fn parse_events(raw: &str) -> Result<(String, Option<Usage>), ResponsesError> {
    let mut answer = String::new();
    let mut usage = None;
    let mut commentary = std::collections::HashSet::new();
    for line in raw.lines() {
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(payload) else {
            continue;
        };
        match event.get("type").and_then(Value::as_str) {
            // gpt-6-luna at effort none may write its reasoning as a
            // `commentary` message before the answer.
            Some("response.output_item.added") => {
                if event.pointer("/item/phase").and_then(Value::as_str) == Some("commentary") {
                    if let Some(id) = event.pointer("/item/id").and_then(Value::as_str) {
                        commentary.insert(id.to_string());
                    }
                }
            }
            Some("response.output_text.delta") => {
                let item = event.get("item_id").and_then(Value::as_str);
                if item.is_some_and(|id| commentary.contains(id)) {
                    continue;
                }
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    answer.push_str(delta);
                }
            }
            Some("response.completed" | "response.done") => {
                usage = event.pointer("/response/usage").map(|u| {
                    let count = |path: &str| u.pointer(path).and_then(Value::as_u64).unwrap_or(0);
                    Usage {
                        input: count("/input_tokens"),
                        cached: count("/input_tokens_details/cached_tokens"),
                        cache_write: count("/input_tokens_details/cache_write_tokens"),
                        output: count("/output_tokens"),
                    }
                });
            }
            _ => {}
        }
    }
    if answer.is_empty() && usage.is_none() {
        return Err(ResponsesError::Body(truncate(raw)));
    }
    Ok((answer, usage))
}

fn truncate(text: &str) -> String {
    text.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_le_texte_et_le_cout_dans_le_flux() {
        let raw = concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Le salarié \"}\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"conteste.\"}\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":",
            "{\"input_tokens\":5000,\"input_tokens_details\":{\"cached_tokens\":4000,",
            "\"cache_write_tokens\":100},",
            "\"output_tokens\":200,\"total_tokens\":5200}}}\n",
            "data: [DONE]\n"
        );
        let (answer, billed) = parse_events(raw).expect("flux lisible");
        assert_eq!(answer, "Le salarié conteste.");
        assert_eq!(
            billed,
            Some(Usage {
                input: 5000,
                cached: 4000,
                cache_write: 100,
                output: 200
            })
        );
    }

    #[test]
    fn le_message_commentary_ne_passe_pas_dans_le_resume() {
        let raw = concat!(
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"c1\",\"phase\":\"commentary\"}}\n",
            "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"c1\",\"delta\":\"Je dois résumer.\"}\n",
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"m1\",\"phase\":\"final_answer\"}}\n",
            "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"m1\",\"delta\":\"Le salarié conteste.\"}\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":90}}}\n"
        );
        let (answer, _) = parse_events(raw).expect("flux lisible");
        assert_eq!(answer, "Le salarié conteste.");
    }

    #[test]
    fn un_flux_sans_evenement_utile_est_une_erreur() {
        assert!(parse_events("data: {\"type\":\"response.created\"}\n").is_err());
    }

    #[test]
    fn a_key_takes_five_calls_a_second_and_its_own_count_at_once() {
        let key = |fingerprint: &str, in_flight: usize| ResponsesKey {
            fingerprint: fingerprint.to_owned(),
            url: "http://relay".to_owned(),
            key: "k".to_owned(),
            in_flight,
        };
        let client = ResponsesClient::new(vec![key("narrow", 3), key("wide", 8)]).expect("client");
        let now = 1_000.0;
        let turns: Vec<f64> = (0..10).map(|_| client.take_turn(0, now)).collect();
        assert!((turns[9] - turns[0] - 9.0 * GAP_S).abs() < 1e-9);
        let later = now + 10.0;
        let narrow: Vec<_> = (0..3)
            .map(|_| Outstanding::new(&client.in_flight[0]))
            .collect();
        let wide: Vec<_> = (0..3)
            .map(|_| Outstanding::new(&client.in_flight[1]))
            .collect();
        assert_eq!(client.live_order(later).0, vec![1]);
        drop(narrow);
        drop(wide);
        assert_eq!(client.live_order(later).0, vec![0, 1]);
    }

    #[test]
    fn la_cle_de_cache_suit_les_instructions() {
        assert_eq!(cache_key("un prompt"), cache_key("un prompt"));
        assert_ne!(cache_key("un prompt"), cache_key("un autre"));
    }
}
