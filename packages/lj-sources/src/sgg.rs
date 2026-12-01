//! Morocco's Bulletin officiel on the Secrétariat général du gouvernement's site.

use std::time::Duration;

use lj_parse::BoIssue;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

/// The site negotiates TLS 1.2 CBC suites only, which rustls lacks, and serves the same pages
/// over plain HTTP.
const SITE: &str = "http://www.sgg.gov.ma";
/// About 70 requests two seconds apart brought a 503 then dropped connections; one every four
/// seconds held for 230.
const PACE: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoEdition {
    /// The « traduction officielle ».
    French,
    /// The general edition, the authentic text.
    Arabic,
}

impl BoEdition {
    pub fn parse(s: &str) -> std::result::Result<Self, String> {
        match s {
            "fr" => Ok(Self::French),
            "ar" => Ok(Self::Arabic),
            _ => Err(format!("{s}: fr or ar")),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::French => "fr",
            Self::Arabic => "ar",
        }
    }

    /// The list page, its module and its tab.
    fn list(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::French => ("/BulletinOfficiel.aspx", "2873", "775"),
            Self::Arabic => ("/arabe/BulletinOfficiel.aspx", "3111", "847"),
        }
    }
}

pub struct SggClient {
    paced: PacedClient,
}

impl SggClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::with_cookies(proxy, "www.sgg.gov.ma")?.paced(PACE),
        })
    }

    /// Every issue of `edition`, as its list page loads them.
    pub async fn issues(&self, edition: BoEdition) -> Result<Vec<BoIssue>> {
        let (page, module, tab) = edition.list();
        let html = self.paced.text(&format!("{SITE}{page}")).await?;
        let token = lj_parse::sgg_request_token(&html)
            .ok_or_else(|| SourceError::Invalid(format!("{page}: no request token")))?;
        let url = format!("{SITE}/DesktopModules/MVC/TableListBO/BO/AjaxMethod");
        let body = self
            .paced
            .send(|| {
                self.paced
                    .http
                    .get(&url)
                    .header("ModuleId", module)
                    .header("TabId", tab)
                    .header("RequestVerificationToken", &token)
                    .header("X-Requested-With", "XMLHttpRequest")
            })
            .await?;
        let json = String::from_utf8(body)
            .map_err(|e| SourceError::Invalid(format!("{url} is not UTF-8: {e}")))?;
        lj_parse::sgg_issues(&json).map_err(|e| SourceError::Invalid(format!("{url}: {e}")))
    }

    /// The issue's PDF, `None` when the SGG lists an issue it answers 404 for.
    pub async fn pdf(&self, issue: &BoIssue) -> Result<Option<Vec<u8>>> {
        let url = issue.url.replacen("https://", "http://", 1);
        let body = self.paced.send_found(|| self.paced.http.get(&url)).await?;
        Ok(body.and_then(|b| crate::pdf::served(&url, b)))
    }
}
