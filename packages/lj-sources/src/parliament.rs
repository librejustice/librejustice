//! The parliament's sources: Assemblée, DILA, Sénat.

use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::error::{Result, SourceError};

pub const AN_REPOSITORY: &str = "https://data.assemblee-nationale.fr/static/openData/repository";
pub const DILA_AN: &str = "https://echanges.dila.gouv.fr/OPENDATA/Questions-Reponses/AN";
pub const SENAT_DUMP: &str = "https://data.senat.fr/data/questions/questions.zip";
pub const SENAT_DOSLEG: &str = "https://data.senat.fr/data/dosleg/dosleg.zip";
pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
const PACE: Duration = Duration::from_secs(2);
const ATTEMPTS: u32 = 5;
/// Resumptions in a row that bring nothing before a transfer fails, each wait twice the last.
const STALLS: u32 = 8;

/// The Assemblée's three question sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnSet {
    Written,
    Government,
    OralWithoutDebate,
}

impl AnSet {
    pub const ALL: [AnSet; 3] = [AnSet::Written, AnSet::Government, AnSet::OralWithoutDebate];

    /// The set's archive in a legislature: the 14th and the 15th carry their numeral, later ones none.
    pub fn archive(self, legislature: u16) -> String {
        let (dir, file) = match self {
            AnSet::Written => ("questions_ecrites", "Questions_ecrites"),
            AnSet::Government => ("questions_gouvernement", "Questions_gouvernement"),
            AnSet::OralWithoutDebate => {
                ("questions_orales_sans_debat", "Questions_orales_sans_debat")
            }
        };
        let numeral = match legislature {
            14 => "_XIV",
            15 => "_XV",
            _ => "",
        };
        format!("{legislature}/questions/{dir}/{file}{numeral}.json.zip")
    }
}

/// The Assemblée's dossiers and documents of a legislature: the 15th carries its numeral, later ones none.
pub fn an_dossiers_archive(legislature: u16) -> String {
    let numeral = if legislature == 15 { "_XV" } else { "" };
    format!("{legislature}/loi/dossiers_legislatifs/Dossiers_Legislatifs{numeral}.json.zip")
}

/// The Assemblée's sitting records of a legislature, Syceron XML, one file per sitting.
pub fn an_debates_archive(legislature: u16) -> String {
    format!("{legislature}/vp/syceronbrut/syseron.xml.zip")
}

pub const SENAT_DEBATES: &str = "https://data.senat.fr/data/debats/cri.zip";

/// The Assemblée's register of every actor and organ since its 11th legislature, one file each.
pub const AN_REGISTER_ARCHIVE: &str = "17/amo/tous_acteurs_mandats_organes_xi_legislature/AMO30_tous_acteurs_tous_mandats_tous_organes_historique.json.zip";

/// The Assemblée's amendments of a legislature, one JSON file each under `json/<dossier>/<text>/`.
pub fn an_amendments_archive(legislature: u16) -> String {
    match legislature {
        15 => "15/loi/amendements_legis/Amendements_XV.json.zip".to_string(),
        l => format!("{l}/loi/amendements_div_legis/Amendements.json.zip"),
    }
}

/// The Sénat's Ameli base, the pg_dump of every amendment since 2001.
pub const SENAT_AMENDMENTS: &str = "https://data.senat.fr/data/ameli/ameli.zip";

/// The files of an archive ending in `suffix`, read one at a time between writes: a sitting each
/// in the Assemblée's debates, a day each in the Sénat's, an amendment each in the Assemblée's.
pub struct Members {
    archive: zip::ZipArchive<std::fs::File>,
    suffix: &'static str,
    next: usize,
}

impl Members {
    pub fn open(zip: &Path, suffix: &'static str) -> Result<Self> {
        Ok(Self {
            archive: zip::ZipArchive::new(std::fs::File::open(zip)?)?,
            suffix,
            next: 0,
        })
    }

    /// The next file's name and bytes.
    pub fn next_member(&mut self) -> Result<Option<(String, Vec<u8>)>> {
        while self.next < self.archive.len() {
            let mut member = self.archive.by_index(self.next)?;
            self.next += 1;
            if !member.name().ends_with(self.suffix) {
                continue;
            }
            let mut xml = Vec::with_capacity(member.size() as usize);
            member.read_to_end(&mut xml)?;
            return Ok(Some((member.name().to_string(), xml)));
        }
        Ok(None)
    }
}

/// A record of the Assemblée's dossiers archive.
pub enum AnRecord {
    Dossier(Value),
    Document(Value),
}

/// Each dossier and document of an Assemblée dossiers archive, one file each under `json/`.
pub fn an_dossier_records(zip: &Path, mut each: impl FnMut(AnRecord)) -> Result<usize> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut count = 0;
    for i in 0..archive.len() {
        let member = archive.by_index(i)?;
        let name = member.name().to_string();
        let (key, wrap): (&str, fn(Value) -> AnRecord) =
            if name.starts_with("json/dossierParlementaire/") {
                ("dossierParlementaire", AnRecord::Dossier)
            } else if name.starts_with("json/document/") {
                ("document", AnRecord::Document)
            } else {
                continue;
            };
        let mut record: Value = serde_json::from_reader(BufReader::new(member))
            .map_err(|e| SourceError::Invalid(format!("{name}: {e}")))?;
        match record.get_mut(key).map(Value::take) {
            Some(inner) => {
                each(wrap(inner));
                count += 1;
            }
            None => return Err(SourceError::Invalid(format!("{name}: no {key}"))),
        }
    }
    Ok(count)
}

pub struct ParliamentClient {
    http: reqwest::Client,
    last: Mutex<Option<Instant>>,
}

impl ParliamentClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "LIBREJUSTICE_EGRESS_PROXY is empty".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            // HTTP/1.1: the Assemblée's server can cut HTTP/2 transfers mid-file.
            .http1_only()
            // DILA serves its `.taz` as `Content-Encoding: gzip`: an issue is kept as the file it is.
            .no_gzip()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(1800))
            .build()?;
        Ok(Self {
            http,
            last: Mutex::new(None),
        })
    }

    /// Sends at the pace, again after a network failure or a 5xx, each wait one pace longer.
    async fn send(&self, request: reqwest::RequestBuilder) -> Result<reqwest::Response> {
        let mut last = self.last.lock().await;
        for attempt in 1.. {
            if let Some(at) = *last {
                tokio::time::sleep((PACE * attempt).saturating_sub(at.elapsed())).await;
            }
            let sent = request
                .try_clone()
                .expect("a request without a streamed body")
                .send()
                .await;
            *last = Some(Instant::now());
            match sent.and_then(reqwest::Response::error_for_status) {
                Err(e)
                    if attempt < ATTEMPTS
                        && (e.is_connect()
                            || e.is_timeout()
                            || e.is_request()
                            || e.status().is_some_and(|s| s.is_server_error())) =>
                {
                    tracing::warn!(attempt, error = %e, "questions: request failed, sent again");
                }
                sent => return Ok(sent?),
            }
        }
        unreachable!("the attempts loop returns")
    }

    pub async fn text(&self, url: &str) -> Result<String> {
        Ok(self.send(self.http.get(url)).await?.text().await?)
    }

    /// A page's bytes, `None` when the site answers 404, a cut transfer resumed by `Range`.
    pub async fn page(&self, url: &str) -> Result<Option<Vec<u8>>> {
        let response = match self.send(self.http.get(url)).await {
            Ok(response) => response,
            Err(SourceError::Http(e)) if e.status() == Some(reqwest::StatusCode::NOT_FOUND) => {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let mut page = Vec::new();
        self.resumed(url, response, &mut page).await?;
        Ok(Some(page))
    }

    pub async fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        Ok(self.send(self.http.get(url)).await?.bytes().await?.to_vec())
    }

    /// `url` into `dest` unless the copy kept is current by `Last-Modified`, a cut transfer resumed by `Range`; whether it came.
    pub async fn file(&self, url: &str, dest: &Path) -> Result<bool> {
        let stamp_path = dest.with_extension("last-modified");
        let mut request = self.http.get(url);
        if dest.exists() {
            if let Ok(stamp) = tokio::fs::read_to_string(&stamp_path).await {
                request = request.header(reqwest::header::IF_MODIFIED_SINCE, stamp.trim());
            }
        }
        let response = self.send(request).await?;
        if response.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(false);
        }
        let stamp = response
            .headers()
            .get(reqwest::header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let part = dest.with_extension("part");
        let mut out = tokio::fs::File::create(&part).await?;
        self.resumed(url, response, &mut out).await?;
        out.flush().await?;
        tokio::fs::rename(&part, dest).await?;
        match stamp {
            Some(stamp) => tokio::fs::write(&stamp_path, stamp).await?,
            None => tokio::fs::remove_file(&stamp_path).await.or_else(|e| {
                (e.kind() == std::io::ErrorKind::NotFound)
                    .then_some(())
                    .ok_or(e)
            })?,
        }
        Ok(true)
    }

    /// `response`'s body into `out`, a cut transfer resumed by `Range` from the bytes it brought,
    /// or read again whole past them when the site answers the range with the whole page; their
    /// count, an error when it is not the length the first answer announced.
    async fn resumed(
        &self,
        url: &str,
        mut response: reqwest::Response,
        out: &mut (impl tokio::io::AsyncWrite + Unpin),
    ) -> Result<u64> {
        let total = response.content_length();
        let (mut have, mut stalls, mut skip) = (0u64, 0, 0u64);
        loop {
            let before = have;
            let cut = loop {
                match response.chunk().await {
                    Ok(Some(bytes)) => {
                        let held = skip.min(bytes.len() as u64);
                        skip -= held;
                        let bytes = &bytes[held as usize..];
                        out.write_all(bytes).await?;
                        have += bytes.len() as u64;
                    }
                    Ok(None) => break None,
                    Err(e) => break Some(e),
                }
            };
            let Some(error) = cut else {
                if total.is_some_and(|t| t != have) {
                    return Err(SourceError::Invalid(format!(
                        "{url}: {have} bytes of {total:?}"
                    )));
                }
                return Ok(have);
            };
            stalls = if have > before { 0 } else { stalls + 1 };
            if stalls == STALLS {
                return Err(error.into());
            }
            tracing::debug!(url, have, error = %error, "parliament: transfer cut, resumed");
            response = loop {
                // A range may come back empty, without its 206, or as the whole page: chunked, with
                // no length, while the Assemblée's CDN has not cached the page (03/12/2026).
                tokio::time::sleep(PACE * (1 << stalls)).await;
                let range = self
                    .http
                    .get(url)
                    .header(reqwest::header::RANGE, format!("bytes={have}-"));
                let answer = self.send(range).await?;
                if answer.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                    skip = 0;
                    break answer;
                }
                if answer.status() == reqwest::StatusCode::OK
                    && answer
                        .content_length()
                        .zip(total)
                        .is_none_or(|(length, total)| length == total)
                {
                    skip = have;
                    break answer;
                }
                stalls += 1;
                if stalls == STALLS {
                    return Err(SourceError::Invalid(format!(
                        "{url}: no range served after a cut, {}",
                        answer.status()
                    )));
                }
            };
        }
    }
}

/// Each record of an Assemblée archive, the object under `question`: one file per question under
/// `json/`, or the 14th's single file of the whole legislature, streamed.
pub fn an_records(zip: &Path, mut each: impl FnMut(Value)) -> Result<usize> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut count = 0;
    for i in 0..archive.len() {
        let member = archive.by_index(i)?;
        if !member.name().ends_with(".json") {
            continue;
        }
        let name = member.name().to_string();
        if !name.starts_with("json/") {
            count += Outer(&mut each)
                .deserialize(&mut serde_json::Deserializer::from_reader(BufReader::new(
                    member,
                )))
                .map_err(|e| SourceError::Invalid(format!("{name}: {e}")))?;
            continue;
        }
        let mut record: Value = serde_json::from_reader(member)
            .map_err(|e| SourceError::Invalid(format!("{name}: {e}")))?;
        match record.get_mut("question").map(Value::take) {
            Some(question) => {
                each(question);
                count += 1;
            }
            None => return Err(SourceError::Invalid(format!("{name}: no question"))),
        }
    }
    Ok(count)
}

/// `{"questionsEcrites": {"question": [...]}}`, each element handed over as it is read.
struct Outer<'f, F>(&'f mut F);
struct Middle<'f, F>(&'f mut F);
struct Items<'f, F>(&'f mut F);

impl<'de, F: FnMut(Value)> DeserializeSeed<'de> for Outer<'_, F> {
    type Value = usize;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<usize, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de, F: FnMut(Value)> Visitor<'de> for Outer<'_, F> {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("the archive's root object")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<usize, A::Error> {
        let mut count = 0;
        while map.next_key::<IgnoredAny>()?.is_some() {
            count += map.next_value_seed(Middle(&mut *self.0))?;
        }
        Ok(count)
    }
}

impl<'de, F: FnMut(Value)> DeserializeSeed<'de> for Middle<'_, F> {
    type Value = usize;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<usize, D::Error> {
        d.deserialize_map(self)
    }
}

impl<'de, F: FnMut(Value)> Visitor<'de> for Middle<'_, F> {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object holding `question`")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<usize, A::Error> {
        let mut count = 0;
        while let Some(key) = map.next_key::<String>()? {
            if key == "question" {
                count += map.next_value_seed(Items(&mut *self.0))?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(count)
    }
}

impl<'de, F: FnMut(Value)> DeserializeSeed<'de> for Items<'_, F> {
    type Value = usize;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> std::result::Result<usize, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de, F: FnMut(Value)> Visitor<'de> for Items<'_, F> {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("the array of questions")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<usize, A::Error> {
        let mut count = 0;
        while let Some(question) = seq.next_element::<Value>()? {
            (self.0)(question);
            count += 1;
        }
        Ok(count)
    }
}

/// The `.taz` issues a folder of DILA's lists, by name.
pub fn dila_issue_names(listing: &str) -> Vec<String> {
    let mut names: Vec<String> = regex::Regex::new(r#"href="(ANQ\d+\.taz)""#)
        .expect("valid regex")
        .captures_iter(listing)
        .map(|c| c[1].to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The `XML1JO_AN*.xml` member of an issue's `.taz`, a tar under gzip, or `compress(1)` until early 2012.
pub fn dila_issue_xml(taz: &[u8]) -> Result<Vec<u8>> {
    let tar = crate::gazette::unlzw(taz)?;
    let mut archive = tar::Archive::new(tar.as_slice());
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().into_owned();
        if path
            .rsplit('/')
            .next()
            .is_some_and(|n| n.starts_with("XML1JO_"))
        {
            let mut xml = Vec::new();
            entry.read_to_end(&mut xml)?;
            return Ok(xml);
        }
    }
    Err(SourceError::Invalid("issue without XML1JO member".into()))
}

/// Each line of a Sénat dump, `questions.sql`, `dosleg.sql` or `ameli.sql`, read as a stream and
/// decoded from the `client_encoding` it declares, UTF-8 or Latin-1.
pub fn senat_lines(zip: &Path, name: &str, mut each: impl FnMut(&str)) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let member = archive.by_name(name)?;
    let mut reader = BufReader::with_capacity(1 << 20, member);
    let (mut bytes, mut line) = (Vec::new(), String::new());
    let mut latin1 = false;
    loop {
        bytes.clear();
        if reader.read_until(b'\n', &mut bytes)? == 0 {
            return Ok(());
        }
        line.clear();
        if latin1 {
            line.extend(bytes.iter().map(|&b| char::from(b)));
        } else {
            line.push_str(
                std::str::from_utf8(&bytes)
                    .map_err(|e| SourceError::Invalid(format!("{name}: {e}")))?,
            );
        }
        if line.starts_with("SET client_encoding") {
            latin1 = line.contains("'LATIN1'");
        }
        each(&line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fourteenth_single_file_hands_over_each_question_in_turn() {
        let json = r#"{"questionsGvt": {"@xmlns": "x", "question": [{"uid": "A"}, {"uid": "B"}]}}"#;
        let mut seen = Vec::new();
        let count = Outer(&mut |q: Value| seen.push(q["uid"].as_str().unwrap().to_string()))
            .deserialize(&mut serde_json::Deserializer::from_str(json))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(seen, ["A", "B"]);
        assert_eq!(
            AnSet::OralWithoutDebate.archive(15),
            "15/questions/questions_orales_sans_debat/Questions_orales_sans_debat_XV.json.zip"
        );
    }

    /// Serves a page whose first transfer is cut, `first`, after `abc`, then
    /// answers the first range it is asked with `whole` and the next with `def`; the ranges
    /// asked, in turn.
    fn serve_cut_page(
        first: &'static str,
        whole: &'static str,
    ) -> (
        String,
        std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>,
    ) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        let ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let asked = ranges.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("range") {
                            range = Some(value.trim().to_string());
                        }
                    }
                }
                let mut asked = asked.lock().unwrap();
                let response = match (&range, asked.len()) {
                    (None, _) => first,
                    (Some(_), 1) => whole,
                    (Some(_), _) => {
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-5/*\r\n\
                                Content-Length: 3\r\nConnection: close\r\n\r\ndef"
                    }
                };
                asked.push(range);
                drop(asked);
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (proxy, ranges)
    }

    const CUT: &str = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabc";

    #[tokio::test]
    async fn a_page_cut_mid_transfer_is_resumed_from_its_last_byte_a_range_refused_asked_again() {
        let (proxy, ranges) = serve_cut_page(
            CUT,
            "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nabcdefg",
        );
        let client = ParliamentClient::new(&proxy).unwrap();
        let page = client
            .page("http://parliament.test/RAPP.html")
            .await
            .unwrap();
        assert_eq!(page.as_deref(), Some(&b"abcdef"[..]));
        assert_eq!(
            *ranges.lock().unwrap(),
            [
                None,
                Some("bytes=3-".to_string()),
                Some("bytes=3-".to_string())
            ]
        );
    }

    #[tokio::test]
    async fn a_page_cut_mid_transfer_is_read_past_its_bytes_when_the_range_comes_whole() {
        for whole in [
            "HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
             6\r\nabcdef\r\n0\r\n\r\n",
        ] {
            let (proxy, ranges) = serve_cut_page(CUT, whole);
            let client = ParliamentClient::new(&proxy).unwrap();
            let page = client
                .page("http://parliament.test/RINF.html")
                .await
                .unwrap();
            assert_eq!(page.as_deref(), Some(&b"abcdef"[..]));
            assert_eq!(
                *ranges.lock().unwrap(),
                [None, Some("bytes=3-".to_string())]
            );
        }
    }

    #[tokio::test]
    async fn a_whole_page_come_back_at_another_length_than_announced_is_an_error() {
        let (proxy, _) = serve_cut_page(
            CUT,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
             7\r\nabcdefg\r\n0\r\n\r\n",
        );
        let client = ParliamentClient::new(&proxy).unwrap();
        let error = client
            .page("http://parliament.test/RINF.html")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("7 bytes of Some(6)"), "{error}");
    }
}
