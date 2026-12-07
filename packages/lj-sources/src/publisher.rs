//! A client for an official publisher: one request at a time, paced, under the LibreJusticeBot
//! user agent, pausing when the publisher refuses.

use std::error::Error as _;
use std::fmt;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use tokio::sync::Mutex;

use crate::error::{Result, SourceError};

pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
const PACE: Duration = Duration::from_secs(2);
const PAUSES: [u64; 3] = [60, 300, 900];
const TIMEOUT: Duration = Duration::from_secs(300);
/// Wallex sends some acts to an ELI address ending in an encoded space, which it answers 400.
const TRAILING_SPACE: &str = "%20";

tokio::task_local! {
    /// The moment the running command must be done by. A pause is taken only if it and one more
    /// request end before it: past that, the publisher is given up rather than waited for.
    pub static GIVE_UP_BY: Instant;
}

/// reqwest's redirects, except one to a path ending in [`TRAILING_SPACE`], handed back unfollowed.
fn redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() > 10 {
            attempt.error("too many redirects")
        } else if attempt.url().path().ends_with(TRAILING_SPACE) {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

/// What a GET answered: its body, or the target of a redirect [`redirects`] did not follow.
enum Answer {
    Body(Vec<u8>),
    Moved(String),
}

fn fits(secs: u64) -> bool {
    GIVE_UP_BY
        .try_with(|by| Instant::now() + Duration::from_secs(secs) + TIMEOUT <= *by)
        .unwrap_or(true)
}

/// One consolidated state of a text: the day it applies from, its file, the day the publisher
/// last modified it when its listing says so, and the identifier of its content when the listing
/// names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consolidation {
    pub applies_from: String,
    pub xml_url: String,
    pub modified: Option<NaiveDate>,
    pub token: Option<u64>,
}

/// The day of an `xsd:dateTime` or `xsd:date` literal, as the publisher's clock reads it.
pub(crate) fn literal_day(literal: &str) -> Result<NaiveDate> {
    literal
        .get(..10)
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
        .ok_or_else(|| SourceError::Invalid(format!("not a date: {literal:?}")))
}

/// How a publisher refuses a request: with a status, or on the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Status(u16),
    /// An HTTP/2 reset or GOAWAY with ENHANCE_YOUR_CALM.
    Calm,
    /// The connection reset, or closed before any answer.
    Dropped,
}

impl Refusal {
    /// The refusal a failed send carries on its connection, if any.
    pub fn on_transport(e: &reqwest::Error) -> Option<Self> {
        std::iter::successors(e.source(), |&e| e.source()).find_map(|e| {
            if let Some(e) = e.downcast_ref::<h2::Error>() {
                (e.is_remote() && e.reason() == Some(h2::Reason::ENHANCE_YOUR_CALM))
                    .then_some(Self::Calm)
            } else if let Some(e) = e.downcast_ref::<hyper::Error>() {
                e.is_incomplete_message().then_some(Self::Dropped)
            } else {
                e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
                    .then_some(Self::Dropped)
            }
        })
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(status) => write!(f, "{status}"),
            Self::Calm => f.write_str("ENHANCE_YOUR_CALM"),
            Self::Dropped => f.write_str("a dropped connection"),
        }
    }
}

pub struct PacedClient {
    pub(crate) http: reqwest::Client,
    publisher: &'static str,
    pace: Duration,
    last: Mutex<Option<Instant>>,
}

impl PacedClient {
    pub fn new(proxy: &str, publisher: &'static str) -> Result<Self> {
        Self::build(proxy, publisher, false, true)
    }

    /// A client that keeps the cookies its publisher sets, for a search held in a session.
    pub fn with_cookies(proxy: &str, publisher: &'static str) -> Result<Self> {
        Self::build(proxy, publisher, true, true)
    }

    /// A client opening a connection per request, for a publisher that drops the one it kept open.
    pub fn without_keep_alive(proxy: &str, publisher: &'static str) -> Result<Self> {
        Self::build(proxy, publisher, false, false)
    }

    fn build(
        proxy: &str,
        publisher: &'static str,
        cookies: bool,
        keep_alive: bool,
    ) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "LIBREJUSTICE_EGRESS_PROXY is empty".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .cookie_store(cookies)
            .pool_max_idle_per_host(if keep_alive { usize::MAX } else { 0 })
            .redirect(redirects())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(120))
            .timeout(TIMEOUT)
            .build()?;
        Ok(Self {
            http,
            publisher,
            pace: PACE,
            last: Mutex::new(None),
        })
    }

    /// Requests `pace` apart rather than two seconds.
    pub fn paced(self, pace: Duration) -> Self {
        Self { pace, ..self }
    }

    /// The page's text, a redirect to a path ending in [`TRAILING_SPACE`] followed without it.
    pub async fn text(&self, url: &str) -> Result<String> {
        let mut at = reqwest::Url::parse(url)
            .map_err(|e| SourceError::Invalid(format!("{url} is not a URL: {e}")))?;
        for _ in 0..3 {
            match self
                .exchange(
                    || self.http.get(at.clone()),
                    Answer::Body,
                    None,
                    Some(Answer::Moved),
                )
                .await?
            {
                Answer::Body(body) => {
                    return String::from_utf8(body)
                        .map_err(|e| SourceError::Invalid(format!("{at} is not UTF-8: {e}")))
                }
                Answer::Moved(location) => {
                    let mut target = location.trim_end();
                    while let Some(trimmed) = target.strip_suffix(TRAILING_SPACE) {
                        target = trimmed.trim_end();
                    }
                    at = at.join(target).map_err(|e| {
                        SourceError::Invalid(format!("{at} redirects to {location}: {e}"))
                    })?;
                }
            }
        }
        Err(SourceError::Invalid(format!(
            "{url} still redirects at {at}"
        )))
    }

    /// One request's status, paced, without pause nor retry.
    pub async fn status(&self, url: &str) -> Result<u16> {
        let mut last = self.last.lock().await;
        if let Some(at) = *last {
            tokio::time::sleep(self.pace.saturating_sub(at.elapsed())).await;
        }
        *last = Some(Instant::now());
        Ok(self.http.get(url).send().await?.status().as_u16())
    }

    /// One request's status and body, paced, without pause nor retry.
    pub async fn answer(
        &self,
        request: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<(u16, Vec<u8>)> {
        let mut last = self.last.lock().await;
        if let Some(at) = *last {
            tokio::time::sleep(self.pace.saturating_sub(at.elapsed())).await;
        }
        *last = Some(Instant::now());
        let response = request().send().await?;
        let status = response.status().as_u16();
        Ok((status, response.bytes().await?.to_vec()))
    }

    /// A 403, a 429, a 5xx, a failed or stalled connection or an answer cut short pauses then
    /// retries, three times or until a pause no longer fits before [`GIVE_UP_BY`]; then a 403, a
    /// 429 or a [`Refusal::on_transport`] is [`SourceError::Refused`], a 5xx
    /// [`SourceError::Invalid`], another connection failure its error.
    pub async fn send(&self, request: impl Fn() -> reqwest::RequestBuilder) -> Result<Vec<u8>> {
        self.exchange(request, |body| body, None, None).await
    }

    /// [`Self::send`], `None` when the publisher answers 404.
    pub async fn send_found(
        &self,
        request: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<Option<Vec<u8>>> {
        self.exchange(request, Some, Some(None), None).await
    }

    async fn exchange<T>(
        &self,
        request: impl Fn() -> reqwest::RequestBuilder,
        found: impl Fn(Vec<u8>) -> T,
        missing: Option<T>,
        moved: Option<fn(String) -> T>,
    ) -> Result<T> {
        let mut last = self.last.lock().await;
        let url = || {
            request()
                .build()
                .map(|r| r.url().to_string())
                .unwrap_or_default()
        };
        for (attempt, pause) in PAUSES.iter().map(Some).chain([None]).enumerate() {
            if let Some(at) = *last {
                tokio::time::sleep(self.pace.saturating_sub(at.elapsed())).await;
            }
            *last = Some(Instant::now());
            let response = match (request().send().await, pause) {
                (Ok(response), _) => response,
                (Err(e), Some(&secs)) if fits(secs) => {
                    tracing::warn!(
                        publisher = self.publisher,
                        attempt,
                        pause_s = secs,
                        error = %e,
                        "publisher unreachable, pausing"
                    );
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    continue;
                }
                (Err(e), _) => {
                    return Err(match Refusal::on_transport(&e) {
                        Some(refusal) => SourceError::Refused {
                            publisher: self.publisher,
                            refusal,
                            url: url(),
                        },
                        None => e.into(),
                    })
                }
            };
            let status = response.status().as_u16();
            if status == 404 {
                if let Some(missing) = missing {
                    return Ok(missing);
                }
            }
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|l| l.to_str().ok());
            if let (Some(moved), Some(location), true) =
                (moved, location, response.status().is_redirection())
            {
                return Ok(moved(location.to_owned()));
            }
            match (status, pause) {
                (200 | 206, _) => match (response.bytes().await, pause) {
                    (Ok(body), _) => return Ok(found(body.to_vec())),
                    (Err(e), Some(&secs)) if fits(secs) => {
                        tracing::warn!(
                            publisher = self.publisher,
                            attempt,
                            pause_s = secs,
                            error = %e,
                            "publisher dropped its answer, pausing"
                        );
                        tokio::time::sleep(Duration::from_secs(secs)).await;
                    }
                    (Err(e), _) => return Err(e.into()),
                },
                (403 | 429 | 500..=599, Some(&secs)) if fits(secs) => {
                    tracing::warn!(
                        publisher = self.publisher,
                        status,
                        attempt,
                        pause_s = secs,
                        "publisher refuses, pausing"
                    );
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                }
                (403 | 429, _) => {
                    return Err(SourceError::Refused {
                        publisher: self.publisher,
                        refusal: Refusal::Status(status),
                        url: url(),
                    })
                }
                _ => {
                    return Err(SourceError::Invalid(format!(
                        "{} answers {status} for {} after {attempt} pauses",
                        self.publisher,
                        url()
                    )))
                }
            }
        }
        unreachable!("the last attempt returns")
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use std::time::{Duration, Instant};

    use super::{PacedClient, Refusal, GIVE_UP_BY};

    async fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        (listener, url)
    }

    #[tokio::test]
    async fn a_reset_asking_for_calm_or_a_dropped_connection_is_a_refusal() {
        let (h2c, h1) = (
            reqwest::Client::builder()
                .no_proxy()
                .http2_prior_knowledge()
                .build()
                .unwrap(),
            reqwest::Client::builder().no_proxy().build().unwrap(),
        );

        let (calm, url) = listener().await;
        tokio::spawn(async move {
            let mut socket = calm.accept().await.unwrap().0;
            socket.read_exact(&mut [0; 24]).await.unwrap();
            loop {
                let mut head = [0; 9];
                socket.read_exact(&mut head).await.unwrap();
                let len = u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize;
                socket.read_exact(&mut vec![0; len]).await.unwrap();
                if head[3] == 0x1 {
                    break;
                }
            }
            // An empty SETTINGS, then RST_STREAM on stream 1 with ENHANCE_YOUR_CALM.
            let frames = [
                0, 0, 0, 0x4, 0, 0, 0, 0, 0, 0, 0, 4, 0x3, 0, 0, 0, 0, 1, 0, 0, 0, 11,
            ];
            socket.write_all(&frames).await.unwrap();
            let _ = socket.read(&mut [0; 4096]).await;
        });
        let e = h2c.get(url).send().await.unwrap_err();
        assert_eq!(Refusal::on_transport(&e), Some(Refusal::Calm));

        let (empty, url) = listener().await;
        tokio::spawn(async move {
            let mut socket = empty.accept().await.unwrap().0;
            let _ = socket.read(&mut [0; 4096]).await;
        });
        let e = h1.get(url).send().await.unwrap_err();
        assert_eq!(Refusal::on_transport(&e), Some(Refusal::Dropped));

        let (closed, url) = listener().await;
        drop(closed);
        let e = h1.get(url).send().await.unwrap_err();
        assert_eq!(Refusal::on_transport(&e), None);
    }

    #[tokio::test]
    async fn a_redirect_to_an_address_ending_in_a_space_is_followed_without_it() {
        let (proxy, url) = listener().await;
        tokio::spawn(async move {
            loop {
                let mut socket = proxy.accept().await.unwrap().0;
                let mut request = vec![0; 4096];
                let n = socket.read(&mut request).await.unwrap();
                let line = String::from_utf8_lossy(&request[..n]);
                let path = line.split(' ').nth(1).unwrap().to_owned();
                let answer = if path.ends_with("/contents/acts/5/5145.html") {
                    "301 Moved Permanently\r\nLocation: /eli/loi-decret/2001/01/02/2000003794%20"
                } else if path.ends_with("/eli/loi-decret/2001/01/02/2000003794") {
                    "200 OK\r\nContent-Length: 3"
                } else {
                    "400 Bad Request"
                };
                let answer = format!("HTTP/1.1 {answer}\r\nConnection: close\r\n\r\nact");
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let client = PacedClient::new(&url, "wallex")
            .unwrap()
            .paced(Duration::ZERO);
        let page = client.text("http://wallex.test/contents/acts/5/5145.html");
        assert_eq!(page.await.unwrap(), "act");
    }

    #[tokio::test]
    async fn a_publisher_that_stops_answering_is_given_up_before_the_command_deadline() {
        let (closed, proxy) = listener().await;
        drop(closed);
        let client = PacedClient::new(&proxy, "closed").unwrap();
        let by = Instant::now() + Duration::from_secs(300);
        let read = GIVE_UP_BY.scope(by, client.text("http://publisher.invalid/"));
        let read = tokio::time::timeout(Duration::from_secs(10), read).await;
        assert!(matches!(read, Ok(Err(_))));
    }
}
