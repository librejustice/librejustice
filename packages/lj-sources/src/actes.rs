//! The local authorities' acts: the feeds listing them, each read while it downloads, and the PDFs.

use std::collections::HashSet;
use std::error::Error as _;
use std::io::Read;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Deserialize;
use tokio::sync::{mpsc, Mutex};

use crate::charset::windows_1252;
use crate::error::{Result, SourceError};
use crate::fetch_service::FetchService;
use crate::publisher::{PacedClient, Refusal, USER_AGENT};

const DATAGOUV_DATASETS: &str = "https://www.data.gouv.fr/api/1/datasets/";
const ODS_CATALOG: &str = "https://data.opendatasoft.com/api/explore/v2.1/catalog/datasets";
const GEO_COMMUNES: &str = "https://geo.api.gouv.fr/communes";
const RECHERCHE_ENTREPRISES: &str = "https://recherche-entreprises.api.gouv.fr/search";
const PAGE_SIZE: usize = 100;
/// The catalogue serves no dataset past this rank.
const ODS_WINDOW: usize = 10_000;
const FEED_PACE: Duration = Duration::from_secs(2);
/// A first line longer than this is no feed's header.
const HEADER_CAP: usize = 64 * 1024;
/// A file over this is refused.
pub const PDF_CAP: u64 = 200 * 1024 * 1024;
const PDF_TIMEOUT: Duration = Duration::from_secs(600);
const PAGE_TIMEOUT: Duration = Duration::from_secs(300);
const ROWS_BUFFER: usize = 4096;
/// The intermediate certificate `deliberation.lotetgaronne.fr` does not send.
const THAWTE_TLS_RSA_CA_G1: &[u8] = include_bytes!("../data/thawte-tls-rsa-ca-g1.pem");
/// The intermediate certificate `teleservices.anglet.fr` does not send.
const DIGICERT_G2_TLS_EU_2022_CA1: &[u8] =
    include_bytes!("../data/digicert-g2-tls-eu-rsa4096-sha384-2022-ca1.pem");
const BOM: &[u8] = b"\xef\xbb\xbf";

#[derive(Deserialize)]
struct DatasetsPage {
    data: Vec<Dataset>,
    next_page: Option<String>,
}

/// A data.gouv.fr dataset and the resources it publishes.
#[derive(Debug, Deserialize)]
pub struct Dataset {
    pub id: String,
    pub title: String,
    organization: Option<Organization>,
    owner: Option<Owner>,
    pub resources: Vec<Resource>,
}

#[derive(Debug, Deserialize)]
struct Organization {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Owner {
    first_name: Option<String>,
    last_name: Option<String>,
}

impl Dataset {
    /// Its organization's name, else its owner's.
    pub fn publisher(&self) -> String {
        match (&self.organization, &self.owner) {
            (Some(o), _) => o.name.clone(),
            (None, Some(o)) => [&o.first_name, &o.last_name]
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            (None, None) => String::new(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Resource {
    pub id: String,
    pub format: Option<String>,
    pub url: String,
}

impl Resource {
    pub fn is_csv(&self) -> bool {
        self.format
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case("csv"))
            || self
                .url
                .split(['?', '#'])
                .next()
                .is_some_and(|path| path.to_ascii_lowercase().ends_with(".csv"))
    }
}

#[derive(Deserialize)]
struct CatalogPage {
    total_count: usize,
    results: Vec<OdsDataset>,
}

/// A dataset of OpenDataSoft's federated catalogue.
#[derive(Debug, Deserialize)]
pub struct OdsDataset {
    pub dataset_id: String,
    pub fields: Vec<OdsField>,
    pub metas: OdsMetas,
}

#[derive(Debug, Deserialize)]
pub struct OdsField {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct OdsMetas {
    pub default: OdsDefault,
}

#[derive(Debug, Deserialize)]
pub struct OdsDefault {
    pub title: Option<String>,
    pub publisher: Option<String>,
    source_domain_address: Option<String>,
    source_dataset: Option<String>,
}

impl OdsDataset {
    /// The portal publishing it, and its id there.
    pub fn source(&self) -> (&str, &str) {
        let m = &self.metas.default;
        (
            m.source_domain_address
                .as_deref()
                .unwrap_or("data.opendatasoft.com"),
            m.source_dataset.as_deref().unwrap_or(&self.dataset_id),
        )
    }
}

/// The CSV export of `dataset` at `domain`, its fields by name, its datetimes on Paris's clock.
pub fn ods_export(domain: &str, dataset: &str) -> String {
    format!(
        "https://{domain}/api/explore/v2.1/catalog/datasets/{dataset}/exports/csv?with_bom=false&timezone=Europe/Paris"
    )
}

/// The address of a data.gouv.fr resource that redirects to its latest file.
pub fn datagouv_resource(id: &str) -> String {
    format!("https://www.data.gouv.fr/api/1/datasets/r/{id}")
}

static ODS_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^https?://([^/?#]+)/(?:api/explore/v2\.[01]/catalog/datasets/([^/?#]+)/exports/|api/v2/catalog/datasets/([^/?#]+)/exports/|explore/dataset/([^/?#]+)/download|api/records/1\.0/download/?\?(?:[^#]*&)?dataset=([^&#]+))",
    )
    .expect("regex")
});

/// The portal and the dataset an OpenDataSoft export URL reads.
pub fn ods_dataset(url: &str) -> Option<(String, String)> {
    let found = ODS_URL.captures(url)?;
    let dataset = (2..=5).find_map(|i| found.get(i))?;
    Some((found[1].to_string(), dataset.as_str().to_string()))
}

/// A commune as geo.api.gouv.fr serves it.
#[derive(Debug, Deserialize)]
pub struct Commune {
    pub code: String,
    pub siren: Option<String>,
}

/// A legal unit as the Recherche d'entreprises API serves it.
#[derive(Debug, Deserialize)]
pub struct Unit {
    pub siren: String,
    /// The INSEE legal category, `7230` for a région.
    pub nature_juridique: Option<String>,
    pub siege: Seat,
}

#[derive(Debug, Deserialize)]
pub struct Seat {
    pub departement: Option<String>,
}

#[derive(Deserialize)]
struct Units {
    results: Vec<Unit>,
}

pub enum Fetched {
    Pdf(Vec<u8>),
    /// 401, 404 or 410: the publisher no longer serves the file.
    Gone(u16),
    /// 403, 429, 503 or a refusal on the connection.
    Refused(Refusal),
    /// A 200 serving something else, a page in the file's place.
    NotPdf,
    /// A file over [`PDF_CAP`].
    Oversized,
    /// Any other status.
    Status(u16),
}

/// A portal page's answer.
pub enum Page {
    Body(String),
    /// 403, 429, 503 or a refusal on the connection.
    Refused(Refusal),
    Status(u16),
}

/// A CSV read row by row while it downloads, each field decoded from UTF-8, else Windows-1252.
pub struct CsvRows {
    pub header: Vec<String>,
    rows: mpsc::Receiver<Result<Vec<String>>>,
}

impl CsvRows {
    pub async fn next(&mut self) -> Option<Result<Vec<String>>> {
        self.rows.recv().await
    }
}

struct Opened {
    response: reqwest::Response,
    /// The body up to its first line's end at least, its BOM dropped.
    head: Vec<u8>,
    delimiter: u8,
    header: Vec<String>,
}

pub struct ActesClient {
    api: PacedClient,
    http: reqwest::Client,
    /// Unproxied, for the fetch service.
    local: reqwest::Client,
    fetch_service: FetchService,
    /// The same client in TLS 1.2, for the hosts in `tls12`.
    http12: reqwest::Client,
    /// Hosts that close a TLS 1.3 connection before answering, as Digitech's hosting does.
    tls12: Mutex<HashSet<String>>,
    last: Mutex<Option<Instant>>,
}

fn http(proxy: &str, tls: reqwest::tls::Version) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .proxy(reqwest::Proxy::all(proxy)?)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(120))
        .tls_version_max(tls)
        .tls_certs_merge([
            reqwest::Certificate::from_pem(THAWTE_TLS_RSA_CA_G1)?,
            reqwest::Certificate::from_pem(DIGICERT_G2_TLS_EU_2022_CA1)?,
        ])
        .build()?)
}

fn closed_at_connect(e: &reqwest::Error) -> bool {
    e.is_connect()
        && std::iter::successors(e.source(), |&e| e.source()).any(|e| {
            e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof)
        })
}

impl ActesClient {
    /// Every request leaves through `proxy`, the files of the served hosts through `fetch_service`.
    pub fn new(proxy: &str, fetch_service: FetchService) -> Result<Self> {
        Ok(Self {
            api: PacedClient::new(proxy, "actes catalogues")?,
            http: http(proxy, reqwest::tls::Version::TLS_1_3)?,
            local: reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .no_proxy()
                .connect_timeout(Duration::from_secs(20))
                .build()?,
            fetch_service,
            http12: http(proxy, reqwest::tls::Version::TLS_1_2)?,
            tls12: Mutex::new(HashSet::new()),
            last: Mutex::new(None),
        })
    }

    /// Sends the request `build` makes on the client its host takes, a host that closes a TLS 1.3
    /// connection moving to TLS 1.2 for the run.
    async fn send(
        &self,
        url: &str,
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> reqwest::Result<reqwest::Response> {
        let host = url.split('/').nth(2).unwrap_or_default();
        if !self.tls12.lock().await.contains(host) {
            match build(&self.http).send().await {
                Err(e) if closed_at_connect(&e) => {
                    tracing::info!(
                        host,
                        "actes: a host closes TLS 1.3 connections, read in TLS 1.2"
                    );
                    self.tls12.lock().await.insert(host.to_string());
                }
                sent => return sent,
            }
        }
        build(&self.http12).send().await
    }

    /// Every dataset data.gouv.fr answers `query` with.
    pub async fn datagouv_datasets(&self, query: &[(&str, &str)]) -> Result<Vec<Dataset>> {
        let size = PAGE_SIZE.to_string();
        let mut url = reqwest::Url::parse_with_params(
            DATAGOUV_DATASETS,
            query.iter().copied().chain([("page_size", size.as_str())]),
        )
        .map_err(|e| SourceError::Invalid(format!("data.gouv query {query:?}: {e}")))?;
        let mut datasets = Vec::new();
        loop {
            let bytes = self.api.send(|| self.api.http.get(url.clone())).await?;
            let page: DatasetsPage = serde_json::from_slice(&bytes)
                .map_err(|e| SourceError::Invalid(format!("data.gouv {url}: {e}")))?;
            datasets.extend(page.data);
            let Some(next) = page.next_page else {
                return Ok(datasets);
            };
            url = reqwest::Url::parse(&next)
                .map_err(|e| SourceError::Invalid(format!("data.gouv next page {next}: {e}")))?;
        }
    }

    /// Every dataset the federated catalogue's full-text search finds for `term`.
    pub async fn ods_catalog(&self, term: &str) -> Result<Vec<OdsDataset>> {
        let filter = format!("search(*, \"{term}\")");
        let mut datasets = Vec::new();
        for offset in (0..ODS_WINDOW).step_by(PAGE_SIZE) {
            let (limit, offset) = (PAGE_SIZE.to_string(), offset.to_string());
            let bytes = self
                .api
                .send(|| {
                    self.api.http.get(ODS_CATALOG).query(&[
                        ("where", filter.as_str()),
                        ("limit", &limit),
                        ("offset", &offset),
                    ])
                })
                .await?;
            let page: CatalogPage = serde_json::from_slice(&bytes)
                .map_err(|e| SourceError::Invalid(format!("ods catalogue {term:?}: {e}")))?;
            let done = page.results.len() < PAGE_SIZE
                || datasets.len() + page.results.len() >= page.total_count;
            datasets.extend(page.results);
            if done {
                break;
            }
        }
        Ok(datasets)
    }

    /// Every commune geo.api.gouv.fr knows.
    pub async fn communes(&self) -> Result<Vec<Commune>> {
        let bytes = self
            .api
            .send(|| {
                self.api
                    .http
                    .get(GEO_COMMUNES)
                    .query(&[("fields", "code,siren"), ("format", "json")])
            })
            .await?;
        serde_json::from_slice(&bytes)
            .map_err(|e| SourceError::Invalid(format!("geo.api.gouv.fr communes: {e}")))
    }

    /// The legal unit `siren` names, `None` when the API knows none.
    pub async fn unit(&self, siren: &str) -> Result<Option<Unit>> {
        let bytes = self
            .api
            .send(|| {
                self.api.http.get(RECHERCHE_ENTREPRISES).query(&[
                    ("q", siren),
                    ("page", "1"),
                    ("per_page", "1"),
                ])
            })
            .await?;
        let units: Units = serde_json::from_slice(&bytes)
            .map_err(|e| SourceError::Invalid(format!("recherche-entreprises {siren}: {e}")))?;
        Ok(units.results.into_iter().find(|u| u.siren == siren))
    }

    /// The header of the CSV at `url`, the rest left unread.
    pub async fn header(&self, url: &str) -> Result<Vec<String>> {
        Ok(self.open(url).await?.header)
    }

    /// The CSV at `url`, its rows parsed as they arrive and never staged whole.
    pub async fn rows(&self, url: &str) -> Result<CsvRows> {
        let Opened {
            response,
            head,
            delimiter,
            header,
        } = self.open(url).await?;
        let (tx, rows) = mpsc::channel(ROWS_BUFFER);
        let body = Body {
            head,
            at: 0,
            response,
            runtime: tokio::runtime::Handle::current(),
        };
        let url = url.to_string();
        tokio::task::spawn_blocking(move || {
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(delimiter)
                .flexible(true)
                .from_reader(body);
            for record in reader.byte_records() {
                let row = record
                    .map(|r| r.iter().map(decode).collect())
                    .map_err(|e| SourceError::Invalid(format!("{url}: {e}")));
                let failed = row.is_err();
                if tx.blocking_send(row).is_err() || failed {
                    break;
                }
            }
        });
        Ok(CsvRows { header, rows })
    }

    /// A feed request, [`FEED_PACE`] after the one before, its body read up to its first line.
    async fn open(&self, url: &str) -> Result<Opened> {
        {
            let mut last = self.last.lock().await;
            if let Some(at) = *last {
                tokio::time::sleep(FEED_PACE.saturating_sub(at.elapsed())).await;
            }
            *last = Some(Instant::now());
        }
        let mut response = self.http.get(url).send().await?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(SourceError::Invalid(format!("{url}: status {status}")));
        }
        let mut head = Vec::new();
        while !head.contains(&b'\n') {
            let Some(chunk) = response.chunk().await? else {
                break;
            };
            head.extend_from_slice(&chunk);
            if head.len() > HEADER_CAP && !head[..HEADER_CAP].contains(&b'\n') {
                return Err(SourceError::Invalid(format!(
                    "{url}: no line ends in its first {HEADER_CAP} bytes"
                )));
            }
        }
        if head.starts_with(BOM) {
            head.drain(..BOM.len());
        }
        let line = &head[..head.iter().position(|&b| b == b'\n').unwrap_or(head.len())];
        let delimiter = delimiter(line);
        let header = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(false)
            .from_reader(line)
            .byte_records()
            .next()
            .transpose()
            .map_err(|e| SourceError::Invalid(format!("{url}: header: {e}")))?
            .map(|r| r.iter().map(decode).collect())
            .unwrap_or_default();
        Ok(Opened {
            response,
            head,
            delimiter,
            header,
        })
    }

    /// A portal page, or the answer to a form posted to it, decoded from UTF-8, else Windows-1252.
    pub async fn page(&self, url: &str, form: Option<&[(&str, String)]>) -> Result<Page> {
        let request = |http: &reqwest::Client| {
            match form {
                Some(form) => http.post(url).form(form),
                None => http.get(url),
            }
            .timeout(PAGE_TIMEOUT)
        };
        let response = match self.send(url, request).await {
            Ok(response) => response,
            Err(e) => {
                return match Refusal::on_transport(&e) {
                    Some(refusal) => Ok(Page::Refused(refusal)),
                    None => Err(e.into()),
                }
            }
        };
        let status = response.status().as_u16();
        match status {
            200 => Ok(Page::Body(decode(&response.bytes().await?))),
            403 | 429 | 503 => Ok(Page::Refused(Refusal::Status(status))),
            _ => Ok(Page::Status(status)),
        }
    }

    /// The file at `url`, read whole unless it is no PDF or passes [`PDF_CAP`].
    /// Asks for `url`, its body left unread: the status it answers.
    pub async fn status(&self, url: &str) -> Result<u16> {
        Ok(self.file(url).await??.status().as_u16())
    }

    /// A file request, through the fetch service when it serves the host.
    async fn file(&self, url: &str) -> Result<reqwest::Result<reqwest::Response>> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|e| SourceError::Invalid(format!("actes {url}: {e}")))?;
        Ok(match self.fetch_service.serves(&parsed) {
            true => {
                let at = self.fetch_service.request(url)?;
                self.local.get(at).timeout(PDF_TIMEOUT).send().await
            }
            false => {
                self.send(url, |http| http.get(url).timeout(PDF_TIMEOUT))
                    .await
            }
        })
    }

    pub async fn pdf(&self, url: &str) -> Result<Fetched> {
        let mut response = match self.file(url).await? {
            Ok(response) => response,
            Err(e) => {
                return match Refusal::on_transport(&e) {
                    Some(refusal) => Ok(Fetched::Refused(refusal)),
                    None => Err(e.into()),
                }
            }
        };
        let status = response.status().as_u16();
        match status {
            200 => {}
            401 | 404 | 410 => return Ok(Fetched::Gone(status)),
            403 | 429 | 503 => return Ok(Fetched::Refused(Refusal::Status(status))),
            _ => return Ok(Fetched::Status(status)),
        }
        if response.content_length().is_some_and(|n| n > PDF_CAP) {
            return Ok(Fetched::Oversized);
        }
        let mut pdf = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            pdf.extend_from_slice(&chunk);
            if pdf.len() >= 4 && !pdf.starts_with(b"%PDF") {
                return Ok(Fetched::NotPdf);
            }
            if pdf.len() as u64 > PDF_CAP {
                return Ok(Fetched::Oversized);
            }
        }
        Ok(match pdf.starts_with(b"%PDF") {
            true => Fetched::Pdf(pdf),
            false => Fetched::NotPdf,
        })
    }
}

/// The delimiter the line holds most of, `;` on a tie.
fn delimiter(line: &[u8]) -> u8 {
    (*b"|\t,;")
        .into_iter()
        .max_by_key(|d| line.iter().filter(|b| *b == d).count())
        .expect("four delimiters")
}

fn decode(field: &[u8]) -> String {
    std::str::from_utf8(field).map_or_else(|_| windows_1252(field), str::to_owned)
}

/// A response body as a blocking reader, the head already read coming first.
struct Body {
    head: Vec<u8>,
    at: usize,
    response: reqwest::Response,
    runtime: tokio::runtime::Handle,
}

impl Read for Body {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.head.len() {
            match self.runtime.block_on(self.response.chunk()) {
                Ok(Some(chunk)) => {
                    self.head.clear();
                    self.head.extend_from_slice(&chunk);
                    self.at = 0;
                }
                Ok(None) => return Ok(0),
                Err(e) => return Err(std::io::Error::other(e)),
            }
        }
        let n = out.len().min(self.head.len() - self.at);
        out[..n].copy_from_slice(&self.head[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opendatasoft_export_names_its_portal_and_dataset() {
        for url in [
            "https://data.cannes.fr/api/explore/v2.1/catalog/datasets/deliberations/exports/csv?use_labels=true",
            "https://data.cannes.fr/api/v2/catalog/datasets/deliberations/exports/csv",
            "https://data.cannes.fr/explore/dataset/deliberations/download/?format=csv",
            "https://data.cannes.fr/api/records/1.0/download/?format=csv&dataset=deliberations",
        ] {
            assert_eq!(
                ods_dataset(url),
                Some(("data.cannes.fr".to_string(), "deliberations".to_string())),
                "{url}"
            );
        }
        assert_eq!(
            ods_dataset("https://static.data.gouv.fr/resources/x/deliberations.csv"),
            None
        );
    }
}
