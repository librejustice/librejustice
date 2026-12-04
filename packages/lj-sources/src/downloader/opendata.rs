//! Sync incrémental opendata (HTTP synchrone).

use super::calendar::month_range;
use super::http::{get_to_file_retrying, get_with_body_retrying, path_with_added_extension};
use super::manifest::{default_status, Entry, Manifest};
use super::sha256::sha256_of;
use crate::error::{Result, SourceError};
use chrono::{Datelike, Utc};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::instrument;

// ----------------------------------------------------------------------------
// Constantes opendata
// ----------------------------------------------------------------------------

const OPENDATA_BASE_URL: &str = "https://opendata.justice-administrative.fr";
use crate::state_paths::OPENDATA_DIR;
const OPENDATA_USER_AGENT: &str = "librejustice-downloader/0.1 (+https://github.com/)";
const DEFAULT_EARLIEST: &str = "2021-01";
/// What one request may take, connection and body.
const TIMEOUT: Duration = Duration::from_secs(300);

/// `(sub_path, file_prefix, reverses_csv)` par juridiction opendata.
fn jurisdiction_meta(jur: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match jur {
        "TA" => Some(("DTA", "TA", "TA_documents_reverses.csv")),
        "CAA" => Some(("DCA", "CAA", "CAA_documents_reverses.csv")),
        "CE" => Some(("DCE", "CE", "CE_documents_reverses.csv")),
        _ => None,
    }
}

const OPENDATA_JURISDICTIONS: &[&str] = &["TA", "CAA", "CE"];

/// Construit l'URL d'une archive opendata.
fn build_opendata_url(jur: &str, yyyymm: &str) -> String {
    let (sub, prefix, _) = jurisdiction_meta(jur).expect("juridiction opendata connue");
    let (y, m) = (&yyyymm[0..4], &yyyymm[4..6]);
    format!("{OPENDATA_BASE_URL}/{sub}/{y}/{m}/{prefix}_{yyyymm}.zip")
}

// ----------------------------------------------------------------------------
// sync_opendata (HTTP synchrone)
// ----------------------------------------------------------------------------

/// Syncs the monthly archives of `{TA, CAA, CE}` from [`DEFAULT_EARLIEST`] to the current month
/// through `proxy`, asking every month on every run. No request starts at or past
/// `give_up_by`, and none outlives it: the months left wait for the next run.
#[instrument(skip(data_dir, proxy))]
pub fn sync_opendata(
    data_dir: &Path,
    proxy: &str,
    force: bool,
    give_up_by: Option<Instant>,
) -> Result<Manifest> {
    if proxy.is_empty() {
        return Err(SourceError::Invalid(
            "LIBREJUSTICE_EGRESS_PROXY is empty".into(),
        ));
    }
    let source_dir = data_dir.join(OPENDATA_DIR);
    fs::create_dir_all(source_dir.join("zips"))?;
    let manifest_path = source_dir.join("manifest.json");
    let mut manifest = Manifest::load(&manifest_path)?;

    let today = Utc::now().date_naive().with_day(1).unwrap();
    let months = month_range(DEFAULT_EARLIEST, today);

    let client = reqwest::blocking::Client::builder()
        .user_agent(OPENDATA_USER_AGENT)
        .proxy(reqwest::Proxy::all(proxy)?)
        .connect_timeout(Duration::from_secs(10))
        .timeout(TIMEOUT)
        .build()?;

    'jurisdictions: for jur in OPENDATA_JURISDICTIONS {
        if past(give_up_by) {
            tracing::warn!(
                jur,
                "opendata: deadline reached, the months left wait for the next run"
            );
            break;
        }
        download_reverses_csv(&client, jur, &source_dir, give_up_by)?;
        for yyyymm in &months {
            if past(give_up_by) {
                tracing::warn!(
                    jur,
                    yyyymm,
                    "opendata: deadline reached, the months left wait for the next run"
                );
                break 'jurisdictions;
            }
            let key = format!("{jur}/{yyyymm}");
            let url = build_opendata_url(jur, yyyymm);
            let rel = format!("zips/{jur}/{jur}_{yyyymm}.zip");
            let mut entry = manifest.entries.get(&key).cloned().unwrap_or(Entry {
                juridiction: (*jur).to_string(),
                yyyymm: yyyymm.clone(),
                url: url.clone(),
                path: rel.clone(),
                size: None,
                sha256: None,
                last_modified: None,
                fetched_at: None,
                status: default_status(),
                fully_ingested: false,
            });

            let abs_path = source_dir.join(&rel);
            if let Err(e) = download_one(&client, &mut entry, &abs_path, force, give_up_by) {
                tracing::warn!(url = %entry.url, error = %e, "ZIP download failed, moving on");
                entry.status = "error_download".to_string();
            }
            manifest.entries.insert(key.clone(), entry);
            manifest.save(&manifest_path)?;
        }
    }
    manifest.save(&manifest_path)?;
    Ok(manifest)
}

fn past(give_up_by: Option<Instant>) -> bool {
    give_up_by.is_some_and(|by| Instant::now() >= by)
}

/// [`TIMEOUT`], cut at `give_up_by`, for a request starting now.
fn request_timeout(give_up_by: Option<Instant>) -> Duration {
    give_up_by.map_or(TIMEOUT, |by| {
        by.saturating_duration_since(Instant::now()).min(TIMEOUT)
    })
}

/// Fetches an archive unless the version held, read whole or still on disk, is the one the source
/// serves: its `Last-Modified` goes as `If-Modified-Since`, and the source answers 304.
fn download_one(
    client: &reqwest::blocking::Client,
    entry: &mut Entry,
    abs_path: &Path,
    force: bool,
    give_up_by: Option<Instant>,
) -> Result<()> {
    if let Some(parent) = abs_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut req = client.get(&entry.url);
    let held = entry.fully_ingested || abs_path.exists();
    if !force && held {
        if let Some(lm) = &entry.last_modified {
            req = req.header(reqwest::header::IF_MODIFIED_SINCE, lm);
        }
    }
    // Streamé sur disque, RAM ~constante : un ZIP mensuel peut peser des centaines
    // de Mo. Sur 200, le corps est écrit dans `.part` ; 304/404/autre n'écrivent rien.
    let part_path = path_with_added_extension(abs_path, "part");
    let (status, last_mod, _n) = get_to_file_retrying(&entry.url, &part_path, give_up_by, || {
        req.try_clone()
            .expect("requête GET sans corps stream : clonable")
            .timeout(request_timeout(give_up_by))
            .send()
    })?;
    if status == 304 {
        entry.status = "ok".to_string();
        return Ok(());
    }
    if status == 404 {
        entry.status = "not_found".to_string();
        return Ok(());
    }
    if status != 200 {
        tracing::warn!(url = %entry.url, status, "download HTTP error");
        entry.status = format!("error_http_{status}");
        return Ok(());
    }
    fs::rename(&part_path, abs_path)?;
    if held {
        tracing::info!(
            url = %entry.url,
            held = ?entry.last_modified,
            served = ?last_mod,
            "archive republished, fetched again"
        );
    }

    entry.size = Some(fs::metadata(abs_path)?.len());
    entry.sha256 = Some(sha256_of(abs_path)?);
    entry.last_modified = last_mod;
    entry.fetched_at = Some(Manifest::now_iso_seconds());
    entry.status = "ok".to_string();
    entry.fully_ingested = false;
    Ok(())
}

/// Télécharge le CSV `documents_reverses` d'une juridiction. Absence (404)
/// silencieuse.
fn download_reverses_csv(
    client: &reqwest::blocking::Client,
    jur: &str,
    data_dir: &Path,
    give_up_by: Option<Instant>,
) -> Result<()> {
    let (sub, _, csv_name) = jurisdiction_meta(jur).expect("juridiction opendata connue");
    let url = format!("{OPENDATA_BASE_URL}/{sub}/{csv_name}");
    let dst = data_dir.join("documents_reverses").join(csv_name);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let (status, _, body) = get_with_body_retrying(&url, give_up_by, || {
        client.get(&url).timeout(request_timeout(give_up_by)).send()
    })?;
    match status {
        200 => {
            let bytes = body.expect("statut 200 → corps lu par get_with_body_retrying");
            fs::write(&dst, &bytes)?;
            tracing::info!(jur, octets = bytes.len(), "reverses manifest saved");
        }
        404 => tracing::info!(jur, "no reverses manifest"),
        s => tracing::warn!(jur, status = s, "manifeste reverses HTTP error"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// Serves one archive under a `Last-Modified` the test moves, answering 304 to an
    /// `If-Modified-Since` that names it, and counts the bodies sent.
    fn serve_archive(served: Arc<Mutex<&'static str>>, bodies: Arc<AtomicUsize>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/DTA/2023/12/TA_202312.zip",
            listener.local_addr().unwrap()
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut since = None;
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("if-modified-since") {
                            since = Some(value.trim().to_string());
                        }
                    }
                }
                let last_modified = *served.lock().unwrap();
                let response = if since.as_deref() == Some(last_modified) {
                    "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    bodies.fetch_add(1, Ordering::SeqCst);
                    format!(
                        "HTTP/1.1 200 OK\r\nLast-Modified: {last_modified}\r\n\
                         Content-Length: 2\r\nConnection: close\r\n\r\nPK"
                    )
                };
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        url
    }

    #[test]
    fn an_archive_read_is_fetched_again_once_its_last_modified_moves_and_not_before() {
        let served = Arc::new(Mutex::new("Tue, 02 Jun 2026 22:42:23 GMT"));
        let bodies = Arc::new(AtomicUsize::new(0));
        let url = serve_archive(served.clone(), bodies.clone());
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("TA_202312.zip");
        let mut entry = Entry {
            juridiction: "TA".into(),
            yyyymm: "202312".into(),
            url,
            path: "zips/TA/TA_202312.zip".into(),
            size: None,
            sha256: None,
            last_modified: None,
            fetched_at: None,
            status: default_status(),
            fully_ingested: false,
        };

        download_one(&client, &mut entry, &path, false, None).unwrap();
        assert_eq!(bodies.load(Ordering::SeqCst), 1);
        entry.fully_ingested = true;
        fs::remove_file(&path).unwrap();

        download_one(&client, &mut entry, &path, false, None).unwrap();
        assert_eq!(bodies.load(Ordering::SeqCst), 1);
        assert_eq!(entry.status, "ok");
        assert!(entry.fully_ingested && !path.exists());

        *served.lock().unwrap() = "Thu, 08 Oct 2026 22:14:09 GMT";
        download_one(&client, &mut entry, &path, false, None).unwrap();
        assert_eq!(bodies.load(Ordering::SeqCst), 2);
        assert!(!entry.fully_ingested && path.exists());
        assert_eq!(
            entry.last_modified.as_deref(),
            Some("Thu, 08 Oct 2026 22:14:09 GMT")
        );
    }

    #[test]
    fn build_opendata_url_paths_by_court_and_month() {
        assert_eq!(
            build_opendata_url("TA", "202603"),
            "https://opendata.justice-administrative.fr/DTA/2026/03/TA_202603.zip"
        );
        assert_eq!(
            build_opendata_url("CE", "202101"),
            "https://opendata.justice-administrative.fr/DCE/2021/01/CE_202101.zip"
        );
    }
}
