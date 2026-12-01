//! The CSSF's site: its sitemaps list each circular's page and the day it was last modified.

use crate::error::Result;
use crate::publisher::PacedClient;

pub const SITE: &str = "https://www.cssf.lu";
const SITEMAPS: &str = "https://www.cssf.lu/wp-sitemap.xml";

pub struct CssfClient {
    paced: PacedClient,
}

impl CssfClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "cssf.lu")?,
        })
    }

    /// Every circular's own French page, with the day it was last modified.
    pub async fn circulars(&self) -> Result<Vec<(String, String)>> {
        let index = self.paced.text(SITEMAPS).await?;
        let mut out = Vec::new();
        for sitemap in index
            .split("<loc>")
            .skip(1)
            .filter_map(|s| s.split_once("</loc>").map(|(loc, _)| loc))
            .filter(|loc| loc.contains("/fr/wp-sitemap-posts-document-"))
        {
            out.extend(lj_parse::cssf_sitemap(&self.paced.text(sitemap).await?));
        }
        Ok(lj_parse::cssf_own_pages(out))
    }

    pub async fn page(&self, url: &str) -> Result<String> {
        self.paced.text(url).await
    }

    /// A file the site serves under `/wp-content/`.
    pub async fn file(&self, path: &str) -> Result<Vec<u8>> {
        let url = format!("{SITE}{path}");
        self.paced.send(|| self.paced.http.get(&url)).await
    }
}
