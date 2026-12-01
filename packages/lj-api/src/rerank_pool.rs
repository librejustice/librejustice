//! The rerank's keys, grouped by the account whose rate limit they share, one lane
//! each: a search is admitted whole on a lane with room, or goes without the rerank.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use lj_llm::mistral::{CallTag, MistralClient, MistralError};
use opentelemetry::KeyValue;

use crate::error::ApiError;

const MINUTE: Duration = Duration::from_secs(60);

/// Tokens a byte of prompt bills, until a served call has said.
const SEED_TOKENS_PER_BYTE: f64 = 0.16;

/// Attempts of one call when a key is refused, each on another key of the account.
const KEY_ATTEMPTS: usize = 3;

/// A patient caller's wait after a refusal, the bench's.
const PATIENT_WAIT: Duration = Duration::from_secs(5);
const PATIENT_ATTEMPTS: usize = 30;

/// What an account may spend in a minute.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub tokens: u64,
    pub requests: u64,
}

impl Limits {
    pub const UNMETERED: Limits = Limits {
        tokens: u64::MAX / 4,
        requests: u64::MAX / 4,
    };
}

/// One account's spend over the last minute, and what admitted searches still hold.
#[derive(Debug, Default)]
struct Window {
    spent: VecDeque<(Instant, u64, u64)>,
    held_tokens: u64,
    held_requests: u64,
}

impl Window {
    fn spent(&mut self, now: Instant) -> (u64, u64) {
        while self
            .spent
            .front()
            .is_some_and(|(at, _, _)| *at + MINUTE <= now)
        {
            self.spent.pop_front();
        }
        self.spent
            .iter()
            .fold((0, 0), |(t, r), (_, tokens, requests)| {
                (t + tokens, r + requests)
            })
    }

    /// Tokens and requests the account can still pay now.
    fn room(&mut self, limits: Limits, now: Instant) -> (u64, u64) {
        let (tokens, requests) = self.spent(now);
        (
            limits.tokens.saturating_sub(tokens + self.held_tokens),
            limits
                .requests
                .saturating_sub(requests + self.held_requests),
        )
    }

    fn book(&mut self, tokens: u64, requests: u64, now: Instant) {
        if tokens > 0 || requests > 0 {
            self.spent.push_back((now, tokens, requests));
        }
    }

    /// Holds `tokens` and `requests` if the account can pay them now.
    fn hold(&mut self, limits: Limits, tokens: u64, requests: u64, now: Instant) -> bool {
        let (free_tokens, free_requests) = self.room(limits, now);
        if free_tokens < tokens || free_requests < requests {
            return false;
        }
        self.held_tokens += tokens;
        self.held_requests += requests;
        true
    }

    fn release(&mut self, tokens: u64, requests: u64) {
        self.held_tokens = self.held_tokens.saturating_sub(tokens);
        self.held_requests = self.held_requests.saturating_sub(requests);
    }

    /// A refusal holds the account spent for the rest of the minute.
    fn fill(&mut self, limits: Limits, now: Instant) {
        let (tokens, _) = self.room(limits, now);
        self.book(tokens, 0, now);
    }
}

/// The keys of one account, and its budget.
pub struct Lane {
    /// Names the account in logs and metrics.
    pub label: String,
    client: MistralClient,
    limits: Limits,
    window: Arc<Mutex<Window>>,
    tokens_per_byte: Arc<Mutex<f64>>,
}

impl Lane {
    fn estimate(&self, bytes: usize) -> u64 {
        let ratio = *self.tokens_per_byte.lock().expect("ratio mutex");
        (bytes as f64 * ratio).ceil() as u64
    }

    fn learn(&self, bytes: usize, billed: u64) {
        if bytes == 0 || billed == 0 {
            return;
        }
        let mut ratio = self.tokens_per_byte.lock().expect("ratio mutex");
        *ratio = *ratio * 0.8 + billed as f64 / bytes as f64 * 0.2;
    }

    fn window(&self) -> std::sync::MutexGuard<'_, Window> {
        self.window.lock().expect("window mutex")
    }

    fn live(&self) -> bool {
        self.client.live_key_count() > 0
    }
}

/// The lanes of the pool as it stands.
pub struct Lanes {
    lanes: Vec<Arc<Lane>>,
    next: AtomicUsize,
}

/// Why a search goes without the rerank.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No account of the pool has a live key.
    NoKey,
    /// Every account is spent for the minute.
    NoRoom,
}

impl Refusal {
    pub fn as_str(&self) -> &'static str {
        match self {
            Refusal::NoKey => "no_key",
            Refusal::NoRoom => "no_room",
        }
    }
}

impl Lanes {
    /// Admits `calls` calls of `bytes` bytes of prompt in all on the account with the
    /// most tokens left, held there until the grant is dropped.
    pub fn admit(&self, calls: usize, bytes: usize) -> Result<Grant, Refusal> {
        self.admit_at(calls, bytes, Instant::now(), false)
    }

    /// Same, waiting for room, and a refused call waits and goes again: the bench's.
    pub async fn admit_patient(&self, calls: usize, bytes: usize) -> Result<Grant, Refusal> {
        loop {
            match self.admit_at(calls, bytes, Instant::now(), true) {
                Err(Refusal::NoRoom) => tokio::time::sleep(Duration::from_secs(1)).await,
                admitted => return admitted,
            }
        }
    }

    fn admit_at(
        &self,
        calls: usize,
        bytes: usize,
        now: Instant,
        patient: bool,
    ) -> Result<Grant, Refusal> {
        let n = self.lanes.len();
        let start = self.next.fetch_add(1, Relaxed);
        let mut best: Option<(u64, &Arc<Lane>)> = None;
        let mut live = false;
        for k in 0..n {
            let lane = &self.lanes[(start + k) % n];
            if !lane.live() {
                continue;
            }
            live = true;
            let (tokens, requests) = lane.window().room(lane.limits, now);
            if tokens >= lane.estimate(bytes)
                && requests >= calls as u64
                && best.is_none_or(|(most, _)| tokens > most)
            {
                best = Some((tokens, lane));
            }
        }
        let Some((_, lane)) = best else {
            return Err(if live {
                Refusal::NoRoom
            } else {
                Refusal::NoKey
            });
        };
        let tokens = lane.estimate(bytes);
        let requests = calls as u64;
        if !lane.window().hold(lane.limits, tokens, requests, now) {
            return Err(Refusal::NoRoom);
        }
        Ok(Grant {
            lane: Arc::clone(lane),
            held: Mutex::new((tokens, requests)),
            billed: AtomicU64::new(0),
            patient,
        })
    }

    /// Keys refused since the last drain, to park in the base.
    pub fn drain_spent(&self) -> Vec<(String, u16)> {
        self.lanes
            .iter()
            .flat_map(|lane| lane.client.drain_spent_fingerprints())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.lanes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lanes.is_empty()
    }
}

/// A search admitted on one account: its calls go out on that account's keys and are
/// counted against its budget.
pub struct Grant {
    lane: Arc<Lane>,
    /// Tokens and requests still held for calls not yet made.
    held: Mutex<(u64, u64)>,
    billed: AtomicU64,
    patient: bool,
}

/// One call in flight. Dropped unsettled, the deadline having cut it, it books its
/// estimate: the call left, and the account pays for it.
struct Ticket<'a> {
    lane: &'a Lane,
    tokens: u64,
    settled: bool,
}

impl Ticket<'_> {
    fn settle(mut self, tokens: u64, requests: u64) {
        self.lane.window().book(tokens, requests, Instant::now());
        self.settled = true;
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.lane.window().book(self.tokens, 1, Instant::now());
        }
    }
}

impl Grant {
    /// A grant on a client of its own, unmetered and patient: the benches'.
    pub fn unmetered(client: MistralClient, label: &str) -> Grant {
        Grant {
            lane: Arc::new(Lane {
                label: label.to_string(),
                client,
                limits: Limits::UNMETERED,
                window: Arc::default(),
                tokens_per_byte: Arc::new(Mutex::new(SEED_TOKENS_PER_BYTE)),
            }),
            held: Mutex::new((0, 0)),
            billed: AtomicU64::new(0),
            patient: true,
        }
    }

    pub fn lane(&self) -> &str {
        &self.lane.label
    }

    /// Tokens the grant's calls billed so far.
    pub fn billed(&self) -> u64 {
        self.billed.load(Relaxed)
    }

    /// Holds one more call of `bytes` if the account can pay it now: a hedge leaves
    /// only on room.
    pub fn try_more(&self, bytes: usize) -> bool {
        let tokens = self.lane.estimate(bytes);
        let lane = &self.lane;
        if !lane.window().hold(lane.limits, tokens, 1, Instant::now()) {
            return false;
        }
        let mut held = self.held.lock().expect("held mutex");
        held.0 += tokens;
        held.1 += 1;
        true
    }

    /// Takes one call's share out of the hold; the call books what it spends.
    fn draw(&self, tokens: u64) {
        let mut held = self.held.lock().expect("held mutex");
        let (t, r) = (tokens.min(held.0), 1.min(held.1));
        held.0 -= t;
        held.1 -= r;
        self.lane.window().release(t, r);
    }

    /// One call at temperature 0 on the account's keys. A refused key passes the call
    /// to the next; a refusal of the account loses it, the account being spent.
    pub async fn call(&self, system: &str, user: &str) -> Result<String, ApiError> {
        let lane = &*self.lane;
        let bytes = system.len() + user.len();
        let estimate = lane.estimate(bytes);
        self.draw(estimate);
        let attempts = if self.patient {
            PATIENT_ATTEMPTS
        } else {
            KEY_ATTEMPTS
        };
        let mut last = String::new();
        for _ in 0..attempts {
            let ticket = Ticket {
                lane,
                tokens: estimate,
                settled: false,
            };
            match lane.client.chat_now(system, user, None).await {
                Ok(reply) => {
                    let billed = reply.billed.map_or(estimate, u64::from);
                    ticket.settle(billed, 1);
                    lane.learn(bytes, billed);
                    self.billed.fetch_add(billed, Relaxed);
                    tokens_counter().add(billed, &[KeyValue::new("lane", lane.label.clone())]);
                    return Ok(reply.text);
                }
                Err(MistralError::Status(code @ (401 | 402))) => {
                    ticket.settle(0, 0);
                    last = code.to_string();
                }
                Err(MistralError::Status(429)) => {
                    ticket.settle(0, 1);
                    lane.window().fill(lane.limits, Instant::now());
                    refused_counter().add(1, &[KeyValue::new("lane", lane.label.clone())]);
                    tracing::warn!(lane = %lane.label, "rerank account refused a call, held spent for the minute");
                    if !self.patient {
                        return Err(ApiError::Internal("mistral: status 429".into()));
                    }
                    last = "429".into();
                    tokio::time::sleep(PATIENT_WAIT).await;
                }
                Err(MistralError::Busy(wait)) => {
                    ticket.settle(0, 0);
                    if !self.patient {
                        return Err(ApiError::Internal(format!(
                            "mistral: keys busy for {wait:.1}s"
                        )));
                    }
                    last = "busy".into();
                    tokio::time::sleep(Duration::from_secs_f64(wait)).await;
                }
                Err(MistralError::Status(code)) => {
                    ticket.settle(0, 1);
                    return Err(ApiError::Internal(format!("mistral: status {code}")));
                }
                Err(err) => {
                    drop(ticket);
                    return Err(ApiError::Internal(err.to_string()));
                }
            }
        }
        Err(ApiError::Internal(format!(
            "mistral: {attempts} attempts on {} ({last})",
            lane.label
        )))
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        let (tokens, requests) = *self.held.lock().expect("held mutex");
        self.lane.window().release(tokens, requests);
    }
}

fn tokens_counter() -> opentelemetry::metrics::Counter<u64> {
    lj_telemetry::meter()
        .u64_counter("search.rerank.tokens")
        .with_description("Tokens the rerank's calls billed, by account.")
        .build()
}

fn refused_counter() -> opentelemetry::metrics::Counter<u64> {
    lj_telemetry::meter()
        .u64_counter("search.rerank.refused")
        .with_description("Rerank calls an account refused on its rate limit, by account.")
        .build()
}

/// The rerank's pool, read from the base and rebuilt when its keys move.
pub struct RerankPool {
    pool: String,
    accounts: Vec<String>,
    egress_proxy: String,
    tag: Option<CallTag>,
    model: String,
    limits: Limits,
    /// Each account's window, kept across rebuilds, which do not hand back the minute
    /// an account already spent.
    windows: Mutex<HashMap<String, Arc<Mutex<Window>>>>,
    tokens_per_byte: Arc<Mutex<f64>>,
    held: Mutex<Option<(Vec<String>, Arc<Lanes>)>>,
}

impl RerankPool {
    pub fn new(
        pool: &str,
        accounts: &[String],
        egress_proxy: &str,
        tag: Option<CallTag>,
        model: &str,
        limits: Limits,
    ) -> Self {
        Self {
            pool: pool.to_string(),
            accounts: accounts.to_vec(),
            egress_proxy: egress_proxy.to_string(),
            tag,
            model: model.to_string(),
            limits,
            windows: Mutex::new(HashMap::new()),
            tokens_per_byte: Arc::new(Mutex::new(SEED_TOKENS_PER_BYTE)),
            held: Mutex::new(None),
        }
    }

    /// The lanes as the pool stands, `None` when it holds no usable key.
    pub async fn lanes(
        &self,
        repo: &lj_store::repository::DecisionRepository<'_>,
    ) -> Option<Arc<Lanes>> {
        let live = match repo.pool_fingerprints(&self.pool).await {
            Ok(live) => live,
            Err(err) => {
                tracing::warn!(error = %err, pool = %self.pool, "reading the rerank pool");
                return None;
            }
        };
        if let Some((seen, lanes)) = self.held.lock().expect("held mutex").as_ref() {
            if *seen == live {
                return (!lanes.is_empty()).then(|| Arc::clone(lanes));
            }
        }
        let credentials = match repo.credentials(&self.pool).await {
            Ok(credentials) => credentials,
            Err(err) => {
                tracing::warn!(error = %err, pool = %self.pool, "reading the rerank pool keys");
                return None;
            }
        };
        let lanes = Arc::new(self.build(credentials));
        let keys = live.len();
        tracing::info!(pool = %self.pool, keys, accounts = lanes.len(), "rerank pool rebuilt");
        *self.held.lock().expect("held mutex") = Some((live, Arc::clone(&lanes)));
        (!lanes.is_empty()).then_some(lanes)
    }

    fn build(&self, credentials: Vec<lj_store::repository::Credential>) -> Lanes {
        let mut by_account: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
        for credential in credentials {
            let account = credential.account.clone().unwrap_or_default();
            if !self.accounts.is_empty() && !self.accounts.contains(&account) {
                continue;
            }
            let Some(key) = credential.api_key() else {
                continue;
            };
            let entry = by_account
                .entry(account)
                .or_insert_with(|| (credential.tenant.clone(), Vec::new()));
            if credential.tenant < entry.0 {
                entry.0 = credential.tenant.clone();
            }
            entry.1.push(key.to_string());
        }
        let mut windows = self.windows.lock().expect("windows mutex");
        let lanes = by_account
            .into_iter()
            .filter_map(|(account, (label, keys))| {
                let client = MistralClient::new(keys, self.model.clone())
                    .and_then(|client| {
                        let tag = self.tag.as_ref().context("LIBREJUSTICE_MISTRAL_CALL_TAG is unset")?;
                        client.tagged(&self.egress_proxy, tag)
                    })
                    .inspect_err(|err| {
                        tracing::warn!(error = %err, lane = %label, "rerank account left out")
                    })
                    .ok()?;
                Some(Arc::new(Lane {
                    label,
                    client,
                    limits: self.limits,
                    window: Arc::clone(windows.entry(account).or_default()),
                    tokens_per_byte: Arc::clone(&self.tokens_per_byte),
                }))
            })
            .collect();
        Lanes {
            lanes,
            next: AtomicUsize::new(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits {
        tokens: 30_000,
        requests: 45,
    };

    #[test]
    fn a_hold_counts_until_released() {
        let t = Instant::now();
        let mut w = Window::default();
        assert!(w.hold(LIMITS, 20_000, 15, t));
        assert_eq!(w.room(LIMITS, t), (10_000, 30));
        assert!(!w.hold(LIMITS, 20_000, 15, t));
        w.release(20_000, 15);
        assert!(w.hold(LIMITS, 20_000, 15, t));
    }

    #[test]
    fn a_spend_comes_back_a_minute_after_it_was_booked() {
        let t = Instant::now();
        let mut w = Window::default();
        w.book(25_000, 15, t);
        assert_eq!(w.room(LIMITS, t + Duration::from_secs(59)), (5_000, 30));
        assert_eq!(w.room(LIMITS, t + MINUTE), (30_000, 45));
    }

    #[test]
    fn a_refusal_spends_what_is_left_for_a_minute() {
        let t = Instant::now();
        let mut w = Window::default();
        w.book(10_000, 5, t);
        w.fill(LIMITS, t + Duration::from_secs(30));
        assert_eq!(w.room(LIMITS, t + Duration::from_secs(31)).0, 0);
        assert_eq!(w.room(LIMITS, t + MINUTE).0, 10_000);
        assert_eq!(w.room(LIMITS, t + Duration::from_secs(90)).0, LIMITS.tokens);
    }

    fn lanes(spent: &[u64]) -> Lanes {
        let t = Instant::now();
        Lanes {
            lanes: spent
                .iter()
                .enumerate()
                .map(|(i, spent)| {
                    let mut window = Window::default();
                    window.book(*spent, 0, t);
                    Arc::new(Lane {
                        label: format!("lane{i}"),
                        client: MistralClient::new(vec!["k".into()], "m".into()).unwrap(),
                        limits: LIMITS,
                        window: Arc::new(Mutex::new(window)),
                        tokens_per_byte: Arc::new(Mutex::new(1.0)),
                    })
                })
                .collect(),
            next: AtomicUsize::new(0),
        }
    }

    #[test]
    fn a_search_goes_to_the_account_with_most_room() {
        let l = lanes(&[20_000, 5_000, 12_000]);
        assert_eq!(l.admit(15, 8_000).unwrap().lane(), "lane1");
    }

    #[test]
    fn a_search_no_account_can_pay_goes_without() {
        let l = lanes(&[25_000, 24_000]);
        assert_eq!(l.admit(15, 8_000).err(), Some(Refusal::NoRoom));
    }

    #[test]
    fn a_dropped_grant_gives_back_what_its_calls_did_not_spend() {
        let l = lanes(&[0]);
        let grant = l.admit(15, 20_000).unwrap();
        assert_eq!(l.admit(15, 20_000).err(), Some(Refusal::NoRoom));
        drop(grant);
        assert!(l.admit(15, 20_000).is_ok());
    }

    #[test]
    fn a_hedge_leaves_only_on_room() {
        let l = lanes(&[0]);
        let grant = l.admit(1, 25_000).unwrap();
        assert!(grant.try_more(4_000));
        assert!(!grant.try_more(4_000));
    }
}
