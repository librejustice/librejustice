//! The CADA's avis through the egress proxy: its data.gouv file and the pages of cada.fr.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tokio::sync::Mutex;

use crate::error::{Result, SourceError};
use crate::registries::{
    datagouv_resources_via, decode_field, download_resource_via, for_each_csv_record,
    proxied_client,
};

const DATASET: &str = "53698f37a3a729239d2036a0";
/// Every row of the dataset; its other files each repeat a few months of it.
const CONSOLIDATED: &str = "Ensemble consolidé des avis et conseils de la CADA";
const SITE: &str = "https://www.cada.fr";
const LISTING: &str = "/resultats-rechercher-un-avis?field_type_target_id=All&field_theme_sous_theme_tid=All&field_mots_cles_target_id=All";
pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
pub const PACE: Duration = Duration::from_secs(1);
const ATTEMPTS: u32 = 5;

/// Downloads the latest file as `<dated segment of its URL>.csv` unless the cache holds it.
pub fn fetch_latest(dir: &Path, proxy: &str) -> Result<PathBuf> {
    let client = proxied_client(proxy)?;
    let mut res = datagouv_resources_via(&client, DATASET, |t| t == CONSOLIDATED, |f| f == "csv")?
        .pop()
        .ok_or_else(|| {
            SourceError::Invalid(format!("data.gouv dataset {DATASET}: no {CONSOLIDATED}"))
        })?;
    let dated = res
        .url
        .rsplit('/')
        .nth(1)
        .ok_or_else(|| SourceError::Invalid(format!("undated resource URL {}", res.url)))?;
    res.filename = format!("{dated}.csv");
    download_resource_via(&client, &res, dir)
}

/// Present once every row of `publication` is written.
pub fn written_marker(publication: &Path) -> PathBuf {
    publication.with_extension("written")
}

/// Removes every file of `dir` that is not `publication` or its marker.
pub fn prune_older(dir: &Path, publication: &Path) -> Result<()> {
    let marker = written_marker(publication);
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path != publication && path != marker {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Every row of the file, each field under its header's name.
pub fn for_each_record(publication: &Path, mut f: impl FnMut(Value) -> Result<()>) -> Result<()> {
    for_each_csv_record(publication, b',', |headers, record| {
        let row: Map<String, Value> = headers
            .iter()
            .zip(record.iter())
            .map(|(h, v)| (h.clone(), Value::String(decode_field(v).into_owned())))
            .collect();
        f(Value::Object(row))
    })
}

pub struct CadaClient {
    http: reqwest::Client,
    last: Mutex<Option<Instant>>,
}

impl CadaClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "cada.fr is read through LIBREJUSTICE_EGRESS_PROXY, which is empty".into(),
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
            last: Mutex::new(None),
        })
    }

    /// Sends `url` at the pace, again after a network failure or a 5xx, each wait one pace longer.
    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let mut last = self.last.lock().await;
        for attempt in 1.. {
            if let Some(at) = *last {
                tokio::time::sleep((PACE * attempt).saturating_sub(at.elapsed())).await;
            }
            let sent = self.http.get(url).send().await;
            *last = Some(Instant::now());
            match sent {
                Ok(r) if attempt < ATTEMPTS && r.status().is_server_error() => {
                    tracing::warn!(attempt, status = %r.status(), url, "cada: request failed, sent again");
                }
                Err(e)
                    if attempt < ATTEMPTS
                        && (e.is_connect() || e.is_timeout() || e.is_request()) =>
                {
                    tracing::warn!(attempt, error = %e, url, "cada: request failed, sent again");
                }
                sent => return Ok(sent?),
            }
        }
        unreachable!("the attempts loop returns")
    }

    /// Page `page` of the listing of every avis, conseil and sanction, newest séance first, from 1.
    pub async fn listing(&self, page: usize) -> Result<String> {
        let url = format!("{SITE}{LISTING}&p={page}");
        Ok(self.get(&url).await?.error_for_status()?.text().await?)
    }

    /// The page of the avis `number`, `None` when the site holds none, which it answers 403.
    pub async fn page(&self, number: &str) -> Result<Option<String>> {
        let response = self.get(&format!("{SITE}/{number}")).await?;
        if matches!(response.status().as_u16(), 403 | 404) {
            return Ok(None);
        }
        Ok(Some(response.error_for_status()?.text().await?))
    }
}
