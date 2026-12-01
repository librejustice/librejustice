//! The pages and PDFs curated texts were cut from, fetched again to see whether they moved.

use std::time::Instant;

use crate::error::Result;
use crate::publisher::{PacedClient, GIVE_UP_BY};

pub struct CuratedClient {
    paced: PacedClient,
}

impl CuratedClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "curated")?,
        })
    }

    /// The document's bytes, `None` when its host answers 404, asked once: a refusal is
    /// reported this week rather than waited out.
    pub async fn body(&self, url: &str) -> Result<Option<Vec<u8>>> {
        GIVE_UP_BY
            .scope(
                Instant::now(),
                self.paced.send_found(|| self.paced.http.get(url)),
            )
            .await
    }
}
