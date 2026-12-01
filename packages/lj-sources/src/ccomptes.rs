//! ccomptes.fr through the egress proxy: its publications' sitemap, their pages and their PDFs.

use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::error::{Result, SourceError};

const SITEMAP: &str = "https://www.ccomptes.fr/sitemap_publication/sitemap.xml";
pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
pub const PACE: Duration = Duration::from_millis(1_200);
const THROTTLED: Duration = Duration::from_secs(60);
const ATTEMPTS: u32 = 5;

pub struct CcomptesClient {
    http: reqwest::Client,
    last: Mutex<Option<Instant>>,
}

impl CcomptesClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "ccomptes.fr is read through LIBREJUSTICE_EGRESS_PROXY, which is empty".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .build()?;
        Ok(Self {
            http,
            last: Mutex::new(None),
        })
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let mut last = self.last.lock().await;
        let mut rest = PACE;
        for attempt in 1.. {
            if let Some(at) = *last {
                tokio::time::sleep(rest.saturating_sub(at.elapsed())).await;
            }
            let sent = self.http.get(url).send().await;
            *last = Some(Instant::now());
            match sent {
                Ok(r) if attempt < ATTEMPTS && r.status().as_u16() == 429 => {
                    tracing::warn!(attempt, url, "ccomptes: throttled, sent again");
                    rest = THROTTLED * attempt;
                }
                Ok(r) if attempt < ATTEMPTS && r.status().is_server_error() => {
                    tracing::warn!(attempt, status = %r.status(), url, "ccomptes: request failed, sent again");
                    rest = PACE * (attempt + 1);
                }
                Err(e)
                    if attempt < ATTEMPTS
                        && (e.is_connect() || e.is_timeout() || e.is_request()) =>
                {
                    tracing::warn!(attempt, error = %e, url, "ccomptes: request failed, sent again");
                    rest = PACE * (attempt + 1);
                }
                sent => return Ok(sent?),
            }
        }
        unreachable!("the attempts loop returns")
    }

    pub async fn sitemap(&self) -> Result<String> {
        Ok(self.get(SITEMAP).await?.error_for_status()?.text().await?)
    }

    /// `None` when the site no longer holds the page.
    pub async fn page(&self, url: &str) -> Result<Option<String>> {
        let response = self.get(url).await?;
        if matches!(response.status().as_u16(), 403 | 404 | 410) {
            return Ok(None);
        }
        Ok(Some(response.error_for_status()?.text().await?))
    }

    /// `None` when the site no longer holds the file.
    pub async fn file(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let response = self.get(url).await?;
        if matches!(response.status().as_u16(), 403 | 404 | 410) {
            return Ok(None);
        }
        Ok(Some(response.error_for_status()?.bytes().await?.to_vec()))
    }
}
