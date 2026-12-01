//! Tunisia's Journal officiel from jort.tn: its catalog of every issue, each issue's PDF on
//! lake.jort.tn and the OCR's markdown of it on ocr.jort.tn.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Deserialize;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const CATALOG: &str = "https://index.jort.tn/catalog";
const MARKDOWN: &str = "https://ocr.jort.tn/journal-officiel";
/// On 23/11/2026, 6,400 PDFs and their markdown three seconds apart drew no refusal.
const PACE: Duration = Duration::from_secs(3);

/// One issue of an edition; `number` is its number in its year on three digits, `010`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JortIssue {
    pub language: String,
    pub year: i32,
    pub number: String,
    pub pdf_url: String,
    /// The PDF's size in bytes, as the catalog gives it.
    pub size: u64,
}

impl JortIssue {
    pub fn markdown_url(&self) -> String {
        format!(
            "{MARKDOWN}/{}/{}/{}.md",
            self.language, self.year, self.number
        )
    }
}

#[derive(Deserialize)]
struct Catalog {
    collections: Vec<Collection>,
}

#[derive(Deserialize)]
struct Collection {
    id: String,
    #[serde(default)]
    years: BTreeMap<String, BTreeMap<String, BTreeMap<String, File>>>,
}

#[derive(Deserialize)]
struct File {
    url: String,
    size: u64,
}

/// The issues of the Journal officiel the catalog lists in `language`, oldest first.
pub fn catalog_issues(json: &str, language: &str) -> Result<Vec<JortIssue>> {
    let catalog: Catalog = sonic_rs::from_str(json)?;
    let journal = catalog
        .collections
        .into_iter()
        .find(|c| c.id == "journal-officiel")
        .ok_or_else(|| SourceError::Invalid("jort.tn catalog: no journal-officiel".into()))?;
    let mut out = Vec::new();
    for (year, issues) in journal.years {
        let year: i32 = year
            .parse()
            .map_err(|_| SourceError::Invalid(format!("jort.tn catalog: year {year:?}")))?;
        for (number, mut files) in issues {
            if let Some(file) = files.remove(language) {
                out.push(JortIssue {
                    language: language.to_string(),
                    year,
                    number,
                    pdf_url: file.url,
                    size: file.size,
                });
            }
        }
    }
    Ok(out)
}

pub struct JortClient {
    paced: PacedClient,
}

impl JortClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "jort.tn")?.paced(PACE),
        })
    }

    pub async fn issues(&self, language: &str) -> Result<Vec<JortIssue>> {
        catalog_issues(&self.paced.text(CATALOG).await?, language)
    }

    /// The OCR's markdown of the issue, `None` while jort.tn has not read it.
    pub async fn markdown(&self, issue: &JortIssue) -> Result<Option<String>> {
        let url = issue.markdown_url();
        self.paced
            .send_found(|| self.paced.http.get(&url))
            .await?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|e| SourceError::Invalid(format!("{url}: {e}")))
            })
            .transpose()
    }

    pub async fn pdf(&self, issue: &JortIssue) -> Result<Option<Vec<u8>>> {
        let body = self
            .paced
            .send_found(|| self.paced.http.get(&issue.pdf_url))
            .await?;
        Ok(body.and_then(|b| crate::pdf::served(&issue.pdf_url, b)))
    }
}
