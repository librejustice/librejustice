//! The BWB: the `wetten.overheid.nl` sitemap, then KOOP's manifests and consolidated states.

use lj_parse::{BwbListed, BwbState};

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const SITEMAP: &str = "https://wetten.overheid.nl/sitemap.xml";
const REPOSITORY: &str = "https://repository.officiele-overheidspublicaties.nl/bwb";

pub struct BwbClient {
    site: PacedClient,
    repository: PacedClient,
}

impl BwbClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            site: PacedClient::new(proxy, "wetten.overheid.nl")?,
            repository: PacedClient::new(proxy, "repository.officiele-overheidspublicaties.nl")?,
        })
    }

    pub fn page_url(id: &str) -> String {
        format!("https://wetten.overheid.nl/{id}/")
    }

    pub async fn listing(&self) -> Result<Vec<BwbListed>> {
        let xml = self.site.text(SITEMAP).await?;
        lj_parse::bwb_sitemap(&xml).map_err(|e| SourceError::Invalid(format!("{SITEMAP}: {e}")))
    }

    pub fn manifest_url(id: &str) -> String {
        format!("{REPOSITORY}/{id}/manifest.xml")
    }

    pub fn wti_url(id: &str) -> String {
        format!("{REPOSITORY}/{id}/{id}.WTI")
    }

    pub fn state_url(id: &str, state: &BwbState) -> String {
        format!("{REPOSITORY}/{id}/{}", state.path)
    }

    /// `None` when KOOP serves none, for a regeling the sitemap lists.
    pub async fn manifest(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let url = Self::manifest_url(id);
        self.repository
            .send_found(|| self.repository.http.get(&url))
            .await
    }

    /// The regeling's WTI's first 32 KB, which list its abbreviations: the whole file also lists
    /// every related regeling, 23 MB for the Algemene wet bestuursrecht.
    pub async fn wti_head(&self, id: &str) -> Result<Vec<u8>> {
        let url = Self::wti_url(id);
        self.repository
            .send(|| {
                self.repository
                    .http
                    .get(&url)
                    .header(reqwest::header::RANGE, "bytes=0-32767")
            })
            .await
    }

    pub async fn state(&self, id: &str, state: &BwbState) -> Result<Vec<u8>> {
        let url = Self::state_url(id, state);
        self.repository
            .send(|| self.repository.http.get(&url))
            .await
    }
}
