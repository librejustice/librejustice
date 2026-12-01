//! The Council of Europe's treaties from its Treaty Office's API, and their French PDFs.

use serde::Deserialize;

use crate::error::{Result, SourceError};
use crate::publisher::PacedClient;

const API: &str = "https://conventions-ws.coe.int/WS_LFRConventions/api";

/// Every treaty, in French.
const SEARCH: &str = r#"{"CodePays":null,"NumsSte":[],"AnneeOuverture":null,"AnneeVigueur":null,"CodeLieuSTE":null,"CodeMatieres":[],"TitleKeywords":[],"langue":"FRE"}"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoeTreaty {
    /// `108`, the series number without its leading zeros.
    pub number: String,
    /// The French title, its series number left out.
    pub title: String,
    /// The English title, its series number left out.
    pub english_title: Option<String>,
    /// The name the treaty goes by, « Convention européenne des Droits de l'Homme ».
    pub common_name: Option<String>,
    /// The day it was opened for signature, `1981-01-28`.
    pub opened: Option<String>,
    pub pdf: String,
}

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "Numero_traite")]
    number: String,
    #[serde(rename = "Libelle_titre_FRE")]
    title: String,
    #[serde(rename = "Libelle_titre_ENG")]
    english_title: Option<String>,
    #[serde(rename = "Nom_commun_FRE")]
    common_name: Option<String>,
    #[serde(rename = "Date_ste")]
    opened: Option<String>,
    #[serde(rename = "Lien_pdf_traite_FRE")]
    pdf: Option<String>,
}

/// `Statut du Conseil de l'Europe` for `Statut du Conseil de l'Europe (STE n° 001)`.
fn unnumbered(title: &str) -> String {
    let title = title.trim();
    let title = title.strip_suffix("(*)").map_or(title, str::trim_end);
    match title.rfind('(') {
        Some(at)
            if title.ends_with(')')
                && ["STE", "STCE", "ETS", "CETS"]
                    .iter()
                    .any(|series| title[at + 1..].trim_start().starts_with(series)) =>
        {
            title[..at].trim_end().to_string()
        }
        _ => title.to_string(),
    }
}

fn treaty(row: Row) -> Option<CoeTreaty> {
    let pdf = row.pdf.filter(|p| !p.trim().is_empty())?;
    Some(CoeTreaty {
        number: row.number.trim_start_matches('0').to_string(),
        title: unnumbered(&row.title),
        english_title: row.english_title.as_deref().map(unnumbered),
        common_name: row
            .common_name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        opened: row.opened.map(|d| d.chars().take(10).collect()),
        pdf: pdf.trim().replacen("http://", "https://", 1),
    })
}

pub struct CoeClient {
    paced: PacedClient,
    key: String,
}

impl CoeClient {
    /// `key` is the one the Treaty Office's pages hand their visitors for its API.
    pub fn new(proxy: &str, key: &str) -> Result<Self> {
        if key.is_empty() {
            return Err(SourceError::Invalid(
                "the Treaty Office's API is read with LIBREJUSTICE_COE_API_KEY, which is empty"
                    .to_string(),
            ));
        }
        Ok(Self {
            paced: PacedClient::new(proxy, "coe")?,
            key: key.to_string(),
        })
    }

    /// The page the Treaty Office shows a treaty on.
    pub fn page_url(number: &str) -> String {
        format!("https://www.coe.int/fr/web/conventions/full-list?module=treaty-detail&treatynum={number:0>3}")
    }

    /// Every treaty with a French PDF, by number.
    pub async fn treaties(&self) -> Result<Vec<CoeTreaty>> {
        let body = self
            .paced
            .send(|| {
                self.paced
                    .http
                    .post(format!("{API}/traites/search"))
                    .header("token", &self.key)
                    .header("Content-Type", "application/json")
                    .body(SEARCH)
            })
            .await?;
        let rows: Vec<Row> = serde_json::from_slice(&body)
            .map_err(|e| SourceError::Invalid(format!("Treaty Office list: {e}")))?;
        let mut treaties: Vec<CoeTreaty> = rows.into_iter().filter_map(treaty).collect();
        treaties.sort_by_key(|t| t.number.parse::<u32>().unwrap_or(u32::MAX));
        Ok(treaties)
    }

    /// The French PDF; `None` for a document held back, which the repository answers with a page.
    pub async fn pdf(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let body = self.paced.send_found(|| self.paced.http.get(url)).await?;
        Ok(body.filter(|b| b.starts_with(b"%PDF")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_read_without_its_series_number() {
        assert_eq!(
            unnumbered("Statut du Conseil de l'Europe (STE n° 001)"),
            "Statut du Conseil de l'Europe"
        );
        assert_eq!(
            unnumbered("Convention du Conseil de l'Europe sur la manipulation de compétitions sportives (STCE n° 215)"),
            "Convention du Conseil de l'Europe sur la manipulation de compétitions sportives"
        );
        assert_eq!(
            unnumbered("Charte sociale européenne (révisée)"),
            "Charte sociale européenne (révisée)"
        );
        assert_eq!(
            unnumbered("Accord général sur les privilèges et immunités du Conseil de l'Europe ( STE n° 002)"),
            "Accord général sur les privilèges et immunités du Conseil de l'Europe"
        );
        assert_eq!(
            unnumbered("Protocole à la Convention sur les opérations financières des «initiés» (STE n° 133) (*)"),
            "Protocole à la Convention sur les opérations financières des «initiés»"
        );
        assert_eq!(
            unnumbered(
                "Convention européenne en matière d'adoption des enfants (révisée) (STCE n° 202)"
            ),
            "Convention européenne en matière d'adoption des enfants (révisée)"
        );
    }
}
