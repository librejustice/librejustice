//! Newfoundland and Labrador's consolidated statutes and regulations, as the House of Assembly prints them in Word HTML.

use std::sync::LazyLock;

use regex::Regex;

use crate::consolidated::ConsolidatedArticle;

pub struct NlText {
    /// `SNL 2008, c A-1.01`, `RSNL 1990, c A-2`, `NLR 79/16`.
    pub citation: Option<String>,
    /// An Act's chapter, `A-1.01`, or with its year when unlettered, `1961 c51`; a regulation's number, `79/16`.
    pub number: String,
    pub regulation: bool,
    pub name: String,
    pub articles: Vec<ConsolidatedArticle>,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<p\b[^>]*>|</?table\b[^>]*>|</?div\b[^>]*>|</body>").unwrap()
});
static CLASS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)class="?([A-Za-z0-9]+)"#).unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title>(.*?)</title>").unwrap());
static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(R?SNL)\s*(\d{4})\s+)?CHAPTER\s+((?:[A-Z]-)?\d+(?:\.\d+)*)\s*-\s*(.*)$")
        .unwrap()
});
static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(R?SNL)\s*(\d{4})\s+CHAPTER\s+((?:[A-Z]-)?\d+(?:\.\d+)*)").unwrap()
});
static CHAPTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^CHAPTER\s+((?:[A-Z]-)?\d+(?:\.\d+)*)").unwrap());
static REGULATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(C?NLR)\s+(\d+/\d+)\s*-\s*(.*)$").unwrap());
static REG_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bREGULATIONS?\s+(\d+/\d+)").unwrap());
static UNDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+under\s+(?:the\s+)?.*$").unwrap());
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}) c?([A-Z]-\d+(?:\.\d+)*)").unwrap());
static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[[^\]]*\]\s*$").unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)*[A-Z]?)\.\s*(.*)$").unwrap());
static CITED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)may be cited as (?:the )?(.+?)\s*\.?$").unwrap());
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<tr\b.*?</tr>").unwrap());
static CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<td\b.*?</td>").unwrap());
static LAYOUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)class="?(?:Section|Sidenote|ActTitle|RegTitle|Chapter)\b"#).unwrap()
});
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)href="/Legislation/sr/(?:(statutes|regulations)/([A-Za-z0-9._-]+)|reg_(\d+))\.htm""#,
    )
    .unwrap()
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());
static SUP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?su[pb]\b[^>]*>").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\b[^>]*>").unwrap());

fn plain(fragment: &str) -> String {
    let bare = TAG
        .replace_all(&SUP.replace_all(fragment, ""), " ")
        .into_owned();
    let text = html_escape::decode_html_entities(&bare)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let text = text
        .replace(" .", ".")
        .replace(" ,", ",")
        .replace(" ;", ";")
        .replace(" :", ":")
        .replace("( ", "(")
        .replace(" )", ")");
    match text.matches('"').count() % 2 {
        0 => text
            .split('"')
            .enumerate()
            .map(|(i, piece)| match i % 2 {
                1 => piece.trim(),
                _ => piece,
            })
            .collect::<Vec<_>>()
            .join("\""),
        _ => text,
    }
}

fn heading(inner: &str) -> String {
    let pieces: Vec<String> = BREAK
        .split(inner)
        .map(plain)
        .filter(|t| !t.is_empty())
        .collect();
    match pieces.split_first() {
        Some((first, [])) => first.clone(),
        Some((first, rest)) => format!("{first} - {}", rest.join(" ")),
        None => String::new(),
    }
}

fn rows(table: &str) -> Vec<String> {
    ROW.find_iter(table)
        .map(|r| {
            CELL.find_iter(r.as_str())
                .map(|c| plain(c.as_str()))
                .filter(|c| !c.is_empty())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .filter(|r| r.chars().any(char::is_alphanumeric))
        .collect()
}

#[derive(Default)]
struct Draft {
    num: String,
    headnote: Option<String>,
    path: Option<String>,
    lines: Vec<String>,
    nota: Vec<String>,
}

impl Draft {
    fn finish(self) -> ConsolidatedArticle {
        let lines: Vec<String> = self.headnote.into_iter().chain(self.lines).collect();
        ConsolidatedArticle {
            num: self.num,
            title_path: self.path,
            texte: lines.join("\n"),
            nota: (!self.nota.is_empty()).then(|| self.nota.join("\n")),
        }
    }
}

enum Block<'a> {
    Paragraph(&'a str, &'a str),
    Table(&'a str),
}

fn blocks(body: &str) -> Vec<Block<'_>> {
    let tokens: Vec<regex::Match> = TOKEN.find_iter(body).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let tag = t.as_str().to_ascii_lowercase();
        if tag.starts_with("<table") {
            let mut depth = 0;
            let mut j = i;
            while j < tokens.len() {
                let u = tokens[j].as_str().to_ascii_lowercase();
                depth += i32::from(u.starts_with("<table")) - i32::from(u.starts_with("</table"));
                if depth == 0 {
                    break;
                }
                j += 1;
            }
            let end = tokens.get(j).map_or(body.len(), |e| e.end());
            if !LAYOUT.is_match(&body[t.start()..end]) {
                out.push(Block::Table(&body[t.start()..end]));
                i = j + 1;
                continue;
            }
        }
        if tag.starts_with("<p") {
            let class = CLASS
                .captures(t.as_str())
                .and_then(|c| c.get(1))
                .map_or("", |c| c.as_str());
            let end = tokens.get(i + 1).map_or(body.len(), |n| n.start());
            out.push(Block::Paragraph(class, &body[t.end()..end]));
        }
        i += 1;
    }
    out
}

const SKIPPED: [&str; 18] = [
    "Chapter",
    "ActTitle",
    "LongTitle",
    "AssentedTo",
    "Analysis",
    "AnalysisPara",
    "Enacting",
    "Copyright",
    "Amended",
    "RegTitle",
    "RegLongTitle",
    "Authority",
    "Dated",
    "MsoSignature",
    "MsoNormal",
    "Unknown",
    "CenteredText",
    "",
];

fn title_case(upper: &str) -> String {
    const SMALL: [&str; 12] = [
        "and",
        "of",
        "the",
        "for",
        "to",
        "in",
        "on",
        "by",
        "a",
        "an",
        "or",
        "respecting",
    ];
    upper
        .split(' ')
        .enumerate()
        .map(|(i, w)| {
            let lower = w.to_lowercase();
            match i > 0 && SMALL.contains(&lower.as_str()) {
                true => lower,
                false => lower
                    .split('-')
                    .map(|part| {
                        let mut c = part.chars();
                        c.next()
                            .map(|f| f.to_uppercase().chain(c).collect())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<String>>()
                    .join("-"),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub enum NlLink {
    Statute(String),
    RegulationPage(String),
    Regulation(String),
}

/// The title index's and the regulation pages' links, by page name: `a14`, `reg_794`'s `794`, `rc160079`.
pub fn newfoundland_links(page: &[u8]) -> Vec<NlLink> {
    LINK.captures_iter(&crate::juricaf::decode_page(page))
        .map(|c| match (c.get(1), c.get(2), c.get(3)) {
            (Some(folder), Some(name), _) if folder.as_str().eq_ignore_ascii_case("statutes") => {
                NlLink::Statute(name.as_str().to_string())
            }
            (Some(_), Some(name), _) => NlLink::Regulation(name.as_str().to_string()),
            (_, _, Some(n)) => NlLink::RegulationPage(n.as_str().to_string()),
            _ => unreachable!("the pattern takes a folder and a name, or a page number"),
        })
        .collect()
}

pub fn newfoundland_text(page: &[u8]) -> Result<NlText, String> {
    let page = &crate::juricaf::decode_page(page);
    let title = TITLE
        .captures(page)
        .map(|c| NOTE.replace(&plain(&c[1]), "").into_owned())
        .unwrap_or_default();
    let body = &page[page.to_ascii_lowercase().find("<body").ok_or("no body")?..];
    let mut articles = Vec::new();
    let mut current: Option<Draft> = None;
    let mut order: Option<Draft> = None;
    let (mut started, mut scheduled) = (false, false);
    let mut path: [Option<String>; 2] = Default::default();
    let mut sidenote = None;
    let mut cited = None;
    let mut year = None;
    let mut head = None;
    let (mut chapter, mut reg, mut printed) = (None, None, None);
    for block in blocks(body) {
        let (class, inner) = match block {
            Block::Table(table) => {
                for d in [current.as_mut(), order.as_mut()].into_iter().flatten() {
                    d.lines.extend(rows(table));
                }
                continue;
            }
            Block::Paragraph(class, inner) => (class, inner),
        };
        let text = plain(inner);
        match class {
            "Chapter" => {
                chapter = chapter.or_else(|| CHAPTER.captures(&text).map(|c| c[1].to_string()))
            }
            "ActTitle" => printed = printed.or_else(|| Some(plain(&BREAK.replace_all(inner, " ")))),
            "RegLongTitle" => {
                printed = printed.or_else(|| Some(UNDER.replace(&text, "").into_owned()))
            }
            "RegTitle" => {
                reg = reg.or_else(|| {
                    let n = REG_NUMBER.captures(&text)?;
                    let prefix = match text.to_uppercase().contains("CONSOLIDATED") {
                        true => "CNLR",
                        false => "NLR",
                    };
                    Some((prefix, n[1].to_string()))
                })
            }
            _ => {}
        }
        match (order.as_mut(), class) {
            (Some(_), "Copyright") => {}
            (Some(d), "RSN") => d.nota.push(text.clone()),
            (Some(d), _) if !text.is_empty() => d.lines.push(text.clone()),
            (None, "RegTitle") if !text.is_empty() && !REG_NUMBER.is_match(&text) => {
                order = Some(Draft {
                    num: title_case(&heading(inner)),
                    ..Default::default()
                })
            }
            _ => {}
        }
        if head.is_none() {
            head = HEAD
                .captures(&text)
                .map(|c| (c[1].to_string(), c[2].to_string(), c[3].to_string()));
        }
        if matches!(class, "Chapter" | "ActTitle" | "RegTitle") {
            started = true;
        }
        if !started
            || text.is_empty()
            || SKIPPED.contains(&class) && !(scheduled && class == "CenteredText")
        {
            continue;
        }
        match class {
            "Schedule" => {
                articles.extend(current.take().map(Draft::finish));
                scheduled = true;
                current = Some(Draft {
                    num: heading(inner),
                    ..Default::default()
                });
            }
            "RSN" => {
                year = year.or_else(|| {
                    YEAR.captures(&text)
                        .map(|c| (c[1].to_string(), c[2].to_string()))
                });
                if let Some(d) = current.as_mut() {
                    d.nota.push(text);
                }
            }
            _ if scheduled => {
                if let Some(d) = current.as_mut() {
                    d.lines.push(text);
                }
            }
            "Part" => path = [Some(heading(inner)), None],
            "Topic1" => path[1] = Some(heading(inner)),
            "Sidenote" => sidenote = Some(text),
            "Section" | "AmdSection" | "ConvSection" if NUMBER.is_match(&text) => {
                let c = NUMBER.captures(&text).expect("matched");
                articles.extend(current.take().map(Draft::finish));
                if cited.is_none() {
                    cited = CITED.captures(&c[2]).map(|m| m[1].to_string());
                }
                let names: Vec<&str> = path.iter().filter_map(|p| p.as_deref()).collect();
                current = Some(Draft {
                    num: c[1].to_string(),
                    headnote: sidenote.take(),
                    path: (!names.is_empty()).then(|| names.join(" > ")),
                    lines: Some(c[2].to_string())
                        .filter(|l| !l.is_empty())
                        .into_iter()
                        .collect(),
                    nota: Vec::new(),
                });
            }
            _ => {
                if let Some(d) = current.as_mut() {
                    d.lines.push(text);
                }
            }
        }
    }
    articles.extend(current.map(Draft::finish));
    if articles.is_empty() {
        articles.extend(order.filter(|d| !d.lines.is_empty()).map(Draft::finish));
    }
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for a in &mut articles {
        let n = seen.entry(a.num.clone()).or_default();
        *n += 1;
        if *n > 1 {
            a.num = format!("{} ({n})", a.num);
        }
    }
    let (citation, number, regulation, name) = if let Some((prefix, n)) = reg.or_else(|| {
        REGULATION.captures(&title).map(|c| {
            (
                if &c[1] == "CNLR" { "CNLR" } else { "NLR" },
                c[2].to_string(),
            )
        })
    }) {
        let fallback = REGULATION.captures(&title).map(|c| c[3].to_string());
        (Some(format!("{prefix} {n}")), n, true, printed.or(fallback))
    } else {
        let titled = ACT.captures(&title);
        let chapter = chapter
            .or_else(|| head.as_ref().map(|h| h.2.clone()))
            .or_else(|| titled.as_ref().map(|c| c[3].to_string()))
            .ok_or_else(|| format!("no chapter, title {title}"))?;
        let dated = head
            .filter(|h| h.2 == chapter)
            .map(|h| (h.0, h.1))
            .or_else(|| {
                let c = titled.as_ref().filter(|c| c[3] == chapter)?;
                Some((c.get(1)?.as_str().to_string(), c[2].to_string()))
            })
            .or_else(|| {
                year.filter(|y| y.1 == chapter)
                    .map(|y| ("SNL".to_string(), y.0))
            });
        let number = match chapter.contains('-') {
            true => chapter.clone(),
            false => {
                let y = dated
                    .as_ref()
                    .ok_or_else(|| format!("chapter {chapter} without its year"))?;
                format!("{} c{chapter}", y.1)
            }
        };
        let citation = dated.map(|(prefix, y)| format!("{prefix} {y}, c {chapter}"));
        let fallback = titled.map(|c| c[4].to_string());
        (citation, number, false, printed.or(fallback))
    };
    let name = cited
        .or_else(|| {
            name.map(|n| match n.chars().any(char::is_lowercase) {
                true => n,
                false => title_case(&n),
            })
        })
        .ok_or("no name")?;
    Ok(NlText {
        citation,
        number,
        regulation,
        name,
        articles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACT_PAGE: &str = r#"<html><head><title>SNL2008 CHAPTER A-1.01 - ABITIBI-CONSOLIDATED RIGHTS
AND ASSETS ACT [s2 not in force]</title></head><body>
<table><tr><td><a href="/">Home</a></td></tr></table>
<p class="Chapter"><span>CHAPTER A-1.01</span>
<p class="ActTitle"><span>ABITIBI-CONSOLIDATED RIGHTS<br>AND ASSETS ACT</span>
<p class="Analysis">Analysis
<p class="AnalysisPara"><A HREF=#1_> 1. Short title</a>
<p class="Part"><span>PART I<br>INTERPRETATION</span>
<p style="mso-element:frame" class="Sidenote"><b>Short title</b>
<p class="Section"><b>1.</b> This Act may be cited as the <i>Abitibi-Consolidated Rights and Assets Act</i>
.
<p class="RSN"><A HREF="x">2008 cA-1.01 s1</A>
<p><A HREF=#top>Back to Top</A></p>
<p class="Sidenote">Definitions
<p class="Section"><b>2.</b> In this Act
<p class="Definition">(a) "assets" means things;
<p class="Paragraph">(b) "lands" includes buildings.
<p class="RSN">2008 cA-1.01 s2; 2010 c39 s1
<p class="Schedule">Schedule A
<p class="CenteredText">Timber Rights
<table><tr><td><p class="Table">VOL.</td><td><p class="Table">FOLIO</td></tr><tr><td><p class="Table">TL 2</td><td><p class="Table">112</td></tr></table>
<p class="RSN">2008 cA-1.01 Sch A
<p class="Copyright">©Queen's Printer
</body></html>"#;

    #[test]
    fn an_act_reads_as_its_sections_headed_by_their_sidenotes_then_its_schedules() {
        let t = newfoundland_text(ACT_PAGE.as_bytes()).unwrap();
        assert_eq!(t.citation.as_deref(), Some("SNL 2008, c A-1.01"));
        assert_eq!(t.number, "A-1.01");
        assert!(!t.regulation);
        assert_eq!(t.name, "Abitibi-Consolidated Rights and Assets Act");
        let nums: Vec<&str> = t.articles.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, ["1", "2", "Schedule A"]);
        assert_eq!(
            t.articles[0].texte,
            "Short title\nThis Act may be cited as the Abitibi-Consolidated Rights and Assets Act."
        );
        assert_eq!(
            t.articles[0].title_path.as_deref(),
            Some("PART I - INTERPRETATION")
        );
        assert_eq!(t.articles[0].nota.as_deref(), Some("2008 cA-1.01 s1"));
        assert_eq!(
            t.articles[1].texte,
            "Definitions\nIn this Act\n(a) \"assets\" means things;\n(b) \"lands\" includes buildings."
        );
        assert_eq!(
            t.articles[2].texte,
            "Timber Rights\nVOL. | FOLIO\nTL 2 | 112"
        );
        assert_eq!(t.articles[2].nota.as_deref(), Some("2008 cA-1.01 Sch A"));
    }

    #[test]
    fn a_regulation_keys_on_its_number_and_reads_its_name_from_section_1() {
        let page = r#"<html><head><title>NLR 79/16 - Access to Abortion Services Regulations under the Access to Abortion Services Act</title></head><body>
<p class="RegTitle">NEWFOUNDLAND AND LABRADOR REGULATION 79/16
<p class="Authority">Under the authority of section 13 of the Act, the Lieutenant-Governor in Council makes the following regulations.
<p class="Sidenote">Short title
<p class="Section">1. These regulations may be cited as the Access to Abortion Services Regulations .
<p class="RSN">79/16 s1
</body></html>"#;
        let t = newfoundland_text(page.as_bytes()).unwrap();
        assert_eq!(t.citation.as_deref(), Some("NLR 79/16"));
        assert_eq!(t.number, "79/16");
        assert!(t.regulation);
        assert_eq!(t.name, "Access to Abortion Services Regulations");
        assert_eq!(t.articles.len(), 1);
    }

    #[test]
    fn an_order_without_numbered_sections_reads_as_one_article_named_by_its_heading() {
        let page = r#"<html><head><title>CNLR 846/96 - Flatrock Municipal Planning Area</title></head><body>
<p class="RegTitle"><table><tr><td>&nbsp;</td></tr></table>
CONSOLIDATED NEWFOUNDLAND AND LABRADOR REGULATION 846/96
<p class="RegLongTitle">Flatrock Municipal Planning Area
<p class="Authority">Under the authority of section 11 of the Urban and Rural Planning Act
<p class="RegTitle">PLANNING <span>AREA</span>
<p class="RegsText">All that area within the boundary of the Town of Flatrock.
<p class="MsoNormal">Beginning at a point.
<p class="RSN">846/96
<p class="Copyright">Queen's Printer
</body></html>"#;
        let t = newfoundland_text(page.as_bytes()).unwrap();
        assert_eq!(t.citation.as_deref(), Some("CNLR 846/96"));
        assert_eq!(t.name, "Flatrock Municipal Planning Area");
        assert_eq!(t.articles.len(), 1);
        let a = &t.articles[0];
        assert_eq!(a.num, "Planning Area");
        assert_eq!(
            a.texte,
            "All that area within the boundary of the Town of Flatrock.\nBeginning at a point."
        );
        assert_eq!(a.nota.as_deref(), Some("846/96"));
    }

    #[test]
    fn the_body_names_the_act_when_the_title_was_left_from_another() {
        let page = r#"<html><head><title>SNL2013 CHAPTER A-3.1 - ADOPTION ACT, 2013</title></head><body>
<p class="CenteredText">RSNL1990 CHAPTER A-14
<p class="ActTitle">ARBITRATION ACT
<p class="Chapter">CHAPTER A-14
<p class="Sidenote">Short title
<p class="Section"><b>1.</b> This Act may be cited as the<i> Arbitration Act.</i>
<p class="RSN">1985 c8 s1
</body></html>"#;
        let t = newfoundland_text(page.as_bytes()).unwrap();
        assert_eq!(t.citation.as_deref(), Some("RSNL 1990, c A-14"));
        assert_eq!(t.number, "A-14");
        assert_eq!(t.name, "Arbitration Act");
    }
}
