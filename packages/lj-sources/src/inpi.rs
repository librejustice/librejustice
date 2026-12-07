//! The INPI's RNE API, one request at a time: deeds listed by company, and a deed's PDF.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use reqwest::header::HeaderMap;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use crate::error::{Result, SourceError};

pub const RNE: &str = "https://registre-national-entreprises.inpi.fr/api";
pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
/// The most deeds, and companies, one listing call takes.
pub const PAGE: usize = 100;
/// The token lives an hour.
const TOKEN_LIFE: Duration = Duration::from_secs(55 * 60);
const PACE: Duration = Duration::from_millis(250);
/// The pause between two listing calls.
const LIST_PACE: Duration = Duration::from_millis(1500);
const STRIKES: u32 = 3;
/// A server error is asked again after this long.
const PAUSE: Duration = Duration::from_secs(60);

/// A deed as the INPI lists it. A deleted deed carries its id, its SIREN and `deleted` alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deed {
    pub id: String,
    pub siren: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_depot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidentiality: Option<String>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub libelle: Option<String>,
    /// What a deed filed before 2025 records, in place of a `libelle`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_rdd: Vec<TypeRdd>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeRdd {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_acte: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
}

impl Deed {
    pub fn public(&self) -> bool {
        !self.deleted && self.confidentiality.as_deref() == Some("Public")
    }

    /// Whether the deed records the company's statutes.
    pub fn statutes(&self) -> bool {
        let names = |s: &str| s.to_lowercase().contains("statut");
        self.libelle.as_deref().is_some_and(names)
            || self
                .type_rdd
                .iter()
                .any(|r| r.type_acte.as_deref().is_some_and(names))
    }

    pub fn filed(&self) -> &str {
        self.date_depot.as_deref().unwrap_or("")
    }

    /// What the deed records, as the entity page names it: its label, else each decision or type.
    pub fn label(&self) -> String {
        if let Some(libelle) = self.libelle.as_deref().map(str::trim) {
            if !libelle.is_empty() {
                return libelle.to_string();
            }
        }
        let recorded = distinct(
            self.type_rdd
                .iter()
                .filter_map(|r| r.decision.as_deref().or(r.type_acte.as_deref())),
        );
        match recorded.is_empty() {
            true => "Acte déposé".to_string(),
            false => recorded,
        }
    }

    /// The deed's types, as the INPI files them.
    pub fn kinds(&self) -> String {
        distinct(self.type_rdd.iter().filter_map(|r| r.type_acte.as_deref()))
    }
}

fn distinct<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for value in values.map(str::trim) {
        if !value.is_empty() && !kept.contains(&value) {
            kept.push(value);
        }
    }
    kept.join(", ")
}

/// Calls and bytes by kind of call: `login`, `list`, `download`.
#[derive(Debug, Default, Clone)]
pub struct Spent(pub BTreeMap<&'static str, (u64, u64)>);

impl Spent {
    pub fn calls(&self) -> u64 {
        self.0.values().map(|(calls, _)| calls).sum()
    }

    fn add(&mut self, kind: &'static str, bytes: usize) {
        let entry = self.0.entry(kind).or_default();
        entry.0 += 1;
        entry.1 += bytes as u64;
    }
}

pub struct InpiClient {
    http: reqwest::Client,
    username: String,
    password: String,
    token: Option<(String, Instant)>,
    last: Option<Instant>,
    strikes: u32,
    pub spent: Spent,
}

impl InpiClient {
    pub fn new(proxy: &str, username: &str, password: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "LIBREJUSTICE_EGRESS_PROXY is empty".into(),
            ));
        }
        if username.is_empty() || password.is_empty() {
            return Err(SourceError::Invalid(
                "LIBREJUSTICE_INPI_USERNAME or LIBREJUSTICE_INPI_PASSWORD is empty".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            http,
            username: username.to_string(),
            password: password.to_string(),
            token: None,
            last: None,
            strikes: 0,
            spent: Spent::default(),
        })
    }

    /// The deeds of up to [`PAGE`] companies, confidential and deleted ones included.
    pub async fn deeds(&mut self, sirens: &[String]) -> Result<Vec<Deed>> {
        assert!(
            sirens.len() <= PAGE,
            "{} companies in one listing",
            sirens.len()
        );
        let query: Vec<(&str, String)> = sirens.iter().map(|s| ("siren[]", s.clone())).collect();
        self.listing(query).await
    }

    async fn listing(&mut self, query: Vec<(&str, String)>) -> Result<Vec<Deed>> {
        let mut deeds = Vec::new();
        let mut after: Option<String> = None;
        loop {
            let mut page = query.clone();
            page.push(("pageSize", PAGE.to_string()));
            if let Some(after) = &after {
                page.push(("searchAfter", after.clone()));
            }
            let (headers, body) = self.get("list", "/actes", &page).await?;
            after = headers
                .get("pagination-search-after")
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty())
                .map(str::to_string);
            self.spent.add("list", body.len());
            let rows: Vec<Deed> = serde_json::from_slice(&body)
                .map_err(|e| SourceError::Invalid(format!("inpi deeds listing: {e}")))?;
            let full = rows.len() == PAGE;
            deeds.extend(rows);
            if !full || after.is_none() {
                return Ok(deeds);
            }
        }
    }

    /// The deed's PDF, `None` when the INPI serves something else.
    pub async fn download(&mut self, id: &str) -> Result<Option<Vec<u8>>> {
        let path = format!("/actes/{id}/download");
        let (_, bytes) = self.get("download", &path, &[]).await?;
        self.spent.add("download", bytes.len());
        Ok(crate::pdf::served(&format!("{RNE}{path}"), bytes))
    }

    /// A GET's headers and body under the held token, logged in again on a 401, asked again after
    /// [`PAUSE`] on a server error or a dropped connection.
    async fn get(
        &mut self,
        kind: &'static str,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<(HeaderMap, Vec<u8>)> {
        let mut fresh = false;
        loop {
            let token = self.token(fresh).await?;
            self.pace(match kind {
                "list" => LIST_PACE,
                _ => PACE,
            })
            .await;
            let sent = self
                .http
                .get(format!("{RNE}{path}"))
                .query(query)
                .bearer_auth(token)
                .send()
                .await;
            let response = match sent {
                Ok(response) => response,
                Err(e) if self.dropped(kind, path, &e).await => continue,
                Err(e) => return Err(e.into()),
            };
            let status = response.status();
            if status == StatusCode::UNAUTHORIZED && !fresh {
                fresh = true;
                continue;
            }
            if self.waited(kind, path, &response).await {
                continue;
            }
            match self.checked(kind, path, response) {
                Ok(response) => {
                    let headers = response.headers().clone();
                    match response.bytes().await {
                        Ok(body) => return Ok((headers, body.to_vec())),
                        Err(e) if self.dropped(kind, path, &e).await => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(SourceError::Invalid(_)) if status.is_server_error() => {
                    tracing::warn!(
                        kind,
                        path,
                        status = status.as_u16(),
                        "inpi: server error, asked again after a pause"
                    );
                    tokio::time::sleep(PAUSE).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Whether a request whose connection dropped was asked again after [`PAUSE`], short of
    /// [`STRIKES`] in a row.
    async fn dropped(&mut self, kind: &'static str, path: &str, error: &reqwest::Error) -> bool {
        self.spent.add(kind, 0);
        self.strikes += 1;
        if self.strikes >= STRIKES {
            return false;
        }
        tracing::warn!(
            kind,
            path,
            error = %error,
            "inpi: connection dropped, asked again after a pause"
        );
        tokio::time::sleep(PAUSE).await;
        true
    }

    /// Whether a 429 naming its pause in `retry-after` was waited out, short of [`STRIKES`] in a
    /// row.
    async fn waited(&mut self, kind: &str, path: &str, response: &reqwest::Response) -> bool {
        if response.status() != StatusCode::TOO_MANY_REQUESTS || self.strikes + 1 >= STRIKES {
            return false;
        }
        let Some(pause) = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
        else {
            return false;
        };
        self.strikes += 1;
        tracing::warn!(
            kind,
            path,
            pause_s = pause,
            "inpi: rate limited, asked again after the pause"
        );
        tokio::time::sleep(Duration::from_secs(pause) + PAUSE).await;
        true
    }

    /// A 429 stops the run, as do a 403 outside a download and [`STRIKES`] refusals, server
    /// errors or dropped connections in a row: a deed the listing calls public may still be
    /// refused.
    fn checked(
        &mut self,
        kind: &'static str,
        path: &str,
        response: reqwest::Response,
    ) -> Result<reqwest::Response> {
        let status = response.status();
        if status.is_success() {
            self.strikes = 0;
            return Ok(response);
        }
        self.spent.add(kind, 0);
        if status.is_server_error() || status == StatusCode::FORBIDDEN {
            self.strikes += 1;
        }
        if status == StatusCode::TOO_MANY_REQUESTS
            || (status == StatusCode::FORBIDDEN && kind != "download")
            || self.strikes >= STRIKES
        {
            return Err(SourceError::Stopped {
                publisher: "INPI",
                status: status.as_u16(),
                url: format!("{RNE}{path}"),
            });
        }
        Err(SourceError::Invalid(format!(
            "inpi answered {status} to {path}"
        )))
    }

    async fn token(&mut self, fresh: bool) -> Result<String> {
        if let Some((token, at)) = &self.token {
            if !fresh && at.elapsed() < TOKEN_LIFE {
                return Ok(token.clone());
            }
        }
        let response = loop {
            self.pace(PACE).await;
            let response = self
                .http
                .post(format!("{RNE}/sso/login"))
                .json(&serde_json::json!({ "username": self.username, "password": self.password }))
                .send()
                .await?;
            if !self.waited("login", "/sso/login", &response).await {
                break response;
            }
        };
        let body = self
            .checked("login", "/sso/login", response)?
            .bytes()
            .await?;
        self.spent.add("login", body.len());
        #[derive(Deserialize)]
        struct Login {
            token: String,
        }
        let login: Login = serde_json::from_slice(&body)
            .map_err(|e| SourceError::Invalid(format!("inpi login: {e}")))?;
        self.token = Some((login.token.clone(), Instant::now()));
        Ok(login.token)
    }

    async fn pace(&mut self, gap: Duration) {
        if let Some(at) = self.last {
            tokio::time::sleep(gap.saturating_sub(at.elapsed())).await;
        }
        self.last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_reads_both_shapes_of_deed_and_a_deletion() {
        let deeds: Vec<Deed> = serde_json::from_value(serde_json::json!([
            {"updatedAt": "2026-11-22T18:35:54+01:00", "siren": "542051180", "denomination": "TotalEnergies SE",
             "dateDepot": "2024-02-12", "numChrono": "6722", "nomDocument": "x_public", "confidentiality": "Public",
             "deleted": false, "id": "a1"},
            {"updatedAt": "2023-10-27T15:30:04+02:00", "siren": "666666666", "dateDepot": "2023-05-12",
             "confidentiality": "Public", "deleted": false, "id": "a2",
             "typeRdd": [{"typeActe": "Décision(s) de l'actionnaire unique", "decision": "Modification(s) statutaire(s) "},
                         {"typeActe": "Statuts mis à jour"}]},
            {"updatedAt": "2024-04-26T15:47:21+02:00", "siren": "666666666", "dateDepot": "2024-04-24",
             "confidentiality": "Public", "deleted": false, "typeDocument": "PJ_92",
             "libelle": "Certificat de dépôt de fonds", "id": "a3"},
            {"id": "a4", "deleted": true, "updatedAt": "2023-10-26T15:30:14+02:00", "siren": "666666666"}
        ]))
        .unwrap();
        assert!(deeds[0].public() && !deeds[0].statutes());
        assert!(deeds[1].statutes());
        assert!(!deeds[2].statutes());
        assert!(!deeds[3].public());
        assert_eq!(deeds[3].filed(), "");
    }
}
