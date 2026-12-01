//! Senegal's Journal officiel: its listing by year on archives.sn, each issue's file on
//! Vie-Publique.sn, the portal archives.sn reads its documents from.

use std::time::Duration;

use lj_parse::JorsIssue;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

/// Vie-Publique.sn's own listing ignores the year it is asked for.
const LISTING: &str = "https://www.archives.sn/docs/journal-officiel";
/// On 22/11/2026, 511 listing pages three seconds apart and about 400 requests to Vie-Publique.sn
/// six seconds apart drew no refusal.
const PACE: Duration = Duration::from_secs(6);

pub struct JorsClient {
    paced: PacedClient,
}

impl JorsClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "www.vie-publique.sn")?.paced(PACE),
        })
    }

    /// The issues of `year`, every listing page read, each issue once.
    pub async fn issues(&self, year: i32) -> Result<Vec<JorsIssue>> {
        let mut out: Vec<JorsIssue> = Vec::new();
        let mut page = 1;
        loop {
            let url = format!("{LISTING}?year={year}&page={page}");
            let listing = lj_parse::jors_listing(&self.paced.text(&url).await?)
                .map_err(|e| SourceError::Invalid(format!("{url}: {e}")))?;
            let read = listing.issues.len();
            for issue in listing.issues {
                if !out.iter().any(|o| o.id == issue.id) {
                    out.push(issue);
                }
            }
            if read == 0 || page * read >= listing.total {
                return Ok(out);
            }
            page += 1;
        }
    }

    /// The issue's file, `None` when it has none or the site answers 404.
    pub async fn pdf(&self, issue: &JorsIssue) -> Result<Option<Vec<u8>>> {
        let Some(url) = issue.pdf_url() else {
            return Ok(None);
        };
        let body = self.paced.send_found(|| self.paced.http.get(&url)).await?;
        Ok(body.and_then(|b| crate::pdf::served(&url, b)))
    }
}
