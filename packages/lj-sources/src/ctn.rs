//! The Code du travail numérique (code.travail.gouv.fr): its sitemap and its pages.

use std::time::Duration;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const SITEMAP: &str = "https://code.travail.gouv.fr/sitemap.xml";
const PACE: Duration = Duration::from_millis(1_500);

pub struct CtnClient {
    http: PacedClient,
}

impl CtnClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            http: PacedClient::new(proxy, "code.travail.gouv.fr")?.paced(PACE),
        })
    }

    pub async fn sitemap(&self) -> Result<String> {
        self.http.text(SITEMAP).await
    }

    /// The page at `url`, `None` once the site answers 404.
    pub async fn page(&self, url: &str) -> Result<Option<String>> {
        self.http
            .send_found(|| self.http.http.get(url))
            .await?
            .map(|body| {
                String::from_utf8(body)
                    .map_err(|e| SourceError::Invalid(format!("{url} is not UTF-8: {e}")))
            })
            .transpose()
    }
}
