//! The site answers on two hosts: the pages on the web host, the protocol surface (`/mcp`,
//! `/api/`, the OAuth issuer) on the public host. The host the pages left sends each of its
//! pages to the same path on the web host, carrying the reader's session across once.

use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::error::Result;
use crate::oauth::{form_urlencode, sha256, token_urlsafe};
use crate::session;
use crate::state::AppState;

/// Where the handoff lands on the web host.
pub const HANDOFF_PATH: &str = "/internal/auth/handoff";
const HANDOFF_MINUTES: i32 = 1;
const PREFERENCES: [(&str, &str); 2] = [
    ("lang", lj_dtos::READER_LANG_COOKIE),
    ("jurisdiction", lj_dtos::READER_JURISDICTION_COOKIE),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// Stays on the public host: connectors and API clients are registered there.
    Protocol,
    /// Served on every host.
    Shared,
    /// The pages, on the web host.
    Web,
}

pub fn surface(path: &str, indexnow_key: Option<&str>) -> Surface {
    let under = |root: &str| path == root || path.starts_with(&format!("{root}/"));
    let protocol = under("/mcp")
        || under(lj_vocab::files::MCP)
        || path.starts_with("/api/")
        || path == "/openapi.json"
        || matches!(
            path,
            "/oauth/register"
                | "/oauth/authorize"
                | "/oauth/token"
                | "/oauth/revoke"
                | "/oauth/userinfo"
        )
        || path.starts_with("/.well-known/");
    if protocol {
        return Surface::Protocol;
    }
    let key_file =
        |key: &str| path.strip_prefix('/').and_then(|p| p.strip_suffix(".txt")) == Some(key);
    // A provider's round starts where its callback lands, the web host; a callback answers
    // everywhere, for a round started on the former host before the switch.
    let auth = path.starts_with("/internal/auth/") && !path.ends_with("/start");
    let shared = auth
        || under("/admin")
        || path == lj_crawlers::ROBOTS_PATH
        || indexnow_key.is_some_and(key_file)
        || lj_vocab::files::shared(path);
    match shared {
        true => Surface::Shared,
        false => Surface::Web,
    }
}

/// The host an origin names, `librejustice.org` for `https://librejustice.org`.
fn host_of(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

fn requested_host(req: &Request) -> Option<String> {
    let host = match req.headers().get(header::HOST) {
        Some(value) => value.to_str().ok()?.to_string(),
        None => req.uri().host()?.to_string(),
    };
    let host = host
        .rsplit_once(':')
        .map_or(host.as_str(), |(name, _)| name);
    Some(host.to_ascii_lowercase())
}

fn path_and_query(uri: &Uri) -> &str {
    uri.path_and_query().map_or("/", |pq| pq.as_str())
}

fn redirect(status: StatusCode, location: &str) -> Response {
    let mut resp = status.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        resp.headers_mut().insert(header::LOCATION, value);
    }
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    resp
}

fn base(origin: &str) -> &str {
    origin.trim_end_matches('/')
}

/// Whether `headers` came to the host the pages left.
fn on_former_host(state: &AppState, host: &str) -> bool {
    let settings = &state.settings;
    settings
        .web_former_base_url
        .as_deref()
        .is_some_and(|former| host_of(former) == host && host != host_of(&settings.web_base_url))
}

/// One of the cookies the handoff carries: the session or a preference.
fn carries_our_cookie(headers: &HeaderMap) -> bool {
    session::from_headers(headers).is_some()
        || headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|cookies| {
                PREFERENCES
                    .iter()
                    .any(|(_, name)| session::read_cookie(cookies, name).is_some())
            })
}

/// Outermost layer: a page asked of the former host goes to the web host, a protocol path
/// asked of the web host goes to the public host.
pub async fn route(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let Some(host) = requested_host(&req) else {
        return next.run(req).await;
    };
    let settings = &state.settings;
    let surface = surface(req.uri().path(), settings.indexnow_key.as_deref());
    let target = path_and_query(req.uri()).to_string();
    if surface == Surface::Web && on_former_host(&state, &host) {
        let read = matches!(*req.method(), Method::GET | Method::HEAD);
        if read && carries_our_cookie(req.headers()) {
            return match depart(&state, req.headers(), &target).await {
                Ok(resp) => resp,
                Err(e) => e.into_response(),
            };
        }
        let status = match read {
            true => StatusCode::MOVED_PERMANENTLY,
            false => StatusCode::PERMANENT_REDIRECT,
        };
        return redirect(status, &format!("{}{target}", base(&settings.web_base_url)));
    }
    let web = host_of(&settings.web_base_url);
    if surface == Surface::Protocol && host == web && web != host_of(&settings.public_base_url) {
        return redirect(
            StatusCode::PERMANENT_REDIRECT,
            &format!("{}{target}", base(&settings.public_base_url)),
        );
    }
    next.run(req).await
}

/// Sends the browser to `path` on the web host, through the handoff when it still carries a
/// session or a preference of the former host.
pub(crate) async fn to_web(state: &AppState, headers: &HeaderMap, path: &str) -> Result<Response> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|h| {
            h.rsplit_once(':')
                .map_or(h, |(name, _)| name)
                .to_ascii_lowercase()
        });
    if host.is_some_and(|host| on_former_host(state, &host)) && carries_our_cookie(headers) {
        return depart(state, headers, path).await;
    }
    Ok(Redirect::to(&format!("{}{path}", base(&state.settings.web_base_url))).into_response())
}

/// Leaves the former host: the session becomes a token spent once within a minute, the
/// preferences ride in the address, and every cookie of the former host is cleared.
async fn depart(state: &AppState, headers: &HeaderMap, next: &str) -> Result<Response> {
    let mut pairs: Vec<(&str, String)> = vec![("next", next.to_string())];
    if let Some((token, _)) = session::from_headers(headers) {
        if let session::Verdict::Porteur { sub, .. } = session::resolve(state, &token).await {
            let handoff = token_urlsafe(32);
            let conn = state.pool.get().await?;
            conn.execute(
                "INSERT INTO auth_email_tokens (token_sha256, user_sub, purpose, expires_at) \
                 VALUES ($1, $2, 'handoff', now() + make_interval(mins => $3::int))",
                &[&sha256(handoff.as_bytes()).to_vec(), &sub, &HANDOFF_MINUTES],
            )
            .await?;
            session::close(state, &token).await?;
            pairs.push(("t", handoff));
        }
    }
    let cookies = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    for (param, name) in PREFERENCES {
        if let Some(value) = session::read_cookie(cookies, name).filter(|v| preference(v)) {
            pairs.push((param, value));
        }
    }
    let carried = pairs.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(",");
    tracing::info!(
        librejustice.handoff.carried = carried,
        "handoff: leaving the former host"
    );
    let query = form_urlencode(
        &pairs
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect::<Vec<_>>(),
    );
    let location = format!(
        "{}{HANDOFF_PATH}?{query}",
        base(&state.settings.web_base_url)
    );
    let mut resp = redirect(StatusCode::FOUND, &location);
    let clears = session::clear_cookies().into_iter().chain(
        PREFERENCES
            .iter()
            .map(|(_, name)| format!("{name}=; Path=/; Max-Age=0; SameSite=Lax; Secure")),
    );
    for clear in clears {
        let (name, value) = session::header(clear)?;
        resp.headers_mut().append(name, value);
    }
    Ok(resp)
}

/// A preference's value: a two-letter code, as the front writes them.
fn preference(value: &str) -> bool {
    value.len() == 2 && value.bytes().all(|b| b.is_ascii_lowercase())
}

#[derive(Debug, Deserialize)]
pub struct Arrival {
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    jurisdiction: Option<String>,
}

/// Lands on the web host: the token, when one is still good, opens a session for its account,
/// the preferences are set again, and the reader goes on to the page they asked for.
pub async fn arrive(State(state): State<AppState>, Query(q): Query<Arrival>) -> Result<Response> {
    let destination = crate::oidc_auth::destination_interne(q.next.as_deref());
    let mut resp = redirect(StatusCode::FOUND, &destination);
    let mut opened = false;
    if let Some(token) = q.t.as_deref() {
        let conn = state.pool.get().await?;
        let row = conn
            .query_opt(
                "UPDATE auth_email_tokens SET used_at = now() \
                  WHERE token_sha256 = $1 AND purpose = 'handoff' \
                    AND used_at IS NULL AND expires_at > now() \
                 RETURNING user_sub",
                &[&sha256(token.as_bytes()).to_vec()],
            )
            .await?;
        if let Some(row) = row {
            let session = session::open(&state, &row.get::<_, String>("user_sub")).await?;
            let (name, value) = session::header(session::set_cookie(&session))?;
            resp.headers_mut().append(name, value);
            opened = true;
        }
    }
    let values = [q.lang.as_deref(), q.jurisdiction.as_deref()];
    for ((_, name), value) in PREFERENCES.iter().zip(values) {
        if let Some(value) = value.filter(|v| preference(v)) {
            let cookie = format!("{name}={value}; Path=/; Max-Age=31536000; SameSite=Lax; Secure");
            let (header_name, header_value) = session::header(cookie)?;
            resp.headers_mut().append(header_name, header_value);
        }
    }
    tracing::info!(
        librejustice.handoff.token = q.t.is_some(),
        librejustice.handoff.session = opened,
        "handoff: arrived on the web host"
    );
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::{surface, Surface};

    #[test]
    fn the_protocol_surface_stays_with_the_issuer() {
        for path in [
            "/mcp",
            "/mcp/",
            "/mcp/.well-known/oauth-protected-resource",
            "/redact/mcp",
            "/api/search",
            "/openapi.json",
            "/oauth/authorize",
            "/oauth/token",
            "/oauth/register",
            "/oauth/revoke",
            "/oauth/userinfo",
            "/.well-known/oauth-authorization-server",
            "/.well-known/openai-apps-challenge",
        ] {
            assert_eq!(surface(path, None), Surface::Protocol, "{path}");
        }
    }

    #[test]
    fn the_pages_move_with_their_neighbours_of_the_same_prefix() {
        for path in [
            "/",
            "/fr",
            "/ch/decision-search",
            "/decision/fr/abc",
            "/norm/fr/code-civil/1240",
            "/mcp-guide",
            "/api-guide",
            "/fr/api-guide",
            "/redact",
            "/authorize-mcp",
            "/oauth/approve",
            "/internal/search",
            "/sitemap.xml",
            "/sitemaps/sitemap-1.xml.gz",
            "/login",
            "/internal/auth/google/start",
            "/internal/auth/microsoft/start",
        ] {
            assert_eq!(surface(path, Some("k3y")), Surface::Web, "{path}");
        }
    }

    #[test]
    fn sign_in_health_crawler_policy_and_shared_files_answer_everywhere() {
        for path in [
            "/internal/auth/google/callback",
            "/internal/auth/microsoft/callback",
            "/internal/auth/login",
            "/internal/auth/handoff",
            "/admin/health",
            "/robots.txt",
            "/k3y.txt",
            "/pkg/lj-web.abc.wasm",
            "/fonts/geist.woff2",
            "/redact.js",
        ] {
            assert_eq!(surface(path, Some("k3y")), Surface::Shared, "{path}");
        }
        assert_eq!(surface("/k3y.txt", None), Surface::Web);
    }
}
