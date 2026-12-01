//! The documenthèque of Benin's Secrétariat général du Gouvernement: its listings of laws and
//! ordinances, newest first, and each document's PDF.

use std::time::Duration;

use lj_parse::{SggBjDoc, SggBjKind};

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const SITE: &str = "https://sgg.gouv.bj";
/// On 22-23/11/2026, 1,754 listing pages six seconds apart and about 50 PDFs drew no refusal.
const PACE: Duration = Duration::from_secs(4);

pub struct SggBjClient {
    paced: PacedClient,
}

impl SggBjClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "sgg.gouv.bj")?.paced(PACE),
        })
    }

    /// The documents of a listing page, counted from 1, none past the last.
    pub async fn page(&self, kind: SggBjKind, page: usize) -> Result<Vec<SggBjDoc>> {
        let url = format!("{SITE}/documentheque/{}/{page}/", kind.listing());
        lj_parse::sgg_bj_listing(&self.paced.text(&url).await?, kind)
            .map_err(|e| SourceError::Invalid(format!("{url}: {e}")))
    }

    /// The document's PDF, `None` when the site answers 404.
    pub async fn pdf(&self, slug: &str) -> Result<Option<Vec<u8>>> {
        let url = Self::download_url(slug);
        self.paced.send_found(|| self.paced.http.get(&url)).await
    }

    pub fn page_url(slug: &str) -> String {
        format!("{SITE}/doc/{slug}/")
    }

    pub fn download_url(slug: &str) -> String {
        format!("{SITE}/doc/{slug}/download")
    }
}
