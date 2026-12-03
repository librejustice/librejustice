//! A parliamentary document cut into passages at its headings: a Sénat report, an Assemblée document.

use std::sync::LazyLock;

use regex::Regex;

/// One passage of a document, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    /// `report`, `debate`, `amendment`.
    pub zone: &'static str,
    /// The bill article's heading as printed, `Article 2 bis`.
    pub label: Option<String>,
    /// The bill article the passage concerns, `1er`, `2 bis`, `5 bis AA`.
    pub bill_article: Option<String>,
    pub heading: String,
    /// Empty under a report's heading that has no text of its own, a part's title over its first division.
    pub text: String,
    /// The amendments a debate passage discusses, `656`.
    pub amendments: Vec<String>,
    pub speakers: Vec<Speaker>,
}

/// Who speaks in a debate passage: the Assemblée's actor id, the name and quality printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub actor: String,
    pub name: String,
    pub quality: Option<String>,
}

/// A section longer than this many bytes is cut at a paragraph, its next passage under the same heading.
pub const MAX_PASSAGE_BYTES: usize = 20_000;

static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<(h[1-6])\b[^>]*>(.*?)</h[1-6]>|<p\b([^>]*)>(.*?)</p>|<table\b|</table>")
        .expect("regex")
});

pub(crate) static ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^Articles?\s+((?:\d+|premier|1er|unique)(?:\s*er)?(?:\s+(?:bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies|undecies|duodecies|terdecies|quaterdecies|quindecies|sexdecies|septdecies|octodecies|novodecies|vicies)\b)?(?-i:\s+[A-Z]{1,3}\b)?)",
    )
    .expect("regex")
});

/// The parts that print a bill's text or point elsewhere, left to their own documents.
static DROPPED_PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(TABLEAU COMPARATIF|TEXTE (ADOPTÉ|ÉLABORÉ) PAR LA COMMISSION|LA LOI EN CONSTRUCTION|Les thèmes associés)")
        .expect("regex")
});

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").expect("regex"));

static CELL_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</t[dh]>").expect("regex"));

/// The inline tags, joined to their neighbours as a browser joins them: `<strong>loup</strong>,`
/// reads `loup,`. A superscript stays apart, a footnote's call not glued to its word.
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)</?(?:a|abbr|b|cite|em|font|i|mark|q|s|small|span|strong|u)\b[^>]*>")
        .expect("regex")
});

pub(crate) fn text_of(fragment: &str) -> String {
    let joined = INLINE.replace_all(fragment, "");
    let spaced = CELL_END.replace_all(&joined, " ");
    let bare = TAG.replace_all(&spaced, " ");
    html_escape::decode_html_entities(&bare)
        .replace(['\u{a0}', '\u{202f}'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `1er` for `premier` and `1 er`, spaces single.
pub(crate) fn article_key(printed: &str) -> String {
    let key = printed.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = key.to_lowercase();
    for first in ["premier", "1 er", "1er"] {
        if let Some(rest) = lower.strip_prefix(first) {
            if rest.is_empty() || rest.starts_with(' ') {
                return format!("1er{}", &key[first.len()..]);
            }
        }
    }
    key
}

struct Section {
    heading: String,
    label: Option<String>,
    bill_article: Option<String>,
    lines: Vec<String>,
}

/// What a block of a document's page is to the cut.
enum Role {
    Heading(u8),
    Text,
    Skip,
}

/// A Sénat report's page, `rap/<folder>/<folder>_mono.html`: a passage per heading from the
/// report's first converted paragraph, an article's commentary under its bill article.
pub fn senat_report(html: &str) -> Vec<Passage> {
    let start = html.find("class=\"sh_").unwrap_or(html.len());
    let end = html[start..]
        .find("class=\"page-infos\"")
        .map_or(html.len(), |e| start + e);
    cut(&html[start..end], |tag, class, text| match tag.as_bytes() {
        [b'h' | b'H', level] => Role::Heading(level - b'0'),
        _ if class.contains("sh_center")
            && text.len() < 300
            && !text.ends_with('.')
            && ARTICLE.is_match(text) =>
        {
            Role::Heading(6)
        }
        _ => Role::Text,
    })
}

/// The Assemblée's heading styles and their depth: its parts, its numbered divisions, an
/// article's examination, and the same in an annex (`assnatAnx4Pt1`).
static AN_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^assnat(?:AN([1-6])[A-Za-z]+|EXA(7)Article|Anx([2-6])[A-Za-z0-9]+)$")
        .expect("regex")
});

/// An Assemblée document's page, `/dyn/opendata/<uid>.html`: a passage per heading its Word
/// styles mark, its table of contents and running headers left out.
pub fn an_document(html: &str) -> Vec<Passage> {
    cut(html, |tag, class, _| {
        if class.starts_with("assnatTOC") || class == "assnatHeader" {
            return Role::Skip;
        }
        if let [b'h' | b'H', level] = tag.as_bytes() {
            return Role::Heading(level - b'0');
        }
        AN_HEADING
            .captures(class)
            .and_then(|c| c.iter().skip(1).flatten().next())
            .and_then(|m| m.as_str().parse().ok())
            .map_or(Role::Text, |level: u8| Role::Heading(level.min(6)))
    })
}

static CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bclass\s*=\s*"([^"]*)""#).expect("regex"));

/// Cuts `body` at the blocks `role` names headings: a heading inside a table is text, a heading
/// with no text of its own a passage with none, and a part whose heading [`DROPPED_PART`] names is
/// left out to the next part.
fn cut(body: &str, role: impl Fn(&str, &str, &str) -> Role) -> Vec<Passage> {
    let mut sections: Vec<Section> = Vec::new();
    let mut current: Option<Section> = None;
    let (mut tables, mut dropped) = (0usize, false);
    for c in BLOCK.captures_iter(body) {
        let whole = c.get(0).map_or("", |m| m.as_str());
        if whole.eq_ignore_ascii_case("</table>") {
            tables = tables.saturating_sub(1);
            continue;
        }
        if whole
            .get(..6)
            .is_some_and(|t| t.eq_ignore_ascii_case("<table"))
        {
            tables += 1;
            continue;
        }
        let (tag, attributes, inner) = match (c.get(1), c.get(2), c.get(3), c.get(4)) {
            (Some(h), Some(inner), _, _) => (h.as_str(), "", inner.as_str()),
            (_, _, attributes, Some(inner)) => {
                ("p", attributes.map_or("", |a| a.as_str()), inner.as_str())
            }
            _ => continue,
        };
        let text = text_of(inner);
        if text.is_empty() {
            continue;
        }
        let class = CLASS
            .captures(attributes)
            .and_then(|c| c.get(1))
            .map_or("", |m| m.as_str());
        let level = match role(tag, class, &text) {
            Role::Skip => continue,
            Role::Heading(level) if tables == 0 => Some(level),
            _ => None,
        };
        match level {
            Some(level) => {
                if level <= 2 {
                    dropped = DROPPED_PART.is_match(&text);
                }
                sections.extend(current.take());
                if !dropped {
                    let article = ARTICLE.captures(&text);
                    current = Some(Section {
                        label: article.as_ref().map(|a| a[0].to_string()),
                        bill_article: article.as_ref().map(|a| article_key(&a[1])),
                        heading: text,
                        lines: Vec::new(),
                    });
                }
            }
            None => {
                if let Some(s) = current.as_mut() {
                    s.lines.push(text);
                }
            }
        }
    }
    sections.extend(current);

    let mut passages = Vec::new();
    let mut sections = sections.into_iter().peekable();
    while let Some(s) = sections.next() {
        let pieces = pieces(s.lines);
        if pieces.is_empty() {
            // `I.` printed apart from its title, `I. Le droit`, which the next heading repeats.
            if sections
                .peek()
                .is_some_and(|next| next.heading.starts_with(&s.heading))
            {
                continue;
            }
            passages.push(passage(
                &s.heading,
                &s.label,
                &s.bill_article,
                String::new(),
            ));
        }
        for text in pieces {
            passages.push(passage(&s.heading, &s.label, &s.bill_article, text));
        }
    }
    passages
}

/// A section's lines joined, a new piece opened at the line that would take it over [`MAX_PASSAGE_BYTES`].
pub(crate) fn pieces(lines: Vec<String>) -> Vec<String> {
    piece_ranges(lines.iter().map(String::len))
        .into_iter()
        .map(|r| lines[r].join("\n"))
        .collect()
}

/// The lines each piece takes, given each line's length in bytes.
pub(crate) fn piece_ranges(lens: impl Iterator<Item = usize>) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let (mut start, mut bytes) = (0, 0);
    let mut end = 0;
    for (i, len) in lens.enumerate() {
        if i > start && bytes + 1 + len > MAX_PASSAGE_BYTES {
            ranges.push(start..i);
            (start, bytes) = (i, 0);
        }
        bytes += if i > start { 1 + len } else { len };
        end = i + 1;
    }
    if end > start {
        ranges.push(start..end);
    }
    ranges
}

fn passage(
    heading: &str,
    label: &Option<String>,
    bill_article: &Option<String>,
    text: String,
) -> Passage {
    Passage {
        zone: "report",
        label: label.clone(),
        bill_article: bill_article.clone(),
        heading: heading.to_string(),
        text,
        amendments: Vec::new(),
        speakers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_cut_at_its_headings_and_an_article_s_commentary_names_its_bill_article() {
        let html = r#"<div id="toc"><h2>EXAMEN DES ARTICLES</h2></div>
<p class="sh_center">N° 762</p>
<h2>EXAMEN DES ARTICLES</h2>
<h6>Article&nbsp;1er Projets d'avenir agricole</h6>
<p class="sh_justify">Le présent article crée un label.</p>
<table><tr><td><p class="sh_center">Article 3</p></td></tr></table>
<h6>Article&nbsp;5&nbsp;bis&nbsp;AA (nouveau) Prise en compte</h6>
<p class="sh_justify">La commission a adopté cet article.</p>
<p class="sh_center"><em>Article 6 - Mettre en cohérence</em></p>
<p class="sh_justify">Article 6 du code rural.</p>
<p class="sh_center">Article 7 de la loi</p>
<p class="sh_justify">Texte sept.</p>
<h2>TABLEAU COMPARATIF</h2>
<p class="sh_justify">Texte du projet de loi.</p>
<div class="page-infos"><h2>Les thèmes associés</h2></div>"#;
        let passages = senat_report(html);
        let keys: Vec<_> = passages
            .iter()
            .map(|p| (p.bill_article.as_deref(), p.text.as_str()))
            .collect();
        assert_eq!(
            keys,
            [
                (None, ""),
                (Some("1er"), "Le présent article crée un label.\nArticle 3"),
                (Some("5 bis AA"), "La commission a adopté cet article."),
                (Some("6"), "Article 6 du code rural."),
                (Some("7"), "Texte sept."),
            ]
        );
        assert_eq!(passages[0].heading, "EXAMEN DES ARTICLES");
        assert_eq!(passages[2].label.as_deref(), Some("Article 5 bis AA"));
    }

    #[test]
    fn an_inline_tag_joins_its_neighbours_and_a_block_or_a_superscript_parts_them() {
        assert_eq!(
            text_of(
                "visant à <strong>diminuer la prédation</strong>, alors (<em>AFIT</em>)<br>\
                 Article 1<sup>er</sup><td>A</td><td>B</td>"
            ),
            "visant à diminuer la prédation, alors (AFIT) Article 1 er A B"
        );
    }

    #[test]
    fn an_assemblee_document_is_cut_at_its_heading_styles_a_heading_with_no_text_kept() {
        let html = r#"<p class="assnatTOC1">Introduction</p>
<p class="assnatHeader">- 3 -</p>
<p class="assnatAN1PARTIE">Introduction</p>
<p class="assnatANTexte">Le rapport porte sur le texte.</p>
<p class="assnatAN2GRANDI">I.</p>
<p class="assnatAN2GRANDI">I. Le droit en vigueur</p>
<p class="assnatANTexte">Le code prévoit.</p>
<p class="assnatAN2GRANDI">II. Le dispositif</p>
<p class="assnatAN3TITRE">A. Une mesure</p>
<p class="assnatANTexte">Le texte crée une aide.</p>
<p class="assnatEXA7Article">Article 1<sup>er</sup></p>
<p class="assnatANTexte">L'article modifie le code.</p>
<p class="assnatAnx4Pt1">1. Une précision</p>
<p class="assnatANTexte">En annexe.</p>"#;
        let passages = an_document(html);
        let keys: Vec<_> = passages
            .iter()
            .map(|p| {
                (
                    p.heading.as_str(),
                    p.bill_article.as_deref(),
                    p.text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            keys,
            [
                ("Introduction", None, "Le rapport porte sur le texte."),
                ("I. Le droit en vigueur", None, "Le code prévoit."),
                ("II. Le dispositif", None, ""),
                ("A. Une mesure", None, "Le texte crée une aide."),
                ("Article 1 er", Some("1er"), "L'article modifie le code."),
                ("1. Une précision", None, "En annexe."),
            ]
        );
    }
}
