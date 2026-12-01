//! The two hosts the site answers on: the pages' and the protocol surface's (`/mcp`, `/api/`,
//! the OAuth issuer). The server sets them from its settings before its first render, and the
//! browser receives them with each page.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hosts {
    /// Origin of the pages, without a trailing slash.
    pub web: String,
    /// Origin of the protocol surface, without a trailing slash.
    pub public: String,
}

static HOSTS: OnceLock<Hosts> = OnceLock::new();

/// Set once: by the server as it starts, by the browser as it hydrates.
pub fn init(hosts: Hosts) {
    let _ = HOSTS.set(hosts);
}

/// Panics before [`init`]: every render runs after it.
pub fn hosts() -> &'static Hosts {
    HOSTS.get().expect("site::init runs before any render")
}

/// Origin of the pages, `https://librejustice.org`.
pub fn web() -> &'static str {
    &hosts().web
}

/// Origin of the protocol surface, `https://librejustice.fr`.
pub fn public() -> &'static str {
    &hosts().public
}

/// Absolute address of a path on the web host.
pub fn web_url(path: &str) -> String {
    format!("{}{path}", web())
}

/// Hands the server's hosts to the browser, under the root component.
pub fn provide() {
    let hosts = leptos::prelude::SharedValue::new(|| hosts().clone()).into_inner();
    init(hosts);
}
