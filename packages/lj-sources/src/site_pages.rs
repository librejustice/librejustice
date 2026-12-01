//! A publisher's pages by their path under its root, as served, for the sites kept whole in the cache.

use crate::error::Result;
use crate::publisher::PacedClient;

pub struct SitePages {
    paced: PacedClient,
    root: &'static str,
}

impl SitePages {
    pub fn new(proxy: &str, publisher: &'static str, root: &'static str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, publisher)?,
            root,
        })
    }

    /// The page's bytes, `None` when the site answers 404.
    pub async fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let url = format!("{}{path}", self.root);
        self.paced.send_found(|| self.paced.http.get(&url)).await
    }
}
