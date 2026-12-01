//! The Union's international agreements from CELLAR, through the egress proxy: the `2yyyyA…`
//! CELEX works with their signature day and French title, and the French text of each.

use serde::Deserialize;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

pub const SPARQL_URL: &str = "https://publications.europa.eu/webapi/rdf/sparql";
const RESOURCE: &str = "http://publications.europa.eu/resource/celex/";

/// The agreements with a title in the language `{LANG}`, their corrigenda left out, found by their
/// sector and type: the filter alone scans every CELEX number, past the 60 s the endpoint allows.
const AGREEMENTS: &str = r#"PREFIX cdm: <http://publications.europa.eu/ontology/cdm#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
SELECT ?celex ?date ?title WHERE {
  ?work cdm:resource_legal_id_sector "2"^^xsd:string ;
        cdm:resource_legal_type "A"^^xsd:string ;
        cdm:resource_legal_id_celex ?celex .
  FILTER(REGEX(STR(?celex), "^2[0-9]{4}A[0-9]+(\\([0-9]{2}\\))?$"))
  OPTIONAL { ?work cdm:work_date_document ?date }
  ?expr cdm:expression_belongs_to_work ?work ;
        cdm:expression_uses_language <http://publications.europa.eu/resource/authority/language/{LANG}> ;
        cdm:expression_title ?title .
}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agreement {
    /// `22009A0619(01)`.
    pub celex: String,
    /// The day it was signed, `2009-06-19`.
    pub signed: Option<String>,
    pub title: String,
}

#[derive(Deserialize)]
struct Literal {
    value: String,
}

#[derive(Deserialize)]
struct Row {
    celex: Literal,
    date: Option<Literal>,
    title: Literal,
}

pub struct EuAgreementsClient {
    paced: PacedClient,
}

impl EuAgreementsClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "cellar")?,
        })
    }

    /// The page EUR-Lex shows an agreement on.
    pub fn page_url(celex: &str) -> String {
        format!("https://eur-lex.europa.eu/legal-content/FR/TXT/?uri=CELEX:{celex}")
    }

    /// The agreements with their French title.
    pub async fn agreements(&self) -> Result<Vec<Agreement>> {
        self.titled("FRA").await
    }

    /// The agreements with their Dutch title.
    pub async fn dutch_titles(&self) -> Result<Vec<Agreement>> {
        self.titled("NLD").await
    }

    async fn titled(&self, language: &str) -> Result<Vec<Agreement>> {
        let query = AGREEMENTS.replace("{LANG}", language);
        let body = self
            .paced
            .send(|| {
                self.paced
                    .http
                    .post(SPARQL_URL)
                    .header("Accept", "application/sparql-results+json")
                    .form(&[("query", query.as_str())])
            })
            .await?;
        #[derive(Deserialize)]
        struct Answer {
            results: Bindings,
        }
        #[derive(Deserialize)]
        struct Bindings {
            bindings: Vec<Row>,
        }
        let answer: Answer = serde_json::from_slice(&body)
            .map_err(|e| SourceError::Invalid(format!("CELLAR SPARQL answer: {e}")))?;
        let mut agreements: Vec<Agreement> = answer
            .results
            .bindings
            .into_iter()
            .map(|r| Agreement {
                celex: r.celex.value,
                signed: r.date.map(|d| d.value),
                title: r.title.value.trim().to_string(),
            })
            .collect();
        agreements.sort_by(|a, b| a.celex.cmp(&b.celex));
        agreements.dedup_by(|a, b| a.celex == b.celex);
        Ok(agreements)
    }

    /// The French text, XHTML else HTML; `None` when CELLAR serves neither.
    pub async fn french(&self, celex: &str) -> Result<Option<String>> {
        let url = format!(
            "{RESOURCE}{}",
            celex.replace('(', "%28").replace(')', "%29")
        );
        for accept in ["application/xhtml+xml", "text/html"] {
            let body = self
                .paced
                .send_found(|| {
                    self.paced
                        .http
                        .get(&url)
                        .header("Accept", accept)
                        .header("Accept-Language", "fra")
                })
                .await?;
            if let Some(body) = body {
                return Ok(Some(String::from_utf8_lossy(&body).into_owned()));
            }
        }
        Ok(None)
    }
}
