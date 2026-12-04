//! The Code du travail numérique's own pages (code.travail.gouv.fr): its answers, general or for
//! one collective agreement, its Ministry of Labour sheets and its information pages.

use std::collections::HashMap;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde_json::Value;

use crate::court_sites::html_text;
use crate::service_public::SheetReference;

pub const CTN_SITE: &str = "https://code.travail.gouv.fr";

/// The page kinds read, by their first path segment. The others copy what the base holds (the
/// Code du travail, the Service-Public sheets, the agreements) or carry no text of their own.
pub const CTN_KINDS: &[&str] = &["contribution", "fiche-ministere-travail", "information"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtnPage {
    /// The URL path without its leading slash, `contribution/1043-a-quelles-indemnites-…`.
    pub path: String,
    pub title: String,
    /// « Mis à jour le ».
    pub updated: Date,
    /// The agreement an answer is given for.
    pub idcc: Option<String>,
    /// The page a sheet reproduces, named after « Source : ».
    pub source: Option<String>,
    pub body: String,
    pub references: Vec<SheetReference>,
}

impl CtnPage {
    pub fn url(&self) -> String {
        format!("{CTN_SITE}/{}", self.path)
    }
}

/// The sitemap's pages of the kinds read, each with its `lastmod`.
pub fn ctn_sitemap(xml: &str) -> Vec<(String, String)> {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"<url>\s*<loc>([^<]+)</loc>\s*<lastmod>([^<]+)</lastmod>").expect("regex")
    });
    ENTRY
        .captures_iter(xml)
        .filter(|c| {
            c[1].strip_prefix(CTN_SITE)
                .and_then(|p| p.trim_start_matches('/').split('/').next())
                .is_some_and(|kind| CTN_KINDS.contains(&kind))
        })
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .collect()
}

/// The article of the Code du travail a reference names by its page on the site,
/// `…/code-du-travail/l1237-6` → `L1237-6`.
pub fn ctn_code_article(url: &str) -> Option<String> {
    let num = url
        .strip_prefix(CTN_SITE)?
        .strip_prefix("/code-du-travail/")?;
    let mut chars = num.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() && chars.clone().next().is_some_and(|c| c.is_ascii_digit()))
        .then(|| format!("{}{}", first.to_ascii_uppercase(), chars.as_str()))
}

/// Lines of the site's controls.
const CONTROLS: &[&str] = &[
    "Explorez nos thématiques",
    "Réponse personnalisée pour la convention collective",
];

/// The first line of the blocks that follow the text: feedback, related pages.
const AFTER_TEXT: &[&str] = &[
    "Aidez-nous à nous améliorer",
    "Avez-vous trouvé la réponse à votre question ?",
    "Articles liés :",
    "Modèles et simulateurs liés :",
];

const ACCORDION_MARK: &str = "\u{1}accordion\u{1}";

/// An answer's IDCC when it answers for no agreement in particular.
const NO_AGREEMENT: &str = "0000";

/// Parses one page as served; `Ok(None)` for an answer that reproduces a Service-Public sheet.
/// An answer is read from the page's React payload, whole; a sheet from the page, with the
/// accordions the site renders in the browser alone read from that payload.
pub fn parse_ctn_page(url: &str, html: &str) -> Result<Option<CtnPage>, String> {
    let path = url
        .strip_prefix(CTN_SITE)
        .ok_or_else(|| format!("{url}: not a page of {CTN_SITE}"))?
        .trim_start_matches('/')
        .to_string();
    let rows = flight_rows(html);
    let page = if path.starts_with("contribution/") {
        answer(path, &rows)?
    } else {
        Some(sheet(path, html, &rows)?)
    };
    Ok(page.map(|mut page| {
        page.body = with_references_and_source(&page, url);
        page
    }))
}

fn answer(path: String, rows: &HashMap<String, Row>) -> Result<Option<CtnPage>, String> {
    let found = rows.values().find_map(|row| match row {
        Row::Json(v) => find_key(v, "contribution"),
        Row::Text(_) => None,
    });
    let answer = found.ok_or("no contribution in the page's payload")?;
    let field = |key: &str| answer.get(key).and_then(Value::as_str).map(str::trim);
    if field("type") == Some("fiche-sp") {
        return Ok(None);
    }
    let updated = field("date")
        .and_then(|d| Date::strptime("%d/%m/%Y", d).ok())
        .ok_or("no contribution date")?;
    let question = field("title")
        .map(|t| t.replace(['\u{a0}', '\u{202f}'], " "))
        .ok_or("no contribution title")?;
    let idcc = field("idcc")
        .filter(|i| *i != NO_AGREEMENT)
        .map(str::to_string);
    let title = match (&idcc, field("ccnShortTitle")) {
        (Some(idcc), Some(agreement)) => format!("{question} ({agreement}, IDCC {idcc})"),
        (Some(idcc), None) => format!("{question} (IDCC {idcc})"),
        _ => question,
    };
    let content = match answer.get("content") {
        Some(Value::String(s)) => match s.strip_prefix('$').and_then(|id| rows.get(id)) {
            Some(Row::Text(html)) => html.clone(),
            _ => s.clone(),
        },
        _ => return Err("no contribution content".into()),
    };
    let blocks: Vec<String> = block_text(&content).lines().map(str::to_string).collect();
    if blocks.is_empty() {
        return Err("no text".into());
    }
    let references = answer
        .get("references")
        .and_then(Value::as_array)
        .map(|refs| {
            refs.iter()
                .filter_map(|r| {
                    Some(SheetReference {
                        url: r.get("url")?.as_str()?.to_string(),
                        title: r.get("title")?.as_str()?.trim().to_string(),
                        complement: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(CtnPage {
        path,
        title,
        updated,
        idcc,
        source: None,
        body: blocks.join("\n\n"),
        references,
    }))
}

fn sheet(path: String, html: &str, rows: &HashMap<String, Row>) -> Result<CtnPage, String> {
    static H1: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<h1\b[^>]*>(.*?)</h1>").expect("regex"));
    static UPDATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"Mis à jour le\s*:\s*(?:<!-- -->)?\s*(\d{2}/\d{2}/\d{4})").expect("regex")
    });
    static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"Source\s*:\s*(?:<!-- -->)?\s*<a\b[^>]*href="([^"]+)""#).expect("regex")
    });
    static DATE_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?s)<p\b[^>]*>(?:[^<]|<(?:a|span|br|!--)[^>]*>|</(?:a|span)>)*?Mis à jour le.*?</p>",
        )
        .expect("regex")
    });

    let start = html.find("<main").ok_or("no <main>")?;
    let end = html[start..].find("</main>").ok_or("no </main>")? + start;
    let mut main = html[start..end].to_string();
    let title = H1.captures(&main).map(|c| inline(&c[1])).ok_or("no <h1>")?;
    let updated = UPDATED
        .captures(&main)
        .and_then(|c| Date::strptime("%d/%m/%Y", &c[1]).ok())
        .ok_or("no « Mis à jour le »")?;
    let source = SOURCE.captures(&main).map(|c| c[1].to_string());

    let mut references = Vec::new();
    if let Some((from, to)) = elements(&main, "section").into_iter().find(|&(from, to)| {
        let section = &main[from..to];
        opening(section).contains("fr-accordion") && inline(section).starts_with("Références")
    }) {
        references = links(&main[from..to]);
        main.replace_range(from..to, "");
    }
    let accordions = accordion_items(rows);
    let placeholders = outermost(
        elements(&main, "div")
            .into_iter()
            .filter(|&(from, to)| {
                let div = &main[from..to];
                opening(div).contains("fr-accordions-group") && html_text(div).is_empty()
            })
            .collect(),
    );
    let marked = !placeholders.is_empty();
    for (from, to) in placeholders.into_iter().rev() {
        main.replace_range(from..to, &format!("<p>{ACCORDION_MARK}</p>"));
    }
    for tag in ["nav", "button", "fieldset", "h1"] {
        remove(&mut main, tag, |_| true);
    }
    remove(&mut main, "ul", |open| open.contains("fr-tags-group"));
    remove(&mut main, "div", |open| {
        open.contains("\"fr-tile ") || open.contains("\"fr-tile\"")
    });
    let main = DATE_BLOCK.replace(&main, "");

    let mut blocks: Vec<String> = Vec::new();
    for line in block_text(&main).lines() {
        if AFTER_TEXT.iter().any(|a| line.starts_with(a)) {
            break;
        }
        if line == ACCORDION_MARK {
            blocks.extend(accordions.iter().cloned());
        } else if !CONTROLS.contains(&line) {
            blocks.push(line.to_string());
        }
    }
    if !marked {
        blocks.extend(accordions);
    }
    if blocks.is_empty() {
        return Err("no text".into());
    }
    Ok(CtnPage {
        path,
        title,
        updated,
        idcc: None,
        source,
        body: blocks.join("\n\n"),
        references,
    })
}

fn with_references_and_source(page: &CtnPage, url: &str) -> String {
    let mut body = page.body.clone();
    if !page.references.is_empty() {
        body.push_str("\n\nRéférences");
        for r in &page.references {
            body.push_str("\n- ");
            body.push_str(&r.title);
        }
    }
    let reproduced = match page.source.as_deref() {
        Some(s) if s.contains("travail-emploi.gouv.fr") => {
            format!(", d'après la fiche du ministère du Travail {s}")
        }
        Some(s) => format!(", d'après {s}"),
        None => String::new(),
    };
    body.push_str(&format!(
        "\n\nSource : Code du travail numérique (ministère du Travail){reproduced}, mise à jour le {}.\n{url}",
        page.updated.strftime("%d/%m/%Y")
    ));
    body
}

/// An HTML fragment's text, a line per block: a `<summary>` and a table cell end theirs.
fn block_text(html: &str) -> String {
    let html = html
        .replace("</summary>", "</summary><br>")
        .replace("</td>", " </td>")
        .replace("</th>", " </th>");
    html_text(&html)
        .replace('\u{202f}', " ")
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map
            .get(key)
            .filter(|v| v.is_object())
            .or_else(|| map.values().find_map(|v| find_key(v, key))),
        Value::Array(items) => items.iter().find_map(|v| find_key(v, key)),
        _ => None,
    }
}

fn inline(fragment: &str) -> String {
    html_text(fragment)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn links(fragment: &str) -> Vec<SheetReference> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<a\b[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#).expect("regex")
    });
    LINK.captures_iter(fragment)
        .map(|c| SheetReference {
            url: html_escape::decode_html_entities(&c[1]).into_owned(),
            title: inline(&c[2]),
            complement: None,
        })
        .filter(|r| !r.title.is_empty())
        .collect()
}

/// The byte spans of every `<tag …>…</tag>` element, by start.
fn elements(html: &str, tag: &str) -> Vec<(usize, usize)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let is_open = |at: usize| {
        html[at..].starts_with(&open) && html[at + open.len()..].starts_with(['>', ' ', '/'])
    };
    let mut spans = Vec::new();
    let mut stack = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find('<').map(|i| i + at) {
        if is_open(i) {
            let end = html[i..].find('>').map_or(html.len(), |e| i + e + 1);
            if html[..end].ends_with("/>") {
                spans.push((i, end));
            } else {
                stack.push(i);
            }
            at = end;
        } else if html[i..].starts_with(&close) {
            if let Some(from) = stack.pop() {
                spans.push((from, i + close.len()));
            }
            at = i + close.len();
        } else {
            at = i + 1;
        }
    }
    spans.sort_unstable();
    spans
}

/// The spans no other one holds, by start.
fn outermost(spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut outer: Vec<(usize, usize)> = Vec::new();
    for span in spans {
        if outer.last().is_none_or(|&(_, to)| span.0 >= to) {
            outer.push(span);
        }
    }
    outer
}

fn opening(element: &str) -> &str {
    &element[..element.find('>').map_or(element.len(), |e| e + 1)]
}

/// Drops the `tag` elements whose opening tag `matches`, with what they hold.
fn remove(html: &mut String, tag: &str, matches: impl Fn(&str) -> bool) {
    let spans = elements(html, tag)
        .into_iter()
        .filter(|&(from, to)| matches(opening(&html[from..to])))
        .collect();
    for (from, to) in outermost(spans).into_iter().rev() {
        html.replace_range(from..to, "");
    }
}

/// The text of the accordions the site renders in the browser: each item's title, then its
/// content, as blocks.
fn accordion_items(rows: &HashMap<String, Row>) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut ids: Vec<&String> = rows.keys().collect();
    ids.sort_by_key(|id| u64::from_str_radix(id, 16).unwrap_or(u64::MAX));
    for id in ids {
        if let Row::Json(value) = &rows[id] {
            collect_items(value, rows, &mut blocks);
        }
    }
    blocks
}

fn collect_items(value: &Value, rows: &HashMap<String, Row>, blocks: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Array(items)) = map.get("items") {
                let accordion = items.iter().all(|i| {
                    i.get("title").is_some_and(Value::is_string) && i.get("content").is_some()
                });
                if accordion && !items.is_empty() {
                    for item in items {
                        blocks.push(
                            item["title"]
                                .as_str()
                                .unwrap_or_default()
                                .trim()
                                .to_string(),
                        );
                        let mut text = String::new();
                        render(&item["content"], rows, &mut text, 0);
                        blocks.extend(
                            text.lines()
                                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                                .filter(|l| !l.is_empty()),
                        );
                    }
                    return;
                }
            }
            for v in map.values() {
                collect_items(v, rows, blocks);
            }
        }
        Value::Array(values) => {
            for v in values {
                collect_items(v, rows, blocks);
            }
        }
        _ => {}
    }
}

enum Row {
    Json(Value),
    Text(String),
}

/// The rows of the React Server Components payload the page carries in its
/// `self.__next_f.push([1, "…"])` scripts: `id:json` lines, and `id:T<hex length>,<text>`.
fn flight_rows(html: &str) -> HashMap<String, Row> {
    static PUSH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)self\.__next_f\.push\(\[1,("(?:[^"\\]|\\.)*")\]\)"#).expect("regex")
    });
    let flight: String = PUSH
        .captures_iter(html)
        .filter_map(|c| serde_json::from_str::<String>(&c[1]).ok())
        .collect();
    let mut rows = HashMap::new();
    let mut rest = flight.as_str();
    while let Some(colon) = rest.find(':') {
        let id = &rest[..colon];
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            match rest.find('\n') {
                Some(nl) => {
                    rest = &rest[nl + 1..];
                    continue;
                }
                None => break,
            }
        }
        let after = &rest[colon + 1..];
        if let Some(text) = after.strip_prefix('T') {
            let Some((len, body)) = text.split_once(',') else {
                break;
            };
            let len = usize::from_str_radix(len, 16).unwrap_or(0).min(body.len());
            let len = (0..=len)
                .rev()
                .find(|&l| body.is_char_boundary(l))
                .unwrap_or(0);
            rows.insert(id.to_string(), Row::Text(body[..len].to_string()));
            rest = &body[len..];
        } else {
            let (line, next) = after.split_once('\n').unwrap_or((after, ""));
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                rows.insert(id.to_string(), Row::Json(value));
            }
            rest = next;
        }
    }
    rows
}

const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "table",
    "tr",
    "section",
    "blockquote",
    "br",
];

/// Appends the text of a React node: an element `["$", tag, key, props]`, an array of nodes, a
/// string, or a `$<id>` / `$L<id>` reference to another row.
fn render(node: &Value, rows: &HashMap<String, Row>, out: &mut String, depth: usize) {
    if depth > 64 {
        return;
    }
    match node {
        Value::String(s) => {
            if let Some(id) = s.strip_prefix("$L").or_else(|| {
                s.strip_prefix('$')
                    .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()))
            }) {
                match rows.get(id) {
                    Some(Row::Json(v)) => render(v, rows, out, depth + 1),
                    Some(Row::Text(t)) => {
                        out.push('\n');
                        out.push_str(&html_text(t));
                        out.push('\n');
                    }
                    None => {}
                }
            } else if let Some(literal) = s.strip_prefix("$$") {
                out.push('$');
                out.push_str(literal);
            } else if !s.starts_with('$') {
                out.push_str(s);
            }
        }
        Value::Array(items) => {
            if let [Value::String(marker), Value::String(tag), _, props] = items.as_slice() {
                if marker == "$" {
                    let block = BLOCK_TAGS.contains(&tag.as_str());
                    if block {
                        out.push('\n');
                    }
                    if let Some(inner) = props
                        .get("dangerouslySetInnerHTML")
                        .and_then(|d| d.get("__html"))
                        .and_then(Value::as_str)
                    {
                        out.push('\n');
                        out.push_str(&html_text(inner));
                        out.push('\n');
                    } else if let Some(children) = props.get("children") {
                        render(children, rows, out, depth + 1);
                    }
                    if block {
                        out.push('\n');
                    }
                    return;
                }
            }
            for item in items {
                render(item, rows, out, depth + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(flight: &str) -> String {
        format!(
            "<script>self.__next_f.push([1,{}])</script>",
            serde_json::to_string(flight).unwrap()
        )
    }

    fn text_row(id: &str, text: &str) -> String {
        format!("{id}:T{:x},{text}", text.len())
    }

    #[test]
    fn an_answer_for_an_agreement_is_read_whole_from_the_page_payload() {
        let content = concat!(
            "<p>Le salarié bénéficie de congés pour <webcomponent-tooltip content=\"x\">événements familiaux</webcomponent-tooltip>.</p>",
            "<details><summary>Congé pour mariage ou PACS</summary><div data-type=\"detailsContent\"><table><tbody>",
            "<tr><td><p>Mariage du salarié</p></td><td><p>6 jours</p></td></tr></tbody></table></div></details>"
        );
        let flight = format!(
            "{}10:{}\n",
            text_row("2d", content),
            serde_json::json!(["$", "$L2b", null, {"contribution": {
                "date": "15/06/2026",
                "idcc": "1043",
                "type": "content",
                "content": "$2d",
                "title": "Congés pour évènements familiaux : quelles règles\u{a0}?",
                "ccnShortTitle": "Gardiens, concierges et employés d'immeubles",
                "references": [
                    {"url": "https://legifrance.gouv.fr/conv_coll/id/KALIARTI000034979178/?idConteneur=KALICONT000005635953", "title": "Article 27"},
                    {"url": "https://code.travail.gouv.fr/code-du-travail/l3142-1", "title": "Article L3142-1 du code du travail"}
                ]
            }}])
        );
        let html = format!("<main><h1>Congés</h1></main>{}", push(&flight));
        let url = "https://code.travail.gouv.fr/contribution/1043-les-conges";
        let page = parse_ctn_page(url, &html).unwrap().unwrap();
        assert_eq!(page.path, "contribution/1043-les-conges");
        assert_eq!(
            page.title,
            "Congés pour évènements familiaux : quelles règles ? (Gardiens, concierges et employés d'immeubles, IDCC 1043)"
        );
        assert_eq!(page.updated, Date::constant(2026, 6, 15));
        assert_eq!(page.idcc.as_deref(), Some("1043"));
        assert_eq!(
            page.body,
            "Le salarié bénéficie de congés pour événements familiaux.\n\n\
             Congé pour mariage ou PACS\n\n\
             Mariage du salarié\n\n\
             6 jours\n\n\
             Références\n\
             - Article 27\n\
             - Article L3142-1 du code du travail\n\n\
             Source : Code du travail numérique (ministère du Travail), mise à jour le 15/06/2026.\n\
             https://code.travail.gouv.fr/contribution/1043-les-conges"
        );
        assert_eq!(
            ctn_code_article(&page.references[1].url).as_deref(),
            Some("L3142-1")
        );
        assert_eq!(ctn_code_article(&page.references[0].url), None);

        let copied = format!(
            "<main></main>{}",
            push(&format!(
                "10:{}\n",
                serde_json::json!({"contribution": {"type": "fiche-sp", "date": "01/01/2026", "idcc": "0000"}})
            ))
        );
        assert_eq!(parse_ctn_page(url, &copied), Ok(None));
    }

    #[test]
    fn a_ministry_sheet_takes_its_accordion_from_the_page_payload() {
        let flight = concat!(
            "2e:I[\"chunk\",\"Accordion\"]\n",
            "1f:[\"$\",\"$L2e\",null,{\"items\":[{\"title\":\"Pour qui ?\",\"content\":[[\"$\",\"h3\",\"0\",{\"children\":\"Du côté bénéficiaires\"}],[\"$\",\"ul\",\"1\",{\"children\":[[\"$\",\"li\",\"0\",{\"children\":[\"Jeunes de \",[\"$\",\"strong\",\"1\",{\"children\":\"16 à 25 ans\"}],\" ;\"]}]]}]]},",
            "{\"title\":\"Rémunération\",\"content\":\"$L41\"}]}]\n",
            "41:[[\"$\",\"p\",\"0\",{\"children\":[\"Le montant dépend de l'âge.\"]}]]\n",
        );
        let html = format!(
            concat!(
                r#"<main class="fr-container"><h1 class="fr-mb-0">Le contrat de professionnalisation</h1>"#,
                r#"<div class="fr-mt-2w"><p class="fr-mb-2w">Source :<!-- --> <a href="https://travail-emploi.gouv.fr/contrat-pro">Fiche Ministère du travail</a><span><span> - </span></span><br/>Mis à jour le : <!-- -->06/08/2025</p></div>"#,
                r#"<div class="fr-mb-5w"><div><p>Le contrat de professionnalisation est un <strong>contrat de travail</strong>.</p></div>"#,
                r#"<div class="fr-accordions-group"><div class="fr-accordions-group"></div></div></div>"#,
                r#"<div class="fr-highlight"><h2 class="fr-h5">Avez-vous trouvé la réponse à votre question ?</h2></div></main>{}"#
            ),
            push(flight)
        );
        let url = "https://code.travail.gouv.fr/fiche-ministere-travail/contrat-pro";
        let page = parse_ctn_page(url, &html).unwrap().unwrap();
        assert_eq!(page.title, "Le contrat de professionnalisation");
        assert_eq!(page.idcc, None);
        assert_eq!(
            page.source.as_deref(),
            Some("https://travail-emploi.gouv.fr/contrat-pro")
        );
        assert_eq!(
            page.body,
            "Le contrat de professionnalisation est un contrat de travail.\n\n\
             Pour qui ?\n\n\
             Du côté bénéficiaires\n\n\
             Jeunes de 16 à 25 ans ;\n\n\
             Rémunération\n\n\
             Le montant dépend de l'âge.\n\n\
             Source : Code du travail numérique (ministère du Travail), d'après la fiche du ministère du Travail https://travail-emploi.gouv.fr/contrat-pro, mise à jour le 06/08/2025.\n\
             https://code.travail.gouv.fr/fiche-ministere-travail/contrat-pro"
        );
    }

    #[test]
    fn the_sitemap_keeps_the_kinds_read() {
        let xml = concat!(
            "<urlset><url><loc>https://code.travail.gouv.fr/contribution/a</loc><lastmod>2024-02-26T10:00:00.000Z</lastmod></url>",
            "<url><loc>https://code.travail.gouv.fr/code-du-travail/l1237-6</loc><lastmod>2024-01-01T00:00:00.000Z</lastmod></url>",
            "<url><loc>https://code.travail.gouv.fr/information/b</loc><lastmod>2024-06-11T00:00:00.000Z</lastmod></url></urlset>"
        );
        assert_eq!(
            ctn_sitemap(xml),
            [
                (
                    "https://code.travail.gouv.fr/contribution/a".to_string(),
                    "2024-02-26T10:00:00.000Z".to_string()
                ),
                (
                    "https://code.travail.gouv.fr/information/b".to_string(),
                    "2024-06-11T00:00:00.000Z".to_string()
                )
            ]
        );
    }
}
