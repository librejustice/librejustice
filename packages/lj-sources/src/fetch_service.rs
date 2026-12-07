//! A service whose `GET {base}/fetch?url=` answers the origin's status, content type and body.

use crate::error::{Result, SourceError};

/// The service's base, the hosts whose pages it reads and those whose files it reads too.
#[derive(Debug, Clone, Default)]
pub struct FetchService {
    base: String,
    hosts: Vec<String>,
    file_hosts: Vec<String>,
}

fn host_list(hosts: &str) -> Vec<String> {
    hosts
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(str::to_string)
        .collect()
}

impl FetchService {
    /// `hosts` and `file_hosts` comma-separated.
    pub fn new(base: &str, hosts: &str, file_hosts: &str) -> Self {
        Self {
            base: base.to_string(),
            hosts: host_list(hosts),
            file_hosts: host_list(file_hosts),
        }
    }

    pub fn serves(&self, url: &reqwest::Url) -> bool {
        url.host_str()
            .is_some_and(|h| self.hosts.iter().any(|s| s == h))
    }

    pub fn serves_files(&self, url: &reqwest::Url) -> bool {
        url.host_str()
            .is_some_and(|h| self.file_hosts.iter().any(|s| s == h))
    }

    /// Where the service answers for `url`.
    pub fn request(&self, url: &str) -> Result<reqwest::Url> {
        if self.base.is_empty() {
            return Err(SourceError::Invalid(
                "LIBREJUSTICE_FETCH_SERVICE is empty".into(),
            ));
        }
        reqwest::Url::parse_with_params(&format!("{}/fetch", self.base), [("url", url)])
            .map_err(|e| SourceError::Invalid(format!("fetch service {}: {e}", self.base)))
    }
}
