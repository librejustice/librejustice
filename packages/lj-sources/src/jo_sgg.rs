//! The Journal officiel of Mali's and Mauritania's Secrétariat général du gouvernement, one CMS
//! serving both: each site's listing and each issue's file.

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use lj_parse::{JoSggIssue, JoSite};

use crate::error::Result;
use crate::publisher::PacedClient;

/// On 22-23/11/2026, about 60 requests to sgg-mali.ml five to six seconds apart drew no refusal.
const PACE: Duration = Duration::from_secs(5);

pub struct JoSggClient {
    site: &'static JoSite,
    paced: PacedClient,
}

impl JoSggClient {
    pub fn new(proxy: &str, site: &'static JoSite) -> Result<Self> {
        let host = site.base.trim_start_matches("https://");
        Ok(Self {
            site,
            paced: PacedClient::new(proxy, host)?.paced(PACE),
        })
    }

    /// The issues the listing's first page gives, and with `every_page` those of every page it
    /// leads to.
    pub async fn issues(&self, every_page: bool) -> Result<Vec<JoSggIssue>> {
        let first = format!("{}/{}", self.site.base, self.site.listing);
        let mut queue = VecDeque::from([first.clone()]);
        let mut seen = HashSet::from([first]);
        let mut issues: Vec<JoSggIssue> = Vec::new();
        while let Some(url) = queue.pop_front() {
            let html = self.paced.text(&url).await?;
            for issue in lj_parse::jo_sgg_listing(&html) {
                if !issues.iter().any(|i| i.path == issue.path) {
                    issues.push(issue);
                }
            }
            if every_page {
                for page in lj_parse::jo_sgg_pages(self.site, &html) {
                    if seen.insert(page.clone()) {
                        queue.push_back(page);
                    }
                }
            }
        }
        Ok(issues)
    }

    /// The issue's file, `None` when the site answers 404 or serves something else than a PDF.
    pub async fn pdf(&self, issue: &JoSggIssue) -> Result<Option<Vec<u8>>> {
        let url = issue.url(self.site);
        let Some(body) = self.paced.send_found(|| self.paced.http.get(&url)).await? else {
            tracing::warn!(url, "jo-sgg: the site answers 404 for a listed issue");
            return Ok(None);
        };
        if !body.starts_with(b"%PDF-") {
            tracing::warn!(
                url,
                bytes = body.len(),
                head = String::from_utf8_lossy(&body[..body.len().min(16)]).as_ref(),
                "jo-sgg: refused, the file is no PDF"
            );
            return Ok(None);
        }
        Ok(Some(body))
    }
}
