//! The International Court of Justice's site through the egress proxy: its HTML pages only.

use std::time::Duration;

use crate::error::Result;
use crate::publisher::PacedClient;

const BASE: &str = "https://www.icj-cij.org";
const PACE: Duration = Duration::from_millis(1_500);

pub struct IcjClient {
    http: PacedClient,
}

impl IcjClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            http: PacedClient::new(proxy, "www.icj-cij.org")?.paced(PACE),
        })
    }

    /// The page at `path`, `/case/143`.
    pub async fn page(&self, path: &str) -> Result<String> {
        self.http.text(&format!("{BASE}{path}")).await
    }
}
