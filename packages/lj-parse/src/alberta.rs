//! Alberta's King's Printer: a product page's facts, and the Word HTML of an Act or a regulation.

use std::sync::LazyLock;

use regex::Regex;

use crate::consolidated::ConsolidatedArticle;

pub struct AbProduct {
    pub name: String,
    /// An Act's `A-1.4 2024`, a regulation's `230/99`.
    pub number: Option<String>,
    pub current_to: Option<String>,
    pub status: Option<String>,
    pub regulation: bool,
    /// The HTML page's path on the site, `1266.cfm?page=a01p4.cfm&…&display=html`.
    pub html: String,
}

pub struct AbText {
    pub asof: Option<String>,
    pub regulation: Option<String>,
    pub articles: Vec<ConsolidatedArticle>,
}

static TOP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<B class="TopResult">\s*(?:&quot;|")?\s*<FONT[^>]*>(.*?)</FONT>"#).unwrap()
});
static NOTICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\((?:Download Version|Recently amended[^)]*)\)").unwrap());
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Chapter/Regulation:\s*([^<]+?)\s*</TD>").unwrap());
static CURRENT_TO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Current to (\d{1,2})/(\d{1,2})/(\d{4})").unwrap());
static STATUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Status:\s*([^<]+?)\s*</TD>").unwrap());
static ASOF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Current as of ([A-Z][a-z]+ \d{1,2}, \d{4})").unwrap());
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<p\s+class="?([A-Za-z0-9_-]+)"?[^>]*>(.*?)</p>|<table\b.*?</table>"#)
        .unwrap()
});
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<tr\b.*?</tr>").unwrap());
static CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<td\b.*?</td>").unwrap());
static SECTION_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<span\s+class="?SectionNumber"?[^>]*>(.*?)</span>(?:\s*</span>)?"#).unwrap()
});
static LEADING_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)*[A-Za-z]?)\s+(.*)$").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]+>").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").unwrap());
static REGULATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)ALBERTA REGULATION\s+(\d+/\d+)").unwrap());

fn plain(fragment: &str) -> String {
    let bare = TAG.replace_all(fragment, "");
    html_escape::decode_html_entities(&bare)
        .replace('\u{2011}', "-")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn iso(day: &str) -> Option<String> {
    let parsed = jiff::fmt::strtime::parse("%B %d, %Y", day).ok()?;
    parsed.to_date().ok().map(|d| d.to_string())
}

/// `None` when the page serves no HTML for the product itself.
pub fn alberta_product(page: &str, isbn: &str) -> Option<AbProduct> {
    let tail = format!("&isbncln={isbn}&display=html");
    let end = page.find(&tail)? + tail.len();
    let html = &page[page[..end].rfind("href=\"")? + 6..end];
    Some(AbProduct {
        name: TOP
            .captures(page)
            .map(|c| NOTICE.replace_all(&plain(&c[1]), "").into_owned())?,
        number: NUMBER.captures(page).map(|c| plain(&c[1])),
        current_to: CURRENT_TO
            .captures(page)
            .map(|c| format!("{}-{:0>2}-{:0>2}", &c[3], &c[1], &c[2])),
        status: STATUS.captures(page).map(|c| plain(&c[1])),
        regulation: html.contains("leg_type=Regs"),
        html: html.to_string(),
    })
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

fn headed(num: String) -> Option<Draft> {
    Some(Draft {
        num,
        ..Default::default()
    })
}

/// `Part 10<br>Lawyers' Charges, Recoverable<br>Costs` reads `Part 10 - Lawyers' Charges, Recoverable Costs`.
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

fn appendix(title: &str) -> bool {
    ["Schedule", "Form", "Appendix"]
        .iter()
        .any(|w| title.starts_with(w))
}

/// Sections come one article each until the first schedule; a schedule is one article, its sections lines.
pub fn alberta_text(page: &str) -> Result<AbText, String> {
    let start = page
        .find("htmlDocument")
        .ok_or("no htmlDocument division")?;
    let mut articles = Vec::new();
    let mut current: Option<Draft> = None;
    let mut scheduled = false;
    let mut path: [Option<String>; 3] = Default::default();
    let mut sidenote = None;
    let mut regulation = None;
    for block in BLOCK.captures_iter(&page[start..]) {
        let Some(class) = block.get(1) else {
            let rows = ROW.find_iter(&block[0]).map(|r| {
                CELL.find_iter(r.as_str())
                    .map(|c| plain(c.as_str()))
                    .collect::<Vec<_>>()
                    .join(" | ")
            });
            if let Some(d) = current.as_mut() {
                d.lines
                    .extend(rows.filter(|r| r.chars().any(char::is_alphanumeric)));
            }
            continue;
        };
        let class = class.as_str();
        let inner = &block[2];
        let text = plain(inner);
        if text.is_empty() || class.starts_with("TOC") {
            continue;
        }
        let opens = match class {
            "Schednumhead" => Some(text.clone()),
            "Heading" | "PartTitle" if appendix(&text) => Some(heading(inner)),
            "Preamble" if current.is_none() => Some("Preamble".to_string()),
            _ => None,
        };
        if let Some(num) = opens {
            articles.extend(current.take().map(Draft::finish));
            scheduled |= num != "Preamble";
            current = headed(num);
            if let (true, Some(d)) = (class == "Preamble", current.as_mut()) {
                d.lines.push(text);
            }
            continue;
        }
        let line = match class {
            "Title0" | "Title" => {
                if let Some(c) = REGULATION.captures(&text) {
                    regulation = Some(c[1].to_string());
                }
                None
            }
            "Chapter" | "Chapter0" | "Consolidate" | "Consolidate0" | "Actname" | "Regname"
            | "Enacting" => None,
            "Citation" | "Citation0" => {
                if let Some(d) = current.as_mut() {
                    d.nota.push(text);
                }
                None
            }
            _ if scheduled => Some(text),
            "PartTitle" => {
                path = [Some(heading(inner)), None, None];
                None
            }
            "DivisionTitle" => {
                path[1..].clone_from_slice(&[Some(heading(inner)), None]);
                None
            }
            "Heading" => {
                path[2] = Some(heading(inner));
                None
            }
            c if c.starts_with("Sidenote") => {
                sidenote = Some(text);
                None
            }
            c if c.starts_with("Section") => {
                let numbered = SECTION_NUMBER.captures(inner).and_then(|m| {
                    let num = plain(&m[1]);
                    let rest = plain(&SECTION_NUMBER.replace(inner, ""));
                    (!num.is_empty()).then_some((num, rest))
                });
                match numbered.or_else(|| {
                    LEADING_NUMBER
                        .captures(&text)
                        .map(|c| (c[1].to_string(), c[2].to_string()))
                }) {
                    Some((num, rest)) => {
                        articles.extend(current.take().map(Draft::finish));
                        let names: Vec<&str> = path.iter().filter_map(|x| x.as_deref()).collect();
                        current = Some(Draft {
                            num,
                            headnote: sidenote.take(),
                            path: (!names.is_empty()).then(|| names.join(" > ")),
                            lines: Some(rest).filter(|l| !l.is_empty()).into_iter().collect(),
                            nota: Vec::new(),
                        });
                        None
                    }
                    None => Some(text),
                }
            }
            _ => Some(text),
        };
        if let (Some(line), Some(d)) = (line, current.as_mut()) {
            d.lines.push(line);
        }
    }
    articles.extend(current.map(Draft::finish));
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for a in &mut articles {
        let n = seen.entry(a.num.clone()).or_default();
        *n += 1;
        if *n > 1 {
            a.num = format!("{} ({n})", a.num);
        }
    }
    Ok(AbText {
        asof: ASOF.captures(page).and_then(|c| iso(&c[1])),
        regulation,
        articles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRODUCT: &str = r##"<BR><B class="TopResult">&quot;<FONT color="#CE2821">Access to Information Act (Recently amended, new file coming soon) </FONT>&quot;</B><br>
<TD ALIGN="left">Chapter/Regulation: A-1.4 2024 </TD>
<TD ALIGN="left"> Current to 12/18/2025 </TD>
<A href="1266.cfm?page=a01p4.cfm&leg_type=Acts&isbncln=9780779860791">View PDF</A>
<A href="1266.cfm?page=a01p4.cfm&leg_type=Acts&isbncln=9780779860791&display=html">View HTML</A>
<A href="1266.cfm?page=2025_133.cfm&leg_type=Regs&isbncln=9780779855308&display=html">View HTML</A>"##;

    const ACT: &str = r#"<DIV class="currentToDate"><H2>Current as of December 18, 2025</H2></DIV>
<DIV class="htmlDocument"><html><body>
<p class=Title><span>ACCESS TO INFORMATION ACT</span></p>
<p class=Chapter0><span>Chapter A&#8209;1.4</span></p>
<p class=TOCContents><b>1 </b>Definitions</p>
<p class=Enacting><span>HIS MAJESTY enacts as follows:</span></p>
<p class=PartTitle><span>Part 1<br> Freedom of<br>Information</span></p>
<p class=Sidenote2><span>Definitions</span></p>
<p class=Section><span class=SectionNumber><span style='color:black'>1</span></span><span>&nbsp;&nbsp;&nbsp;In this Act,</span></p>
<p class=Clause><span> (a) &#8220;applicant&#8221; means a person who asks;</span></p>
<p class=Subsection><b><span>(2)</span></b><span>&nbsp;&nbsp;Despite subsection (1), this Act applies.</span></p>
<p class=Citation><span>2024 cA&#8209;1.4 s1</span></p>
<p class=DivisionTitle><span>Division 1<br> Access</span></p>
<p class=SidenoteXSB><span>Fees</span></p>
<p class=SectionXSB><span>3&nbsp;&nbsp;&nbsp;Repealed 2025 c10 s2.</span></p>
<table><tr><td><p>Item</p></td><td><p>Fee</p></td></tr><tr><td><p>1</p></td><td><p>$25</p></td></tr></table>
<p class=Heading><span>Schedule 1</span></p>
<p class=Clause><span>Public bodies listed.</span></p>
</body></html></DIV>"#;

    #[test]
    fn a_product_page_gives_the_name_the_number_and_the_day_its_html_is_current_to() {
        let p = alberta_product(PRODUCT, "9780779860791").unwrap();
        assert_eq!(p.name, "Access to Information Act");
        assert_eq!(p.number.as_deref(), Some("A-1.4 2024"));
        assert_eq!(p.current_to.as_deref(), Some("2025-12-18"));
        assert!(!p.regulation);
        assert_eq!(
            p.html,
            "1266.cfm?page=a01p4.cfm&leg_type=Acts&isbncln=9780779860791&display=html"
        );
        assert!(
            alberta_product(PRODUCT, "9780779855308")
                .unwrap()
                .regulation
        );
        assert!(alberta_product(PRODUCT, "0000000000").is_none());
    }

    #[test]
    fn an_act_reads_as_its_sections_headed_by_their_sidenotes_under_parts_and_divisions() {
        let t = alberta_text(ACT).unwrap();
        assert_eq!(t.asof.as_deref(), Some("2025-12-18"));
        let nums: Vec<&str> = t.articles.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, ["1", "3", "Schedule 1"]);
        let first = &t.articles[0];
        assert_eq!(
            first.title_path.as_deref(),
            Some("Part 1 - Freedom of Information")
        );
        assert_eq!(
            first.texte,
            "Definitions\nIn this Act,\n(a) \u{201c}applicant\u{201d} means a person who asks;\n(2) Despite subsection (1), this Act applies."
        );
        assert_eq!(first.nota.as_deref(), Some("2024 cA-1.4 s1"));
        let third = &t.articles[1];
        assert_eq!(
            third.title_path.as_deref(),
            Some("Part 1 - Freedom of Information > Division 1 - Access")
        );
        assert_eq!(
            third.texte,
            "Fees\nRepealed 2025 c10 s2.\nItem | Fee\n1 | $25"
        );
        assert_eq!(t.articles[2].texte, "Public bodies listed.");
    }
}
