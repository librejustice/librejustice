//! CourtListener's quarterly bulk snapshot, each table a bzip2 CSV read as a stream, never stored.

use std::io::{self, BufReader, Read};
use std::thread;
use std::time::Duration;

use bzip2::read::MultiBzDecoder;
use csv::StringRecord;
use reqwest::blocking::{Client, Response};
use reqwest::header::{CONTENT_LENGTH, ETAG, IF_MATCH, RANGE};
use serde_json::{Map, Value};

use crate::error::{Result, SourceError};
use crate::opencaselaw::USER_AGENT;

const BULK_URL: &str = "https://com-courtlistener-storage.s3-us-west-2.amazonaws.com/bulk-data";

/// Reconnections a table's stream may take before the run stops.
const RESUMES: u32 = 30;

/// A table of the snapshot, as its file names it: `opinions`, `opinion-clusters`, `dockets`.
pub fn url(table: &str, snapshot: &str) -> String {
    format!("{BULK_URL}/{table}-{snapshot}.csv.bz2")
}

/// The rows of one table, in file order.
pub struct Table {
    reader: csv::Reader<MultiBzDecoder<BufReader<Body>>>,
    columns: Vec<String>,
}

impl Table {
    pub fn open(proxy: &str, table: &str, snapshot: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "CourtListener's snapshot is read through LIBREJUSTICE_EGRESS_PROXY, which is empty"
                    .into(),
            ));
        }
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(120))
            .build()?;
        let body = Body::open(http, url(table, snapshot))?;
        let mut reader = csv::ReaderBuilder::new()
            .escape(Some(b'\\'))
            .double_quote(false)
            .from_reader(MultiBzDecoder::new(BufReader::with_capacity(1 << 20, body)));
        let columns = reader
            .headers()
            .map_err(invalid)?
            .iter()
            .map(str::to_string)
            .collect();
        Ok(Self { reader, columns })
    }

    /// Reads the next row into `record`, `false` at the end of the file.
    pub fn next(&mut self, record: &mut StringRecord) -> Result<bool> {
        self.reader.read_record(record).map_err(invalid)
    }

    /// How many columns a row holds.
    pub fn width(&self) -> usize {
        self.columns.len()
    }

    /// The position of `column` in each row.
    pub fn column(&self, column: &str) -> Result<usize> {
        self.columns
            .iter()
            .position(|c| c == column)
            .ok_or_else(|| SourceError::Invalid(format!("CourtListener: no column {column}")))
    }

    /// The `wanted` columns of `record` that hold a value, by name.
    pub fn pick(&self, record: &StringRecord, wanted: &[usize]) -> Map<String, Value> {
        wanted
            .iter()
            .filter_map(|&i| {
                let value = record.get(i)?;
                (!value.is_empty()).then(|| (self.columns[i].clone(), Value::from(value)))
            })
            .collect()
    }
}

fn invalid(e: csv::Error) -> SourceError {
    SourceError::Invalid(format!("CourtListener csv: {e}"))
}

/// A file's body, asked again from the byte it stopped at, in the version first answered.
struct Body {
    http: Client,
    url: String,
    etag: Option<String>,
    len: u64,
    pos: u64,
    response: Response,
    resumes: u32,
}

impl Body {
    fn open(http: Client, url: String) -> Result<Self> {
        let response = http.get(&url).send()?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(SourceError::Invalid(format!("{url} answers {status}")));
        }
        let header = |name| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let len = header(CONTENT_LENGTH)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| SourceError::Invalid(format!("{url} names no length")))?;
        Ok(Self {
            etag: header(ETAG),
            http,
            url,
            len,
            pos: 0,
            response,
            resumes: 0,
        })
    }

    fn resume(&mut self, cause: &dyn std::fmt::Display) -> io::Result<()> {
        loop {
            self.resumes += 1;
            if self.resumes > RESUMES {
                return Err(io::Error::other(format!(
                    "{}: {RESUMES} reconnections spent, the last after {cause}",
                    self.url
                )));
            }
            tracing::warn!(url = %self.url, pos = self.pos, len = self.len, %cause, "courtlistener: stream resumed");
            thread::sleep(Duration::from_secs(5 * u64::from(self.resumes.min(12))));
            let mut request = self
                .http
                .get(&self.url)
                .header(RANGE, format!("bytes={}-", self.pos));
            if let Some(etag) = &self.etag {
                request = request.header(IF_MATCH, etag);
            }
            match request.send() {
                Ok(response) if response.status().as_u16() == 206 => {
                    self.response = response;
                    return Ok(());
                }
                Ok(response) if response.status().as_u16() == 412 => {
                    return Err(io::Error::other(format!(
                        "{}: the object changed while it was read",
                        self.url
                    )));
                }
                Ok(response) => {
                    tracing::warn!(url = %self.url, status = response.status().as_u16(), "courtlistener: range refused")
                }
                Err(e) => {
                    tracing::warn!(url = %self.url, error = %e, "courtlistener: range failed")
                }
            }
        }
    }
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.response.read(buf) {
                Ok(0) if self.pos < self.len => self.resume(&"an early end")?,
                Ok(n) => {
                    self.pos += n as u64;
                    return Ok(n);
                }
                Err(e) => self.resume(&e)?,
            }
        }
    }
}
