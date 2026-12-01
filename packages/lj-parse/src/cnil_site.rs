//! The pages of cnil.fr: its sitemap, a page's identity, kind, date and text, and the pages it links.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

use lj_core::dates::parse_date_fr;
use regex::Regex;

/// A page of the sitemap and the time its node last changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SitemapEntry {
    pub url: String,
    pub lastmod: Option<String>,
}

pub fn cnil_sitemap(xml: &str) -> Vec<SitemapEntry> {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)<url>\s*<loc>([^<]+)</loc>(?:\s*<lastmod>([^<]+)</lastmod>)?")
            .expect("regex")
    });
    URL.captures_iter(xml)
        .map(|c| SitemapEntry {
            url: html_escape::decode_html_entities(c[1].trim()).into_owned(),
            lastmod: c.get(2).map(|m| m.as_str().trim().to_string()),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CnilPageKind {
    /// An article of the site: a sheet, a guide's chapter, a question-and-answer page, a news item;
    /// or the page of a framework of the former formalities.
    Content,
    /// A CNIL Direct answer.
    Direct,
    /// A letter model an individual fills in to exercise a right.
    Model,
    /// A term of the site's glossary.
    Definition,
}

/// A page that carries a text, its `uid` read off the site's own path for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CnilPage {
    pub uid: String,
    pub kind: CnilPageKind,
    pub title: String,
    /// The day printed under the title: the page's publication, or its last update.
    pub date: Option<String>,
    pub body: String,
}

/// A text, or a page of the site's navigation (a hub, a tool, a listing), read for its links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CnilRead {
    Page(CnilPage),
    Navigation,
}

/// An error when a page of a kind that carries a text lacks its title or its text block.
pub fn cnil_page(html: &str) -> Result<CnilRead, String> {
    static PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""currentPath":"([^"]*)""#).expect("regex"));
    static NODE_TYPE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"page-node-type-([a-z_-]+)").expect("regex"));
    let Some(path) = PATH.captures(html).map(|c| c[1].replace("\\/", "/")) else {
        return Ok(CnilRead::Navigation);
    };
    if let Some(id) = path.strip_prefix("cnil-direct/question/") {
        return direct(html, id).map(CnilRead::Page);
    }
    let Some(node) = path.strip_prefix("node/") else {
        return Ok(CnilRead::Navigation);
    };
    let uid = format!("cnil_{node}");
    match NODE_TYPE.captures(html).as_ref().map(|c| &c[1]) {
        Some("contenu-generique") => content(html, uid, CnilPageKind::Content).map(CnilRead::Page),
        Some("definition") => content(html, uid, CnilPageKind::Definition).map(CnilRead::Page),
        Some("modele") => model(html, uid).map(CnilRead::Page),
        Some("norme") => framework(html, uid).map(CnilRead::Page),
        _ => Ok(CnilRead::Navigation),
    }
}

fn content(html: &str, uid: String, kind: CnilPageKind) -> Result<CnilPage, String> {
    static DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"<p class='ctn-gen-auteur'>([^<]*)</p>").expect("regex"));
    let range =
        div_with_class(html, 0, "ctn-gen").ok_or_else(|| format!("{uid}: no ctn-gen block"))?;
    let block = &html[range];
    let title = div_with_class(block, 0, "ctn-gen-titre")
        .map(|r| inline(&block[r]))
        .filter(|t| !t.is_empty())
        .ok_or_else(|| format!("{uid}: no title"))?;
    let date = DATE
        .captures(block)
        .and_then(|c| parse_date_fr(&c[1]))
        .map(|d| d.to_string());
    let kept = without(
        block,
        &[
            "ctn-gen-titre",
            "page-\x2dtools",
            "ctn-gen-visuel",
            "ctn-gen-push*",
            "general-tags",
            "nav-\x2dhub-nav",
            "textref",
            "docref",
            "ctn-gen-documents-desc-fichier",
        ],
    );
    Ok(CnilPage {
        uid,
        kind,
        title,
        date,
        body: text(&DATE.replace(&kept, "")),
    })
}

fn direct(html: &str, id: &str) -> Result<CnilPage, String> {
    static QUESTION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<h2>(.*?)</h2>").expect("regex"));
    let uid = format!("cnil_direct_{id}");
    let search = div_with_class(html, 0, "group-\x2dsearch")
        .ok_or_else(|| format!("{uid}: no search block"))?;
    let answer = div_with_class(html, search.end, "zoom-wrapper")
        .ok_or_else(|| format!("{uid}: no answer"))?;
    let block = &html[answer];
    let question = QUESTION
        .captures(block)
        .ok_or_else(|| format!("{uid}: no question"))?;
    let title = inline(&question[1]);
    if title.is_empty() {
        return Err(format!("{uid}: empty question"));
    }
    Ok(CnilPage {
        uid,
        kind: CnilPageKind::Direct,
        title,
        date: None,
        body: text(&block[question.get(0).expect("match").end()..]),
    })
}

/// A framework (acte réglementaire unique, méthodologie de référence, norme simplifiée): its number
/// and its name as title, the acts it rests on as text.
fn framework(html: &str, uid: String) -> Result<CnilPage, String> {
    let range =
        div_with_class(html, 0, "node-norme").ok_or_else(|| format!("{uid}: no norme block"))?;
    let block = &html[range];
    let mut titles = Vec::new();
    let mut at = 0;
    while let Some(r) = div_with_class(block, at, "ctn-gen-titre") {
        titles.push(inline(&block[r.clone()]));
        at = r.end;
    }
    titles.retain(|t| !t.is_empty());
    if titles.is_empty() {
        return Err(format!("{uid}: no title"));
    }
    Ok(CnilPage {
        uid,
        kind: CnilPageKind::Content,
        title: titles.join(" : "),
        date: None,
        body: text(&without(
            block,
            &["ctn-gen-titre", "page-\x2dtools", "actions", "back", "bloc"],
        )),
    })
}

fn model(html: &str, uid: String) -> Result<CnilPage, String> {
    static TITLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"<title>([^<]*?)(?: \| CNIL)?</title>").expect("regex"));
    let title = TITLE
        .captures(html)
        .map(|c| inline(&c[1]))
        .filter(|t| !t.is_empty())
        .ok_or_else(|| format!("{uid}: no title"))?;
    let letter =
        div_with_class(html, 0, "ctn-modele-contenu").ok_or_else(|| format!("{uid}: no letter"))?;
    Ok(CnilPage {
        uid,
        kind: CnilPageKind::Model,
        title,
        date: None,
        body: text(&html[letter]),
    })
}

/// The site's pages the main region links, as `/fr/` paths in order, files, tags and search aside.
pub fn cnil_links(html: &str) -> Vec<String> {
    static HREF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"href="(?:https://www\.cnil\.fr)?(/[^"#]*)"##).expect("regex")
    });
    static SKIP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^/fr/(?:sites/|tag/|search|recherche|webform|user/|admin|node/add|media/|actualites/agenda)|\.(?:pdf|docx?|xlsx?|odt|ods|zip|png|jpe?g|gif|svg|mp4|mp3)$",
        )
        .expect("regex")
    });
    static PAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^page=\d+$").expect("regex"));
    let main = match (html.find("<main"), html.find("</main>")) {
        (Some(i), Some(j)) if i < j => &html[i..j],
        _ => return Vec::new(),
    };
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for c in HREF.captures_iter(main) {
        let href = html_escape::decode_html_entities(&c[1]).into_owned();
        let href = if href.starts_with("/fr/") {
            href
        } else if href.starts_with("/cnil-direct/") {
            format!("/fr{href}")
        } else {
            continue;
        };
        let (path, query) = href.split_once('?').unwrap_or((&href, ""));
        if path.len() <= "/fr/".len() || SKIP.is_match(path) {
            continue;
        }
        if !query.is_empty() && !PAGE.is_match(query) {
            continue;
        }
        let link = match query {
            "" => path.to_string(),
            q => format!("{path}?{q}"),
        };
        if seen.insert(link.clone()) {
            links.push(link);
        }
    }
    links
}

/// The news items a page of the `/fr/actualite` listing holds, each its uid and its path, in order.
pub fn cnil_news_listing(html: &str) -> Vec<(String, String)> {
    static ITEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r##"(?s)id="list-item-(\d+)".*?<a href="(?:https://www\.cnil\.fr)?(/fr/[^"#?]+)""##,
        )
        .expect("regex")
    });
    let mut items: Vec<(String, String)> = Vec::new();
    for c in ITEM.captures_iter(html) {
        let item = (
            format!("cnil_{}", &c[1]),
            html_escape::decode_html_entities(&c[2]).into_owned(),
        );
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

/// The first `<div>` from `from` carrying `class`, or a class it prefixes when it ends with `*`.
fn div_with_class(html: &str, from: usize, class: &str) -> Option<Range<usize>> {
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<div\b[^>]*?\bclass\s*=\s*["']([^"']*)["'][^>]*>"#).expect("regex")
    });
    let matches = |token: &str| match class.strip_suffix('*') {
        Some(prefix) => token.starts_with(prefix),
        None => token == class,
    };
    let open = OPEN
        .captures_iter(&html[from..])
        .find(|c| c[1].split_whitespace().any(matches))?;
    let start = from + open.get(0).expect("match").start();
    Some(start..element_end(html, start))
}

/// Past the `</div>` matching the `<div>` opened at `start`, or the end of `html`.
fn element_end(html: &str, start: usize) -> usize {
    static DIV: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<(/?)div\b[^>]*>").expect("regex"));
    let mut depth = 0usize;
    for m in DIV.captures_iter(&html[start..]) {
        if m[1].is_empty() {
            depth += 1;
        } else {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return start + m.get(0).expect("match").end();
            }
        }
    }
    html.len()
}

/// `html` without its `<div>` blocks carrying one of `classes`.
fn without(html: &str, classes: &[&str]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    loop {
        let next = classes
            .iter()
            .filter_map(|c| div_with_class(html, at, c))
            .min_by_key(|r| r.start);
        match next {
            Some(r) => {
                out.push_str(&html[at..r.start]);
                at = r.end;
            }
            None => {
                out.push_str(&html[at..]);
                return out;
            }
        }
    }
}

/// A heading or a paragraph is a block, a list item a line opened by `- `, a table row a line.
fn text(html: &str) -> String {
    static DROP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?is)<(?:script|style|button|svg|noscript|form)\b.*?</(?:script|style|button|svg|noscript|form)>",
        )
        .expect("regex")
    });
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)</?(?:p|div|h[1-6]|ul|ol|table|blockquote|section|figure|figcaption|dl|dt|dd)\b[^>]*>",
        )
        .expect("regex")
    });
    static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<li\b[^>]*>").expect("regex"));
    static LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</li>|<tr\b[^>]*>").expect("regex"));
    static CELL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)</t[dh]>\s*<t[dh]\b[^>]*>").expect("regex"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
    static GLOSSARY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)<button[^>]*glossary-tooltips[^>]*>(.*?)</button>"#).expect("regex")
    });
    let html = GLOSSARY.replace_all(html, "$1");
    let html = DROP.replace_all(&html, " ");
    let html = html.replace(['\r', '\n'], " ");
    let html = CELL.replace_all(&html, " | ");
    let html = BLOCK.replace_all(&html, "\n\n");
    let html = ITEM.replace_all(&html, "\n- ");
    let html = LINE.replace_all(&html, "\n");
    let html = TAG.replace_all(&html, "");
    let decoded = html_escape::decode_html_entities(&html)
        .replace(['\u{a0}', '\u{202f}', '\u{feff}', '\u{200b}'], " ");
    let mut out = String::new();
    let mut blank = false;
    for line in decoded.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() || line == "-" {
            blank = !out.is_empty();
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank && !line.starts_with("- ") {
                "\n\n"
            } else {
                "\n"
            });
        }
        out.push_str(&line);
        blank = false;
    }
    out
}

fn inline(html: &str) -> String {
    text(html).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(body_class: &str, path: &str, main: &str) -> String {
        format!(
            r#"<html><head><title>T | CNIL</title><script>var s = {{"path":{{"currentPath":"{path}"}}}};</script></head><body data-page-type="Pro" class="path-node page-node-type-{body_class}"><nav><a href="/fr/menu">Menu</a></nav><main class="main-wrapper">{main}</main><footer><a href="/fr/footer">F</a></footer></body></html>"#
        )
    }

    #[test]
    fn a_content_page_reads_as_its_title_date_and_text_without_the_site_s_furniture() {
        let html = page(
            "contenu-generique",
            "node\\/1105",
            include_str!("../tests/fixtures/cnil_content.html"),
        );
        let CnilRead::Page(p) = cnil_page(&html).unwrap() else {
            panic!("a content page")
        };
        assert_eq!(p.uid, "cnil_1105");
        assert_eq!(p.kind, CnilPageKind::Content);
        assert_eq!(p.title, "Élections professionnelles : questions-réponses");
        assert_eq!(p.date.as_deref(), Some("2022-10-24"));
        assert_eq!(
            p.body,
            "La CNIL rappelle quelques principes.\n\nListe électorale\n\nLes mentions :\n- les nom et prénom ;\n- l’âge.\n\n1. Quelles mentions ?\n\nCelles de l’accord.\n\nDonnée | Durée\nCV | 2 ans\n\nTextes de référence\n- Code du travail, art. L. 2314-29"
        );
    }

    #[test]
    fn a_cnil_direct_answer_is_its_question_and_its_answer() {
        let html = page(
            "x",
            "cnil-direct\\/question\\/859",
            include_str!("../tests/fixtures/cnil_direct.html"),
        );
        let CnilRead::Page(p) = cnil_page(&html).unwrap() else {
            panic!("an answer")
        };
        assert_eq!(p.uid, "cnil_direct_859");
        assert_eq!(p.kind, CnilPageKind::Direct);
        assert_eq!(p.title, "Recrutement : que faire ?");
        assert_eq!(p.date, None);
        assert_eq!(
            p.body,
            "Pour vous conformer aux règles, vous devez :\n- Informer les candidats."
        );
        assert_eq!(
            cnil_links(&html),
            ["/fr/cnil-direct/question/349".to_string()]
        );
    }

    #[test]
    fn a_hub_a_tool_and_a_listing_are_navigation() {
        for (class, path) in [
            ("page-hub", "node\\/507"),
            ("page", "node\\/163808"),
            ("x", "cnil-direct\\/thematique\\/49"),
        ] {
            assert_eq!(
                cnil_page(&page(class, path, "<h1>Hub</h1>")),
                Ok(CnilRead::Navigation)
            );
        }
        assert!(cnil_page(&page("contenu-generique", "node\\/1", "<p>rien</p>")).is_err());
    }

    #[test]
    fn a_framework_is_its_number_and_name_and_the_acts_it_rests_on() {
        let html = page(
            "norme",
            "node\\/164708",
            include_str!("../tests/fixtures/cnil_norme.html"),
        );
        let CnilRead::Page(p) = cnil_page(&html).unwrap() else {
            panic!("a framework")
        };
        assert_eq!(p.uid, "cnil_164708");
        assert_eq!(p.title, "Acte réglementaire unique RU - 082 : VidéoCRA");
        assert_eq!(
            p.body,
            "Arrêté du 6 octobre 2022 portant autorisation de traitements automatisés de données à caractère personnel destinés à la sécurisation et au contrôle des personnes dans les lieux de rétention administrative (VidéoCRA)\n\nTexte officiel\n\nDélibération n° 2022-045 du 31 mars 2022 portant avis sur un projet d'arrêté portant autorisation de traitements automatisés de données à caractère personnel destinés à la sécurisation et au contrôle des personnes dans les lieux de rétention administrative"
        );
    }

    #[test]
    fn a_glossary_term_reads_as_an_article_does() {
        let html = page(
            "definition",
            "node\\/84965",
            "<div class=\"ctn-gen node-definition\"><div class='ctn-gen-titre'><h1>Accountability</h1></div><div class=\"content\"><p>Une obligation.</p></div></div>",
        );
        let CnilRead::Page(p) = cnil_page(&html).unwrap() else {
            panic!("a term")
        };
        assert_eq!(
            (p.uid.as_str(), p.kind, p.title.as_str(), p.body.as_str()),
            (
                "cnil_84965",
                CnilPageKind::Definition,
                "Accountability",
                "Une obligation."
            )
        );
    }

    #[test]
    fn the_links_read_are_the_main_region_s_pages() {
        let html = page(
            "page-hub",
            "node\\/1",
            r#"<a href="/fr/biometrie">B</a><a href="https://www.cnil.fr/fr/biometrie">B</a>
<a href="/fr/tag/RGPD">T</a><a href="/sites/default/files/a.pdf">P</a><a href="/fr/sites/cnil/files/b.pdf">P</a>
<a href="/fr/mediatheque?page=3">M</a><a href="/fr/mediatheque?field_scald_collection_tid=116">M</a>
<a href="/fr/guide#ancre">G</a><a href="/en/guide">E</a><a href="https://www.legifrance.gouv.fr/x">L</a><a href="/fr">Accueil</a>"#,
        );
        assert_eq!(
            cnil_links(&html),
            ["/fr/biometrie", "/fr/mediatheque?page=3", "/fr/guide"]
        );
    }

    #[test]
    fn a_news_listing_names_each_item_by_its_node() {
        let html = r#"<div class="view-content"><div class="views-row"><div id="list-item-169212" class="row liste list-item">
<h3 class='ctn-gen-liste-titre'><a href="/fr/ia-en-soins-guide-has-cnil">IA en contexte de soins</a></h3></div>
<div class="grid"><h3><a href="/fr/ia-en-soins-guide-has-cnil">IA</a></h3></div></div>
<div class="views-row"><div id="list-item-169104" class="row liste list-item"><h3><a href="/fr/rejeu-de-session-vos-droits">Rejeu</a></h3></div></div></div>"#;
        assert_eq!(
            cnil_news_listing(html),
            [
                (
                    "cnil_169212".to_string(),
                    "/fr/ia-en-soins-guide-has-cnil".to_string()
                ),
                (
                    "cnil_169104".to_string(),
                    "/fr/rejeu-de-session-vos-droits".to_string()
                ),
            ]
        );
    }

    #[test]
    fn the_sitemap_lists_each_page_and_its_last_change() {
        let xml = r#"<urlset><url><loc>https://www.cnil.fr/fr</loc><changefreq>daily</changefreq></url>
<url><loc>https://www.cnil.fr/fr/donnees-personnelles/agr%C3%A9ment</loc><lastmod>2021-11-17T15:19Z</lastmod></url></urlset>"#;
        assert_eq!(
            cnil_sitemap(xml),
            [
                SitemapEntry {
                    url: "https://www.cnil.fr/fr".into(),
                    lastmod: None
                },
                SitemapEntry {
                    url: "https://www.cnil.fr/fr/donnees-personnelles/agr%C3%A9ment".into(),
                    lastmod: Some("2021-11-17T15:19Z".into())
                },
            ]
        );
    }
}
