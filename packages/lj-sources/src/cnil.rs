//! cnil.fr through the egress proxy, one request at a time.

use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::error::{Result, SourceError};

pub const SITE: &str = "https://www.cnil.fr";
pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
pub const PACE: Duration = Duration::from_millis(1_500);
const ATTEMPTS: u32 = 5;

pub enum Fetched {
    Page {
        url: String,
        html: String,
    },
    Gone,
    /// A server error that outlasted the retries.
    Failed(u16),
}

pub struct CnilClient {
    http: reqwest::Client,
    last: Mutex<Option<Instant>>,
}

impl CnilClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "cnil.fr is read through LIBREJUSTICE_EGRESS_PROXY, which is empty".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() > 10 {
                    attempt.error("too many redirects")
                } else if attempt.url().host_str() == Some("www.cnil.fr") {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            http,
            last: Mutex::new(None),
        })
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let mut last = self.last.lock().await;
        for attempt in 1.. {
            if let Some(at) = *last {
                tokio::time::sleep((PACE * attempt).saturating_sub(at.elapsed())).await;
            }
            let sent = self.http.get(url).send().await;
            *last = Some(Instant::now());
            match sent {
                Ok(r) if attempt < ATTEMPTS && r.status().is_server_error() => {
                    tracing::warn!(attempt, status = %r.status(), url, "cnil: request failed, sent again");
                }
                Err(e)
                    if attempt < ATTEMPTS
                        && (e.is_connect() || e.is_timeout() || e.is_request()) =>
                {
                    tracing::warn!(attempt, error = %e, url, "cnil: request failed, sent again");
                }
                sent => return Ok(sent?),
            }
        }
        unreachable!("the attempts loop returns")
    }

    pub async fn sitemap(&self) -> Result<String> {
        Ok(self
            .get(&format!("{SITE}/fr/sitemap.xml"))
            .await?
            .error_for_status()?
            .text()
            .await?)
    }

    /// The page at `path` after its redirects within the site, `Gone` when it answers 404 or 410
    /// or unpublished it.
    pub async fn page(&self, path: &str) -> Result<Fetched> {
        let response = self.get(&format!("{SITE}{path}")).await?;
        // Drupal answers 403 for a node it unpublished; the edge's own refusal carries no
        // X-Generator.
        let drupal = response
            .headers()
            .get("x-generator")
            .is_some_and(|v| v.as_bytes().starts_with(b"Drupal"));
        match response.status().as_u16() {
            404 | 410 => return Ok(Fetched::Gone),
            403 if drupal => return Ok(Fetched::Gone),
            s if s >= 500 => return Ok(Fetched::Failed(s)),
            _ => {}
        }
        let response = response.error_for_status()?;
        let url = response.url().to_string();
        Ok(Fetched::Page {
            url,
            html: response.text().await?,
        })
    }
}
