//! The Belgian Conseil d'État (`raadvst-consetat.be`): its search of the arrêts by language and
//! year, and each arrêt's PDF in a language, one request at a time.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lj_parse::{
    parse_raadvst_listing, raadvst_year_counts, RaadvstLanguage, RaadvstListing, RAADVST_BASE_URL,
};
use tokio::sync::Mutex;

use crate::error::{Result, SourceError};

pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
/// The shortest wait between two requests; an answer slower than half of it doubles into the wait.
const PACE: Duration = Duration::from_secs(1);
/// The documents a page of the search holds, the most it serves.
pub const PER_PAGE: usize = 50;
/// The pauses before a request is sent again after a transport error; a refusal is not sent again.
const RETRY_PAUSES: [Duration; 3] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
];

pub struct RaadvstClient {
    http: reqwest::Client,
    /// When the last request left, and the wait before the next.
    last: Mutex<Option<(Instant, Duration)>>,
    sent: AtomicUsize,
}

impl RaadvstClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "raadvst-consetat.be is read through LIBREJUSTICE_EGRESS_PROXY, which is empty"
                    .into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            http,
            last: Mutex::new(None),
            sent: AtomicUsize::new(0),
        })
    }

    /// The requests sent so far.
    pub fn sent(&self) -> usize {
        self.sent.load(Ordering::Relaxed)
    }

    /// One request at a time, [`PACE`] or twice the last answer after the previous. A 401, 403,
    /// 429 or 503 is a refusal that stops the caller; a 404 is `None`.
    async fn get(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let mut last = self.last.lock().await;
        let mut pauses = RETRY_PAUSES.iter();
        loop {
            if let Some((at, wait)) = *last {
                tokio::time::sleep(wait.saturating_sub(at.elapsed())).await;
            }
            let at = Instant::now();
            let sent = self.http.get(url).send().await;
            self.sent.fetch_add(1, Ordering::Relaxed);
            let read = match sent {
                Ok(response) => match response.status().as_u16() {
                    status @ (401 | 403 | 429 | 503) => {
                        return Err(SourceError::Invalid(format!(
                            "raadvst-consetat.be refuses with {status} on {url}"
                        )))
                    }
                    404 => {
                        *last = Some((at, PACE.max(at.elapsed() * 2)));
                        return Ok(None);
                    }
                    _ => response.error_for_status()?.bytes().await,
                },
                Err(e) => Err(e),
            };
            *last = Some((at, PACE.max(at.elapsed() * 2)));
            match read {
                Ok(bytes) => return Ok(Some(bytes.to_vec())),
                Err(e) => match pauses.next() {
                    Some(pause) if !e.is_builder() => {
                        tracing::warn!(url, error = %e, pause_s = pause.as_secs(), "raadvst-consetat.be: transport error, sent again after a pause");
                        tokio::time::sleep(*pause).await;
                    }
                    _ => return Err(e.into()),
                },
            }
        }
    }

    async fn page(&self, query: &str) -> Result<String> {
        let url = format!("{RAADVST_BASE_URL}/fr/recherche/arrets?{query}");
        let bytes = self.get(&url).await?.ok_or_else(|| {
            SourceError::Invalid(format!("raadvst-consetat.be answers 404 on {url}"))
        })?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The documents of the arrêts given in `language`, by year.
    pub async fn years(&self, language: RaadvstLanguage) -> Result<Vec<(u16, usize)>> {
        let query = format!("language={}", language.short());
        let years = raadvst_year_counts(&self.page(&query).await?);
        if years.is_empty() {
            return Err(SourceError::Invalid(format!(
                "raadvst-consetat.be: no year counts for {query}"
            )));
        }
        Ok(years)
    }

    /// Page `page`, from 1, of the documents of the arrêts given in `language` in `year`, oldest
    /// first, so that an arrêt published meanwhile moves no document to another page.
    pub async fn listing(
        &self,
        language: RaadvstLanguage,
        year: u16,
        page: usize,
    ) -> Result<RaadvstListing> {
        let query = format!(
            "language={}&year={year}&sort=date_asc&pageSize={PER_PAGE}&page={page}",
            language.short()
        );
        match parse_raadvst_listing(&self.page(&query).await?) {
            Some(Ok(listing)) => Ok(listing),
            Some(Err(unknown)) => Err(SourceError::Invalid(format!(
                "raadvst-consetat.be: {query} links {}, of no language the site serves",
                unknown.0
            ))),
            None => Err(SourceError::Invalid(format!(
                "raadvst-consetat.be: {query} is no page of the search"
            ))),
        }
    }

    /// A document's PDF, `None` when the site no longer has it.
    pub async fn pdf(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let url = format!("{RAADVST_BASE_URL}{path}");
        let Some(bytes) = self.get(&url).await? else {
            return Ok(None);
        };
        if !bytes.starts_with(b"%PDF") {
            return Err(SourceError::Invalid(format!(
                "raadvst-consetat.be serves no PDF on {url}"
            )));
        }
        Ok(Some(bytes))
    }
}
