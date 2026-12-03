//! The administrative courts' open-data search API.

use std::time::Duration;

use crate::error::Result;
use crate::publisher::PacedClient;

const BASE: &str = "https://opendata.justice-administrative.fr/recherche/api";
const PACE: Duration = Duration::from_millis(1_500);
/// The most results one listing page holds.
const PAGE: usize = 10_000;
/// The last segment of a decision's address.
const NO_SECOND_VALUE: &str = "bm9TZWNvbmR2YWx1ZQ==";

/// The two kinds a listing takes, `Décision` percent-encoded.
pub const OPENDATA_KINDS: [&str; 2] = ["D%C3%A9cision", "Ordonnance"];

pub struct OpendataApiClient {
    http: PacedClient,
}

impl OpendataApiClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            http: PacedClient::new(proxy, "opendata.justice-administrative.fr")?.paced(PACE),
        })
    }

    /// What `court` read of `kind` from `from` to `to`, `YYYY-MM-DD`, without the texts.
    pub async fn listing(&self, court: &str, kind: &str, from: &str, to: &str) -> Result<Vec<u8>> {
        let url =
            format!("{BASE}/Date_Checkbox/openData/Date_Lecture/{kind}/{from}/{to}/{court}/{PAGE}");
        self.http.send(|| self.http.http.get(&url)).await
    }

    /// Every court's decision filed as `file`, `DTA_2115027_20220630.xml`, with its text.
    pub async fn decision(&self, file: &str) -> Result<Vec<u8>> {
        let id = file.strip_suffix(".xml").unwrap_or(file);
        let url = format!("{BASE}/elastic/decisions/{id}/{NO_SECOND_VALUE}");
        self.http.send(|| self.http.http.get(&url)).await
    }
}
