//! Digitech's public portals of local acts: Webdelib+ pages, WebDelib searches, Arcade's API.

use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::Deserialize;

use crate::html_strip::decode_entities;

/// The rows a WebDelib search answers at most.
pub const WEBDELIB_CAP: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Product {
    WebdelibPlus,
    WebDelib,
    Arcade,
}

impl Product {
    /// The feed kind it is stored under.
    pub fn kind(self) -> &'static str {
        match self {
            Self::WebdelibPlus => "webdelibplus",
            Self::WebDelib => "webdelib",
            Self::Arcade => "arcade",
        }
    }

    pub fn of(kind: &str) -> Option<Self> {
        [Self::WebdelibPlus, Self::WebDelib, Self::Arcade]
            .into_iter()
            .find(|p| p.kind() == kind)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::WebdelibPlus => "Webdelib+",
            Self::WebDelib => "WebDelib",
            Self::Arcade => "Arcade",
        }
    }
}

/// An act as a portal page lists it, `file` the token or the path its file is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageAct {
    pub number: Option<String>,
    pub subject: Option<String>,
    pub date: Option<NaiveDate>,
    pub kind: Option<String>,
    /// The assembly or the type the page files it under.
    pub label: Option<String>,
    pub file: String,
}

/// `délibération`, `arrêté`, `décision` or `procès-verbal` when the label names one, else the label.
pub fn kind_of(label: &str) -> Option<String> {
    let label = label.trim();
    let folded = fold(label);
    let kind = if folded.contains("deliber") {
        "délibération"
    } else if folded.contains("arrete") {
        "arrêté"
    } else if folded.contains("decision") {
        "décision"
    } else if folded.contains("proces-verbal")
        || folded.contains("proces verbal")
        || folded == "pv"
        || folded.starts_with("pv ")
    {
        "procès-verbal"
    } else if label.is_empty() {
        return None;
    } else {
        return Some(label.to_string());
    };
    Some(kind.to_string())
}

/// Lowercase, without the accents French writes.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("regex"));
static TD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<t[dh]\b[^>]*>(.*?)</t[dh]>").expect("regex"));
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*"([^"]*)"[^>]*>(.*?)</a>"#).expect("regex")
});
static TITLE_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\stitle\s*=\s*"([^"]*)""#).expect("regex"));
static DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,2})/(\d{1,2})/(\d{4})\b").expect("regex"));

/// A cell's text: tags dropped, entities decoded, whitespace collapsed.
fn text(html: &str) -> String {
    let flat = TAG.replace_all(html, " ");
    decode_entities(&flat)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn non_empty(s: String) -> Option<String> {
    let s = s.trim().trim_matches('-').trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The years a portal's date may name; outside them it is a placeholder (`1900-01-01`) or a typo.
const YEARS: std::ops::RangeInclusive<i32> = 1950..=2100;

/// The first `DD/MM/YYYY` in `s`.
pub fn day(s: &str) -> Option<NaiveDate> {
    let c = DAY.captures(s)?;
    NaiveDate::from_ymd_opt(c[3].parse().ok()?, c[2].parse().ok()?, c[1].parse().ok()?)
        .filter(|d| YEARS.contains(&d.year()))
}

/// The value of `name` in a query string, as written.
fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    let query = query.split_once('?').map_or(query, |(_, q)| q);
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
}

/// A séance's day as Webdelib+ writes it in a link, `20-11-2026` or `20261120`.
fn seance_day(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%d-%m-%Y")
        .or_else(|_| NaiveDate::parse_from_str(s, "%Y%m%d"))
        .ok()
}

/// A séance on Webdelib+'s séances pages, `href` its acts' page under `jsp/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agenda {
    pub href: String,
    pub date: NaiveDate,
    pub assembly: String,
}

/// A Webdelib+ séances page: its séances, the files of whole séances, the pages its menu offers.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Seances {
    pub agendas: Vec<Agenda>,
    pub minutes: Vec<PageAct>,
    pub archives: bool,
    /// `summary_orders.jsp`, `summary_decisions.jsp` when the menu links them.
    pub summaries: Vec<String>,
}

static AGENDA_HREF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"href\s*=\s*"(?:\.\./jsp/)?(seance_agenda\.jsp\?[^"]*)""#).expect("regex")
});
static MENU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"location\.href\s*=\s*'(?:\.\./jsp/)?(summary_[a-z]+\.jsp)").expect("regex")
});

pub fn seances(html: &str) -> Seances {
    let mut s = Seances {
        archives: html.contains("seances_archives.jsp"),
        ..Seances::default()
    };
    for c in AGENDA_HREF.captures_iter(html) {
        let href = decode_entities(&c[1]);
        let date = param(&href, "date").and_then(seance_day);
        let (Some(date), Some(assembly)) = (date, param(&href, "assembly")) else {
            continue;
        };
        let assembly = assembly.replace("%20", " ").trim().to_string();
        s.agendas.push(Agenda {
            href: href.clone(),
            date,
            assembly,
        });
    }
    for c in LINK.captures_iter(html) {
        let href = decode_entities(&c[1]);
        if !href.contains("openfile.jsp") {
            continue;
        }
        let (Some(token), Some(name)) = (param(&href, "pdf"), param(&href, "name")) else {
            continue;
        };
        let title = TITLE_ATTR.captures(&c[0]).map(|t| text(&t[1]));
        let label = name.rsplit_once(" du ").map_or(name, |(label, _)| label);
        s.minutes.push(PageAct {
            number: None,
            subject: title
                .and_then(non_empty)
                .or_else(|| non_empty(name.to_string())),
            date: day(name),
            kind: kind_of(label),
            label: None,
            file: token.to_string(),
        });
    }
    for c in MENU.captures_iter(html) {
        if !s.summaries.iter().any(|x| x == &c[1]) {
            s.summaries.push(c[1].to_string());
        }
    }
    s
}

/// The rows of a Webdelib+ acts table, the kind its section's title or its second column's.
fn table_acts(html: &str) -> Vec<PageAct> {
    let mut acts = Vec::new();
    let (mut section, mut column) = (None::<String>, None::<String>);
    for chunk in html.split("<tr") {
        if let Some(h) = chunk.rfind("<center><h3>") {
            let rest = &chunk[h + "<center><h3>".len()..];
            section = rest.find("</h3>").map(|end| text(&rest[..end]));
        }
        if chunk.contains("<b>Num") {
            column = TD.captures_iter(chunk).nth(1).map(|c| text(&c[1]));
        }
        let Some(at) = chunk.find("class=\"tableActe\"") else {
            continue;
        };
        let number = TD.captures(&chunk[..at]).map(|c| text(&c[1]));
        let open = chunk[at..].find('>').map_or(chunk.len(), |i| at + i + 1);
        let after = &chunk[open..];
        let end = [after.find("<td"), after.find("</td>"), after.find("</tr>")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(after.len());
        let cell = &after[..end];
        let subject = text(&cell[..cell.find("<a ").unwrap_or(cell.len())]);
        let main = LINK
            .captures_iter(cell)
            .find(|l| !text(&l[2]).eq_ignore_ascii_case("annexe") && l[1].contains("pdf="));
        let Some(main) = main else {
            continue;
        };
        let href = decode_entities(&main[1]);
        let Some(token) = param(&href, "pdf") else {
            continue;
        };
        let date = TD
            .captures_iter(&after[end..])
            .find_map(|c| day(&text(&c[1])));
        let kind = section
            .as_deref()
            .filter(|s| fold(s) != "sommaire")
            .or(column.as_deref())
            .and_then(kind_of);
        acts.push(PageAct {
            number: number.and_then(non_empty),
            subject: non_empty(subject),
            date,
            kind,
            label: None,
            file: token.to_string(),
        });
    }
    acts
}

/// The acts a séance's agenda page lists, undated: they take the séance's day.
pub fn agenda(html: &str) -> Vec<PageAct> {
    let mut acts = table_acts(html);
    for a in &mut acts {
        a.date = None;
    }
    acts
}

/// A month of a Webdelib+ summary page, `summary_orders.jsp` or `summary_decisions.jsp`.
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    pub acts: Vec<PageAct>,
    /// The first year its selector offers.
    pub first_year: Option<i32>,
    /// The month shown, `(year, month)`.
    pub shown: Option<(i32, u32)>,
}

static YEAR_INPUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<input id="year"[^>]*>"#).expect("regex"));
static ATTR_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\b(min|value)="(\d+)""#).expect("regex"));
static SELECTED_MONTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<option value="(\d{2})"\s*selected"#).expect("regex"));

pub fn summary(html: &str) -> Summary {
    let input = YEAR_INPUT.find(html).map_or("", |m| m.as_str());
    let attr = |name: &str| {
        ATTR_NUM
            .captures_iter(input)
            .find(|c| &c[1] == name)
            .and_then(|c| c[2].parse::<i32>().ok())
    };
    let month = SELECTED_MONTH
        .captures(html)
        .and_then(|c| c[1].parse::<u32>().ok());
    Summary {
        acts: table_acts(html),
        first_year: attr("min"),
        shown: attr("value").zip(month),
    }
}

/// The file of the Webdelib+ act whose token is `token`, without the page that opens it.
pub fn download_file(base: &str, token: &str) -> String {
    format!("{base}/jsp/downloadFile.jsp?pdf={token}")
}

static OPTION_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<option[^>]*value="?(?:[^">]*?\b(\d{2}/\d{2}/\d{4})|(\d{8}))"#).expect("regex")
});

/// The first séance a WebDelib search form offers in its selector of séances.
pub fn webdelib_first_day(form: &str) -> Option<NaiveDate> {
    OPTION_DAY
        .captures_iter(form)
        .filter_map(|c| match (c.get(1), c.get(2)) {
            (Some(d), _) => day(d.as_str()),
            (_, Some(d)) => NaiveDate::parse_from_str(d.as_str(), "%Y%m%d").ok(),
            _ => None,
        })
        .min()
}

/// A WebDelib search's answer: how many acts it found, and those it lists.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Results {
    pub total: usize,
    pub acts: Vec<PageAct>,
}

static TOTAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"nbTotalLines\s*=\s*(\d+)").expect("regex"));
static OPEN_DOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"f_openDoc\(\s*["']([^"']+)["']"#).expect("regex"));

/// A WebDelib result page's rows, read by their columns' headers, a row's first document its act,
/// its kind named by its assembly: a `Type` column is the séance's.
pub fn webdelib_results(html: &str) -> Results {
    let mut r = Results::default();
    let Some(table) = html.find("id=\"tableSortable\"").map(|i| &html[i..]) else {
        return r;
    };
    let mut rows = table.split("<td id=\"identifiant\"");
    let header: Vec<String> = rows
        .next()
        .map(|h| TD.captures_iter(h).map(|c| fold(&text(&c[1]))).collect())
        .unwrap_or_default();
    let at = |pred: &dyn Fn(&str) -> bool| header.iter().position(|h| pred(h));
    let number = at(&|h| h == "n°" || h == "no" || h == "numero");
    let subject = at(&|h| h.starts_with("titre") || h.starts_with("objet"));
    let act_date = at(&|h| h.starts_with("date de l") && h.ends_with("acte"));
    let date = at(&|h| {
        h == "date" || h.starts_with("date de seance") || h.starts_with("date de la seance")
    });
    let assembly = at(&|h| h.starts_with("assembl"));
    for row in rows {
        let row = row.split("</tr>").next().unwrap_or(row);
        let cells: Vec<String> = std::iter::once(String::new())
            .chain(TD.captures_iter(row).map(|c| text(&c[1])))
            .collect();
        let cell = |i: Option<usize>| i.and_then(|i| cells.get(i).cloned()).and_then(non_empty);
        let Some(file) = OPEN_DOC.captures(row) else {
            continue;
        };
        let label = cell(assembly);
        let kind = label
            .as_deref()
            .filter(|l| fold(l).contains("arrete") || fold(l).contains("decision"))
            .and_then(kind_of)
            .unwrap_or_else(|| "délibération".to_string());
        r.acts.push(PageAct {
            number: cell(number),
            subject: cell(subject),
            date: cell(act_date)
                .as_deref()
                .and_then(day)
                .or_else(|| cell(date).as_deref().and_then(day)),
            kind: Some(kind),
            label,
            file: file[1].trim_start_matches('/').to_string(),
        });
    }
    r.total = TOTAL
        .captures(html)
        .and_then(|c| c[1].parse().ok())
        .unwrap_or(r.acts.len());
    r
}

/// The file at `path` under a WebDelib application, where its open-file servlet sends a browser.
pub fn webdelib_file(base: &str, path: &str) -> String {
    format!("{base}/files/unzip/{}", path.trim_start_matches('/'))
}

/// The file a WebDelib open-file URL serves through a page whose script redirects to it.
pub fn webdelib_open_file(url: &str) -> Option<String> {
    let (base, query) = url.split_once("/servlet/WebDelibOpenFileServlet?")?;
    let path = param(query, "fileName").filter(|p| !p.is_empty())?;
    Some(webdelib_file(base, path))
}

/// The open-file servlet's page for a WebDelib file.
pub fn webdelib_servlet(file: &str) -> Option<String> {
    let (base, path) = file.split_once("/files/unzip/")?;
    Some(format!(
        "{base}/servlet/WebDelibOpenFileServlet?fileName={}",
        path.trim_start_matches('/')
    ))
}

/// Arcade's entities search, `filter` in its specification syntax, oldest entity first.
pub fn arcade_search(base: &str, view: &str, filter: &str, page: usize, size: usize) -> String {
    let mut url = reqwest::Url::parse(&format!(
        "{base}/public/api/entities/search/findBySpecification"
    ))
    .expect("an Arcade base is an absolute URL");
    url.query_pairs_mut()
        .append_pair("viewName", view)
        .append_pair("filter", filter)
        .append_pair("page", &page.to_string())
        .append_pair("size", &size.to_string())
        .append_pair("sort", "id,asc");
    url.to_string()
}

/// The configuration of an Arcade portal, its views by name.
pub fn arcade_conf(base: &str) -> String {
    format!("{base}/public/api/applications/defaultConf")
}

/// The file of the Arcade document whose content is `content_id`.
pub fn arcade_content(base: &str, content_id: &str) -> String {
    format!("{base}/arcade/api/entities/content/{content_id}")
}

/// The first second of `day` as Arcade's filters write it.
pub fn arcade_since(day: NaiveDate) -> String {
    format!("{}000000", day.format("%Y%m%d"))
}

#[derive(Debug, Deserialize)]
pub struct ArcadePage {
    #[serde(default)]
    pub content: Vec<Entity>,
    pub page: ArcadePageInfo,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArcadePageInfo {
    pub total_elements: usize,
    pub total_pages: usize,
}

/// An Arcade entity: a séance, a report or an act folder, or a document.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub id: i64,
    pub name: Option<String>,
    pub parent_id: Option<i64>,
    pub content_id: Option<String>,
    pub mime_type: Option<String>,
    pub publication_date: Option<String>,
    pub entity_type_code: String,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
    #[serde(default)]
    pub children: Vec<Entity>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parameter {
    pub property_type_code: String,
    pub value: Option<serde_json::Value>,
}

impl Entity {
    /// A parameter's value, `None` for an empty one or Arcade's `"None"`.
    pub fn param(&self, code: &str) -> Option<String> {
        let value = self
            .parameters
            .iter()
            .find(|p| p.property_type_code == code)?
            .value
            .as_ref()?;
        let s = match value {
            serde_json::Value::String(s) => s.trim().to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => return None,
        };
        (!s.is_empty() && s != "None" && s != "null").then_some(s)
    }

    /// A date parameter, written `20261130000000`.
    pub fn param_day(&self, code: &str) -> Option<NaiveDate> {
        let v = self.param(code)?;
        NaiveDate::parse_from_str(v.get(..8)?, "%Y%m%d")
            .ok()
            .filter(|d| YEARS.contains(&d.year()))
    }

    pub fn published(&self) -> Option<NaiveDate> {
        let v = self.publication_date.as_deref()?;
        NaiveDate::parse_from_str(v.get(..10)?, "%Y-%m-%d")
            .ok()
            .filter(|d| YEARS.contains(&d.year()))
    }

    /// Every entity under it, itself first.
    pub fn walk(&self) -> Vec<&Entity> {
        let mut all = vec![self];
        let mut i = 0;
        while i < all.len() {
            let children = &all[i].children;
            all.extend(children.iter());
            i += 1;
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(y, m, day)
    }

    #[test]
    fn a_webdelibplus_seances_page_gives_its_seances_its_minutes_and_its_menu() {
        let html = r#"<li onclick="location.href='../jsp/summary_orders.jsp?role=usager';">Arrêtés</li>
<li onclick="location.href='../jsp/summary_decisions.jsp?role=usager';">Décisions</li>
<a href="../jsp/seances_archives.jsp?role=usager">Archives</a>
<td class="tableDate"><a href="../jsp/seance_agenda.jsp?date=22-05-2026&assembly=Commission permanente&type=apres&role=usager" title="x">Délibérations</a></td>
<td class="tableDate"><a href="../jsp/seance_agenda.jsp?date=20261116&amp;assembly=Conseil%20Municipal&amp;type=apres&amp;role=usager">Délibérations</a></td>
<a target="_blank" href="../jsp/openfile.jsp?show=1&name=Procès-verbal du 23/01/2026&pdf=Ppz9%2BKy%3D" title="Procès-verbal de la séance du 23 janvier 2026">Procès-verbal</a>
<a target="_blank" href="../jsp/openfile.jsp?show=1&name= du 27/02/2026&pdf=O%2Bov" title=" de la séance du 27 février 2026"></a>
<a target="_blank" href="../jsp/openfile.jsp?show=1&name=Ordre du jour du 12/03/2026&pdf=K7a" title="">Ordre du jour</a>"#;
        let s = seances(html);
        assert!(s.archives);
        assert_eq!(s.summaries, ["summary_orders.jsp", "summary_decisions.jsp"]);
        assert_eq!(
            s.agendas
                .iter()
                .map(|a| (a.date, a.assembly.as_str()))
                .collect::<Vec<_>>(),
            [
                (d(2026, 5, 22).unwrap(), "Commission permanente"),
                (d(2026, 11, 16).unwrap(), "Conseil Municipal")
            ]
        );
        assert_eq!(
            s.agendas[1].href,
            "seance_agenda.jsp?date=20261116&assembly=Conseil%20Municipal&type=apres&role=usager"
        );
        assert_eq!(s.minutes.len(), 3);
        assert_eq!(
            (
                s.minutes[0].kind.as_deref(),
                s.minutes[0].date,
                s.minutes[0].file.as_str()
            ),
            (Some("procès-verbal"), d(2026, 1, 23), "Ppz9%2BKy%3D")
        );
        assert_eq!(
            (
                s.minutes[1].kind.as_deref(),
                s.minutes[1].subject.as_deref()
            ),
            (None, Some("de la séance du 27 février 2026"))
        );
        assert_eq!(s.minutes[2].kind.as_deref(), Some("Ordre du jour"));
    }

    #[test]
    fn an_agenda_row_is_its_number_its_subject_and_the_file_that_is_no_annex() {
        let html = r#"<center><h3>DELIBERATIONS</h3></center><h3>1 - Solidarité</h3><br><table style="width:100%"><thead><tr><td><b>Numéro</b></td><td><b>Délibération</b></td><td><b>Date de retour préfecture</b></td><td><b>Date de publication</b></td></tr></thead><tr style="width:100%"><td style="white-space:nowrap;width:10%;">CD261120-12B01</td></td><td class="tableActe" style="width:60%;">Décision Modificative n° 1 pour 2026 : &quot;Solidarité&quot;. - <a href="../jsp/openfile.jsp?datePub=20/11/2026&dateRetLega=20/11/2026&name=Acte n° CD261120-12B01&pdf=Ppz9%2FKyP%3D" target="_blank" title="Acte numéro CD261120-12B01">Délibération</a> - <a href="../jsp/openfile.jsp?datePub=20/11/2026&name=Acte n° CD261120-12B01&pdf=Annex%2B1" target="_blank" title="APCP">Annexe</a><td>20/11/2026</td><td>20/11/2026</td></tr><tr style="width:100%"><td>CD261120-12B02</td></td><td class="tableActe">Subventions - <a href="../jsp/openfile.jsp?name=x&pdf=Only%2BAnnex">Annexe</a><td>20/11/2026</td><td>20/11/2026</td></tr></table>"#;
        assert_eq!(
            agenda(html),
            [PageAct {
                number: Some("CD261120-12B01".to_string()),
                subject: Some("Décision Modificative n° 1 pour 2026 : \"Solidarité\".".to_string()),
                date: None,
                kind: Some("délibération".to_string()),
                label: None,
                file: "Ppz9%2FKyP%3D".to_string(),
            }]
        );
    }

    #[test]
    fn a_summary_month_dates_each_act_and_names_its_first_year_and_month() {
        let html = r#"<select id="month" onchange="refreshPage();"><option value="10">Octobre</option><option value="11"selected>Novembre</option></select>
<input id="year" type="number" value="2026" step="1" min="1996" max="2026" onchange="refreshPage();">
<center><h3>SOMMAIRE</h3></center> <br> <h3>Routes</h3><br><table style="width:100%"><thead><tr><td><b>Numéro</b></td><td><b>Arrêté</b></td><td><b>Date de l'acte</b></td><td><b>Date de publication</b></td></tr></thead><tr style="width:100%"><td style="width:10%">AP0026-2026</td></td><td class="tableActe" style="width:60%;">à l’intersection de la RD496 - <a href="../jsp/openfile.jsp?datePub=12/11/2026&name=Acte n° AP0026-2026&pdf=O%2Bov">Arrêté</a><td>10/11/2026</td><td>12/11/2026</td></tr></table>"#;
        let s = summary(html);
        assert_eq!((s.first_year, s.shown), (Some(1996), Some((2026, 11))));
        assert_eq!(s.acts.len(), 1);
        let a = &s.acts[0];
        assert_eq!(
            (
                a.number.as_deref(),
                a.kind.as_deref(),
                a.date,
                a.file.as_str()
            ),
            (
                Some("AP0026-2026"),
                Some("arrêté"),
                d(2026, 11, 10),
                "O%2Bov"
            )
        );
        assert_eq!(a.subject.as_deref(), Some("à l’intersection de la RD496"));
    }

    #[test]
    fn a_webdelib_result_row_is_read_by_its_headers_and_its_first_document_is_the_act() {
        let html = r#"<script>nbTotalLines = 2;</script>
<table width="100%" class="sortable tabledelib" id="tableSortable"><tbody><tr class="formTitle">
<th style="display:none;"></th><th>&nbsp;&nbsp;Documents</th><th>&nbsp;&nbsp;N°</th><th>&nbsp;&nbsp;Titre de la délibération</th><th>&nbsp;&nbsp;Assemblée</th><th>&nbsp;&nbsp;Type</th><th>&nbsp;&nbsp;Date</th></tr>
<tr class="lignePaire"><td id="identifiant" style="display:none">344803</td><script>idSortListe += "344803;";</script><td align="left">
<a href='javascript:f_openDoc("seance_337848/d296_12842_.pdf","")'><img title="D&eacute;lib&eacute;ration"></a> <a href='javascript:f_openDoc("/seance_337848/346851_annexe_1.pdf","")'><img></a></td>
<td align="center">CP-2026-4784</td><td align="center">Déclassement du domaine
 public</td><td align="center">Commission permanente</td><td align="center">Ordinaire</td><td align="center">26/01/2026</td></tr>
<tr class="ligneImpaire"><td id="identifiant" style="display:none">1</td><td><a href='javascript:f_openDoc("/seance_9/0_d1.pdf","")'></a></td><td>-</td><td>Voirie rue X</td><td>Arrêté de voirie permanent</td><td>-</td><td>24/11/2026</td></tr>
</tbody></table>"#;
        let r = webdelib_results(html);
        assert_eq!(r.total, 2);
        assert_eq!(
            r.acts[0],
            PageAct {
                number: Some("CP-2026-4784".to_string()),
                subject: Some("Déclassement du domaine public".to_string()),
                date: d(2026, 1, 26),
                kind: Some("délibération".to_string()),
                label: Some("Commission permanente".to_string()),
                file: "seance_337848/d296_12842_.pdf".to_string(),
            }
        );
        assert_eq!(
            (
                r.acts[1].number.as_deref(),
                r.acts[1].kind.as_deref(),
                r.acts[1].file.as_str()
            ),
            (None, Some("arrêté"), "seance_9/0_d1.pdf")
        );
        assert_eq!(
            webdelib_results("<font>Aucun acte trouv&eacute;</font>"),
            Results::default()
        );
        let dated = r#"<table id="tableSortable"><tr><th></th><th>Documents</th><th>N°</th><th>Titre</th><th>Date de la séance</th><th>Date de l'acte</th><th>Date de publication</th></tr>
<tr><td id="identifiant">1</td><td><a href='javascript:f_openDoc("a.pdf","")'></a></td><td>D-1</td><td>T</td><td>12/10/2026</td><td>-</td><td>-</td></tr>
<tr><td id="identifiant">2</td><td><a href='javascript:f_openDoc("b.pdf","")'></a></td><td>D-2</td><td>T</td><td>12/10/2026</td><td>02/10/2026</td><td>20/10/2026</td></tr></table>"#;
        let dates: Vec<_> = webdelib_results(dated)
            .acts
            .iter()
            .map(|a| a.date)
            .collect();
        assert_eq!(dates, [d(2026, 10, 12), d(2026, 10, 2)]);
    }

    #[test]
    fn a_webdelib_form_dates_its_first_seance_in_either_form() {
        let sarthe = r#"<select name="SEA_DT_DEBUT"><option value=""></option><option value="20151019">19/10/2015</option><option value="20261120">20/11/2026</option></select>"#;
        assert_eq!(webdelib_first_day(sarthe), d(2015, 10, 19));
        let villeurbanne = r#"<select name="SEA_ASSEMBLEE"><option value="">Sélectionnez</option><option value="Conseil Municipal du 12/10/2026">x</option><option value="Conseil Municipal du 28/01/2000">y</option></select>"#;
        assert_eq!(webdelib_first_day(villeurbanne), d(2000, 1, 28));
        let none = r#"<select name="nbresults"><option value="10">10</option></select>"#;
        assert_eq!(webdelib_first_day(none), None);
    }

    #[test]
    fn a_webdelib_open_file_url_reads_as_the_file_it_redirects_to() {
        assert_eq!(
            webdelib_open_file("https://deliberations.normandie.fr/webdelib/servlet/WebDelibOpenFileServlet?fileName=seance_118581/0_d1625843214651.pdf").as_deref(),
            Some("https://deliberations.normandie.fr/webdelib/files/unzip/seance_118581/0_d1625843214651.pdf")
        );
        assert_eq!(
            webdelib_open_file(
                "https://h.fr/servlet/WebDelibOpenFileServlet?fileName=/seance_8/17_d1.pdf&parameters="
            )
            .as_deref(),
            Some("https://h.fr/files/unzip/seance_8/17_d1.pdf")
        );
        assert_eq!(
            webdelib_open_file("https://h.fr/webdelib/files/unzip/seance_8/1.pdf"),
            None
        );
    }

    #[test]
    fn a_webdelib_file_is_unzipped_by_its_open_file_servlet() {
        let file = "https://h.fr/webdelibcitoyens/files/unzip/seance_432880/188_d1.pdf";
        let servlet = webdelib_servlet(file).unwrap();
        assert_eq!(
            servlet,
            "https://h.fr/webdelibcitoyens/servlet/WebDelibOpenFileServlet?fileName=seance_432880/188_d1.pdf"
        );
        assert_eq!(webdelib_open_file(&servlet).as_deref(), Some(file));
        assert_eq!(webdelib_servlet("https://h.fr/actes/1.pdf"), None);
    }

    #[test]
    fn a_date_outside_its_plausible_years_is_none() {
        assert_eq!(day("Arrêté du 03/02/0025"), None);
        let e: Entity = serde_json::from_str(
            r#"{"id":1,"entityTypeCode":"DELIB","publicationDate":"1900-01-01T00:00:00.000Z",
            "parameters":[{"propertyTypeCode":"DELIB_DATE_VOTE","value":"20241122000000"},
            {"propertyTypeCode":"DELIB_NUMBER","value":"None"},
            {"propertyTypeCode":"DELIB_ID","value":241157}]}"#,
        )
        .unwrap();
        assert_eq!(e.param_day("DELIB_DATE_VOTE"), d(2024, 11, 22));
        assert_eq!(e.published(), None);
        assert_eq!(e.param("DELIB_NUMBER"), None);
        assert_eq!(e.param("DELIB_ID").as_deref(), Some("241157"));
    }

    #[test]
    fn a_label_names_the_kind_or_is_kept() {
        for (label, kind) in [
            ("DELIBERATIONS", Some("délibération")),
            ("Arrêtés", Some("arrêté")),
            ("Arretes Ville", Some("arrêté")),
            ("VDT Arrêtés réglementaires", Some("arrêté")),
            ("Decisions Ville", Some("décision")),
            ("Procès-verbal", Some("procès-verbal")),
            ("PV", Some("procès-verbal")),
            ("PV de séance", Some("procès-verbal")),
            ("RAA", Some("RAA")),
            ("  ", None),
        ] {
            assert_eq!(kind_of(label).as_deref(), kind, "{label}");
        }
    }
}
