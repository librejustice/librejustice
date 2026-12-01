//! Togo's Journal officiel from the API of jo.gouv.tg: its issues, each with the acts its index
//! names and the text the site's OCR read, and each issue's file.

use std::time::Duration;

use lj_parse::JoTgIssue;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const API: &str = "https://odoo.jo.gouv.tg/api/journal-officiel";
/// On 23/11/2026, 38 listing pages, 330 act pages and 120 other requests five seconds apart drew
/// no refusal.
const PACE: Duration = Duration::from_secs(5);
const PAGE: usize = 100;

pub struct JoTgClient {
    paced: PacedClient,
}

impl JoTgClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "jo.gouv.tg")?.paced(PACE),
        })
    }

    /// Every published issue, newest first, each with the ten first acts its index names.
    pub async fn issues(&self) -> Result<Vec<JoTgIssue>> {
        let mut out: Vec<JoTgIssue> = Vec::new();
        loop {
            let url = format!(
                "{API}/journals?state=published&limit={PAGE}&offset={}",
                out.len()
            );
            let listing = lj_parse::jo_tg_listing(&self.paced.text(&url).await?)
                .map_err(|e| SourceError::Invalid(format!("{url}: {e}")))?;
            let read = listing.issues.len();
            out.extend(listing.issues);
            if read == 0 || out.len() >= listing.total {
                return Ok(out);
            }
        }
    }

    /// The issue with every act its index names.
    pub async fn issue(&self, id: u64) -> Result<JoTgIssue> {
        let url = format!("{API}/journals/{id}");
        lj_parse::jo_tg_issue(&self.paced.text(&url).await?)
            .map_err(|e| SourceError::Invalid(format!("{url}: {e}")))
    }

    /// The issue's file, `None` when the site answers 404.
    pub async fn pdf(&self, id: u64) -> Result<Option<Vec<u8>>> {
        let url = format!("{API}/journals/{id}/pdf/download");
        let body = self.paced.send_found(|| self.paced.http.get(&url)).await?;
        Ok(body.and_then(|b| crate::pdf::served(&url, b)))
    }
}
