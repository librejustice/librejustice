//! The codes the Tunisian Ministry of Justice serves on justice.gov.tn, one PDF a language.

use crate::error::Result;
use crate::publisher::PacedClient;

const CODES: &str =
    "https://www.justice.gov.tn/fileadmin/medias/references_juridiques/codes_juridiques/";

pub struct JusticeTnClient {
    paced: PacedClient,
}

impl JusticeTnClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "justice.gov.tn")?,
        })
    }

    /// The address of the code's file named `file`, `ProcedurepenaleFr`.
    pub fn url(file: &str) -> String {
        format!("{CODES}{file}.pdf")
    }

    pub async fn pdf(&self, file: &str) -> Result<Vec<u8>> {
        let url = Self::url(file);
        self.paced.send(|| self.paced.http.get(&url)).await
    }
}
