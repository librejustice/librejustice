//! Canadian courts' Decisia sites: a collection's listing of a year in one language, newest first,
//! and an item's page. Every request leaves through the egress proxy, 30 seconds after the previous one.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use lj_parse::{A2ajLanguage, DecisiaPage};
use regex::Regex;
use tokio::sync::Mutex;

use crate::error::{Result, SourceError};
use crate::html_strip::{decode_entities, strip_html};

pub const USER_AGENT: &str = "LibreJusticeBot/0.1 (+https://librejustice.fr)";
pub const PACE: Duration = Duration::from_secs(30);
const ATTEMPTS: u32 = 5;
/// The items a listing page holds.
pub const PER_PAGE: usize = 25;
/// What the sites serve a client they take for a robot instead of the page asked.
const REFUSAL: &str = "robocop/";

/// A site's answer: the page asked, its absence or its refusal.
pub enum Answer<T> {
    Page(T),
    /// A 404: an item with no page in that language yet.
    Missing,
    Refused,
}

/// A page of a year's items, newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing {
    pub year: i32,
    /// Each item with the language its link names: the listing's own when the item has a page in
    /// it, the other otherwise.
    pub items: Vec<(u64, A2ajLanguage)>,
    /// The year's items over all its pages.
    pub total: usize,
    /// Every year the listing offers, newest first.
    pub years: Vec<i32>,
}

impl Listing {
    pub fn pages(&self) -> usize {
        self.total.div_ceil(PER_PAGE)
    }
}

/// One client for every site: they share one hosting, and its pace.
pub struct DecisiaClient {
    http: reqwest::Client,
    last: Mutex<Option<Instant>>,
    sent: std::sync::atomic::AtomicUsize,
}

impl DecisiaClient {
    pub fn new(proxy: &str) -> Result<Self> {
        if proxy.is_empty() {
            return Err(SourceError::Invalid(
                "the Decisia sites are read through LIBREJUSTICE_EGRESS_PROXY, which is empty"
                    .into(),
            ));
        }
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .proxy(reqwest::Proxy::all(proxy)?)
            .cookie_store(true)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            http,
            last: Mutex::new(None),
            sent: Default::default(),
        })
    }

    /// The requests sent so far.
    pub fn sent(&self) -> usize {
        self.sent.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// GETs `url` at the sites' pace, again after a network failure or a 5xx, up to [`ATTEMPTS`]
    /// times, each wait one pace longer.
    async fn get(&self, url: &str) -> Result<Answer<String>> {
        let mut last = self.last.lock().await;
        for attempt in 1.. {
            if let Some(at) = *last {
                tokio::time::sleep((PACE * attempt).saturating_sub(at.elapsed())).await;
            }
            let sent = self.http.get(url).send().await;
            *last = Some(Instant::now());
            self.sent.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if sent
                .as_ref()
                .is_ok_and(|r| r.status() == reqwest::StatusCode::NOT_FOUND)
            {
                return Ok(Answer::Missing);
            }
            match sent.and_then(reqwest::Response::error_for_status) {
                Err(e)
                    if attempt < ATTEMPTS
                        && (e.is_connect()
                            || e.is_timeout()
                            || e.is_request()
                            || e.status().is_some_and(|s| s.is_server_error())) =>
                {
                    tracing::warn!(attempt, url, error = %e, "decisia: request failed, sent again");
                }
                sent => {
                    let response = sent?;
                    if response.url().path().contains(REFUSAL) {
                        return Ok(Answer::Refused);
                    }
                    let body = response.text().await?;
                    return Ok(if body.contains(REFUSAL) {
                        Answer::Refused
                    } else {
                        Answer::Page(body)
                    });
                }
            }
        }
        unreachable!("the attempts loop returns")
    }

    /// Page `page` of `year`'s items in the `language` listing of `collection`, of the newest year
    /// with `None`.
    pub async fn listing(
        &self,
        collection: &str,
        language: A2ajLanguage,
        year: Option<i32>,
        page: usize,
    ) -> Result<Answer<Listing>> {
        let lang = language.suffix();
        let url = match year {
            Some(year) => format!("{collection}/{lang}/{year}/nav_date.do?page={page}&iframe=true"),
            None => format!("{collection}/{lang}/nav_date.do?page={page}&iframe=true"),
        };
        Ok(match self.get(&url).await? {
            Answer::Page(html) => Answer::Page(
                parse_listing(collection, &html)
                    .ok_or_else(|| SourceError::Invalid(format!("decisia: {url} is no listing")))?,
            ),
            Answer::Missing => Answer::Missing,
            Answer::Refused => Answer::Refused,
        })
    }

    /// The page of item `id` in `lang`, `fr` or `en`, as the site serves it.
    pub async fn item(&self, collection: &str, id: u64, lang: &str) -> Result<Answer<String>> {
        self.get(&format!(
            "{collection}/{lang}/item/{id}/index.do?iframe=true"
        ))
        .await
    }
}

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

/// The items a listing page of `collection` links, its year, its count and the years it offers;
/// `None` for a page that names no selected year or no count.
pub fn parse_listing(collection: &str, html: &str) -> Option<Listing> {
    static SELECTED: OnceLock<Regex> = OnceLock::new();
    static TOTAL: OnceLock<Regex> = OnceLock::new();
    let path = regex::escape(&format!("/{}", collection.splitn(4, '/').nth(3)?));
    let item = Regex::new(&format!(r#"href="{path}/(en|fr)/item/(\d+)/index\.do""#)).ok()?;
    let other_year = Regex::new(&format!(r#"{path}/(?:en|fr)/(\d{{4}})/nav_date\.do""#)).ok()?;
    let year: i32 = regex(
        &SELECTED,
        r#"<li class="selected\s*"><span title="(\d{4})""#,
    )
    .captures(html)?[1]
        .parse()
        .ok()?;
    let total: usize = regex(&TOTAL, r"([\d,]+)&nbsp;r[ée]sult").captures(html)?[1]
        .replace(',', "")
        .parse()
        .ok()?;
    let mut items: Vec<(u64, A2ajLanguage)> = Vec::new();
    for c in item.captures_iter(html) {
        let id = c[2].parse().ok()?;
        let language = if &c[1] == "fr" {
            A2ajLanguage::French
        } else {
            A2ajLanguage::English
        };
        if !items.iter().any(|&(i, _)| i == id) {
            items.push((id, language));
        }
    }
    let mut years: Vec<i32> = other_year
        .captures_iter(html)
        .filter_map(|c| c[1].parse().ok())
        .chain([year])
        .collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    Some(Listing {
        year,
        items,
        total,
        years,
    })
}

/// Markup to text, entities decoded, a `<br>` starting a line, each line's spaces collapsed.
fn lines(html: &str) -> String {
    static BREAK: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let html = regex(&BREAK, r"(?i)<br\s*/?>").replace_all(html, "\n");
    decode_entities(&regex(&TAG, r"(?s)<[^>]*>").replace_all(&html, ""))
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// An item page's title, information table and text. The table leaves its value cells unclosed,
/// so a value runs to the end of its row.
pub fn parse_item(id: u64, html: &str) -> DecisiaPage {
    static TITLE: OnceLock<Regex> = OnceLock::new();
    static ROW: OnceLock<Regex> = OnceLock::new();
    let title = regex(&TITLE, r#"(?s)<h3 class="title">(.*?)</h3>"#)
        .captures(html)
        .map(|c| lines(&c[1]).replace('\n', " "))
        .unwrap_or_default();
    let fields = regex(
        &ROW,
        r#"(?s)<td class="label">(.*?)</td>\s*<td class="metadata">(.*?)</tr>"#,
    )
    .captures_iter(html)
    .map(|c| (lines(&c[1]), lines(&c[2])))
    .collect();
    let text = html
        .find(r#"<div id="document-content">"#)
        .map(|start| {
            let body = &html[start..];
            let end = body
                .find(r#"<div id="lexboxAnnotationHook">"#)
                .unwrap_or(body.len());
            strip_html(&body[..end])
        })
        .unwrap_or_default();
    DecisiaPage {
        id,
        title,
        fields,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_judgment_page_gives_its_unclosed_rows_and_its_text() {
        let html = r#"<h3 class="title">Qu&eacute;bec (Procureur g&eacute;n&eacute;ral) c. SGS Canada inc.</h3>
    <table>
                    <tr>
                        <td class="label">Date</td>
                        <td class="metadata">
                                2026-11-06
                    </tr>
                    <tr>
                        <td class="label">Référence neutre</td>
                        <td class="metadata">
                                2026 CSC 37
                    </tr>
                    <tr>
                        <td class="label">Sujets</td>
                        <td class="metadata">
                                Droit constitutionnel<br/>Relations de travail<br/>
                    </tr>
    </table>
<div id="document-content">
<div class="documentcontent"><p class="MsoNormal">COUR SUPRÊME DU CANADA</p>
<p>Référence&nbsp;: Québec (Procureur général) c. SGS Canada inc., 2026 CSC 37</p>
<p>Procureur général du Québec&nbsp;&nbsp;&nbsp;&nbsp; Appelant</p></div></div>
<div id="lexboxAnnotationHook"></div>
<div id="decisia-reflex2-dialog" title="Lien généré automatiquement par Norma"></div>"#;
        let page = parse_item(21749, html);
        assert_eq!(page.title, "Québec (Procureur général) c. SGS Canada inc.");
        assert_eq!(
            page.fields,
            vec![
                ("Date".to_string(), "2026-11-06".to_string()),
                ("Référence neutre".to_string(), "2026 CSC 37".to_string()),
                (
                    "Sujets".to_string(),
                    "Droit constitutionnel\nRelations de travail".to_string()
                ),
            ]
        );
        assert_eq!(
            page.text,
            "COUR SUPRÊME DU CANADA\nRéférence : Québec (Procureur général) c. SGS Canada inc., 2026 CSC 37\nProcureur général du Québec Appelant"
        );
    }

    #[test]
    fn a_listing_page_gives_its_year_its_count_the_years_offered_and_each_item_s_link_language() {
        let html = r#"<ul class="listing date">
                <li class=""><a target="_parent" href="/fc-cf/decisions/en/2025/nav_date.do" title="2025">2025</a></li>
                <li class="selected "><span title="2026">2026</span></li>
    </ul>
        <h2>1,307&nbsp;result(s)</h2>
<span class="title"><a target="_parent" href="/fc-cf/decisions/en/item/531962/index.do">Lee v. Canada</a></span>
<a target="_blank" href="/fc-cf/decisions/en/531962/1/document.do"></a>
<span class="title"><a target="_parent" href="/fc-cf/decisions/fr/item/531979/index.do">Ndiaye c. Canada</a></span>
<span class="title"><a target="_parent" href="/fc-cf/decisions/en/item/531948/index.do">Isimbi v. Canada</a></span>
<a target="_parent" href="/fc-cf/decisions/en/2026/nav_date.do?page=2">2</a>"#;
        let listing =
            parse_listing("https://decisions.fct-cf.gc.ca/fc-cf/decisions", html).unwrap();
        assert_eq!(listing.year, 2026);
        assert_eq!(
            listing.items,
            vec![
                (531962, A2ajLanguage::English),
                (531979, A2ajLanguage::French),
                (531948, A2ajLanguage::English)
            ]
        );
        assert_eq!(listing.total, 1307);
        assert_eq!(listing.pages(), 53);
        assert_eq!(listing.years, vec![2026, 2025]);
    }
}
