//! The UN Digital Library through the egress proxy: its search as MARCXML, and a record's files.

use std::time::Duration;

use crate::error::Result;
use crate::publisher::PacedClient;

const BASE: &str = "https://digitallibrary.un.org";
/// The library's robots.txt asks for five seconds between two requests.
const PACE: Duration = Duration::from_secs(5);
/// The library's ceiling on the records of one search page.
pub const PAGE: usize = 200;
const TAGS: &str = "001,041,191,245,269,500,650,710,856,981,989";

pub struct UndlClient {
    http: PacedClient,
}

impl UndlClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            http: PacedClient::new(proxy, "digitallibrary.un.org")?.paced(PACE),
        })
    }

    /// The records `query` finds, from the `from`th on, one-based.
    pub async fn search(&self, query: &str, from: usize) -> Result<String> {
        let mut url = reqwest::Url::parse(&format!("{BASE}/search")).expect("the base is a URL");
        url.query_pairs_mut()
            .append_pair("ln", "en")
            .append_pair("p", query)
            .append_pair("of", "xm")
            .append_pair("ot", TAGS)
            .append_pair("rg", &PAGE.to_string())
            .append_pair("jrec", &from.to_string());
        self.http.text(url.as_str()).await
    }

    pub async fn file(&self, url: &str) -> Result<Option<Vec<u8>>> {
        self.http.send_found(|| self.http.http.get(url)).await
    }
}
