//! Manitoba's consolidated Acts and regulations, one bilingual page each, English and French side by side.

use std::sync::LazyLock;

use regex::Regex;

use crate::consolidated::ConsolidatedArticle;

pub struct MbText {
    /// An Act's chapter, `A2`, `C150.5`; a regulation's number, `73/2015`, `87/88 R`.
    pub number: String,
    pub regulation: bool,
    pub name: String,
    pub name_fr: Option<String>,
    /// The day the page's version is current to, ISO.
    pub asof: Option<String>,
    /// Each article under its code, the same in both columns: a section's number, `sch:1` the first schedule.
    pub english: Vec<(String, ConsolidatedArticle)>,
    pub french: Vec<(String, ConsolidatedArticle)>,
}

pub enum MbLink {
    Statute(String),
    Regulation(String),
}

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"href="(?:\.\./statutes/)?(ccsm|current)/([0-9a-z-]+)\.php"#).unwrap()
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<div id="title_(en|fr)" class="regcol-[ef]">\s*<h1[^>]*>(.*?)</h1>"#).unwrap()
});
static CITATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<span\b").unwrap());
static ACT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bc\. ([A-Z]+\d+(?:\.\d+)*)\b").unwrap());
static REGULATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d+/\d+(?: R)?)\b").unwrap());
static ASOF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"current as of\s+([A-Z][a-z]+)\s+(\d{1,2}),\s+(\d{4})").unwrap());
static ROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<div class="regrow"\s*(?:id="([^"]*)")?[^>]*>"#).unwrap());
/// The end of the main content, its comment's dashes sometimes printed as en dashes.
static MAIN_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("<!(?:--|\u{2013})\\s*end of mainContent").unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<div class="regsign"#).unwrap());
static FRENCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<div[^>]*class="regcol-f"[^>]*>"#).unwrap());
static SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)*)(?:\(\d+(?:\.\d+)*\))?$").unwrap());
static SCHEDULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<h2((?:\s+\w+="[^"]*")*)\s*>(.*?)</h2>"#).unwrap());
/// A schedule's heading is classed `sch`, carries an id `Sch`, `SchA`, `Ann`, `AnnA`, or reads `SCHEDULE A`.
static SCHEDULED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"class="sch"|id="(?:Sch|Ann)"#).unwrap());
static LABELLED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:SCHEDULE|ANNEXE)\b").unwrap());
static DIV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<div\b[^>]*>|</div\s*>").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<h([234])(?: class="(?:part|pthead|division|subdiv)")?>(.*?)</h[234]>"#)
        .unwrap()
});
static CENTRED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<p class="centred[12]">(.*?)</p>"#).unwrap());
/// The end notes and a part's own table of contents, which no section continues into.
static ASIDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"class="(?:end_note|notehead|efacontents)""#).unwrap());
static NOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<p class="note">(.*?)</p>"#).unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\b[^>]*>").unwrap());
static CELL_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</t[dh]>").unwrap());
static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)</?(?:p|h[1-6]|div|tr|table|tbody|li|ul|ol|hr)\b[^>]*>").unwrap()
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());

/// The fragment's text on one line, its tags dropped, its entities decoded, its whitespace folded.
fn plain(fragment: &str) -> String {
    let bare = TAG.replace_all(fragment, "");
    html_escape::decode_html_entities(&bare)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One line per block, a table row's cells apart.
fn lines(fragment: &str) -> Vec<String> {
    let cut = CELL_END.replace_all(fragment, " | ");
    let cut = BREAK.replace_all(&cut, "\n");
    let cut = BLOCK.replace_all(&cut, "\n");
    cut.lines()
        .map(|line| {
            plain(line)
                .trim_end_matches(" |")
                .trim_end_matches('|')
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// Where the div whose opening tag ends at the fragment's start closes.
fn closing(fragment: &str) -> usize {
    let mut depth = 1usize;
    for m in DIV.find_iter(fragment) {
        match m.as_str().starts_with("</") {
            true => {
                depth -= 1;
                if depth == 0 {
                    return m.start();
                }
            }
            false => depth += 1,
        }
    }
    fragment.len()
}

/// `SCHEDULE A` reads `Schedule A`, `ANNEXE` reads `Annexe`.
fn label_case(label: &str) -> String {
    label
        .split(' ')
        .enumerate()
        .map(|(n, word)| {
            match (
                n,
                word.chars().count() == 1 || word.chars().any(|c| c.is_ascii_digit()),
            ) {
                (_, true) => word.to_string(),
                (0, false) => {
                    let lower = word.to_lowercase();
                    let mut chars = lower.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_uppercase().chain(chars).collect()
                    })
                }
                (_, false) => word.to_lowercase(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn month(name: &str) -> Option<u32> {
    let months = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    months.iter().position(|m| *m == name).map(|i| i as u32 + 1)
}

/// The links an index lists, in its order, each once.
pub fn manitoba_links(index: &str) -> Vec<MbLink> {
    let mut seen = std::collections::HashSet::new();
    LINK.captures_iter(index)
        .filter(|c| seen.insert((c[1].to_string(), c[2].to_string())))
        .map(|c| match &c[1] {
            "ccsm" => MbLink::Statute(c[2].to_string()),
            _ => MbLink::Regulation(c[2].to_string()),
        })
        .collect()
}

struct Column {
    articles: Vec<(String, ConsolidatedArticle)>,
    headings: Vec<String>,
    schedules: usize,
    current: Option<(String, ConsolidatedArticle, Vec<String>, Vec<String>)>,
}

impl Column {
    fn new() -> Self {
        Self {
            articles: Vec::new(),
            headings: Vec::new(),
            schedules: 0,
            current: None,
        }
    }

    fn flush(&mut self) {
        if let Some((code, mut article, lines, notes)) = self.current.take() {
            article.texte = lines.join("\n");
            article.nota = (!notes.is_empty()).then(|| notes.join("\n"));
            self.articles.push((code, article));
        }
    }

    fn open(&mut self, code: String, num: String, title_path: Option<String>) {
        self.flush();
        let article = ConsolidatedArticle {
            num,
            title_path,
            texte: String::new(),
            nota: None,
        };
        self.current = Some((code, article, Vec::new(), Vec::new()));
    }

    fn add(&mut self, html: &str) {
        let Some((_, _, lines_, notes)) = &mut self.current else {
            return;
        };
        notes.extend(NOTE.captures_iter(html).map(|c| plain(&c[1])));
        lines_.extend(lines(&NOTE.replace_all(html, "")));
    }

    /// A schedule's heading opens an article that takes every row after it, up to the next schedule;
    /// a row with neither number nor heading continues the section before it.
    fn row(&mut self, id: Option<&str>, html: &str) {
        if let Some(c) = SCHEDULE
            .captures_iter(html)
            .find(|c| SCHEDULED.is_match(&c[1]) || LABELLED.is_match(&plain(&c[2])))
        {
            self.schedules += 1;
            let mut pieces = BREAK.split(&c[2]).map(plain).filter(|p| !p.is_empty());
            let label = label_case(&pieces.next().unwrap_or_default());
            self.open(format!("sch:{}", self.schedules), label, None);
            let title: Vec<String> = pieces.collect();
            if let Some((_, _, lines_, _)) = &mut self.current {
                lines_.extend((!title.is_empty()).then(|| title.join(" ")));
            }
            let whole = c.get(0).expect("a match");
            self.add(&format!(
                "{}{}",
                &html[..whole.start()],
                &html[whole.end()..]
            ));
            return;
        }
        if self.schedules > 0 {
            self.add(html);
            return;
        }
        let num = id
            .and_then(|id| SECTION.captures(id))
            .map(|c| c[1].to_string());
        if let Some(num) = num {
            if !self.current.as_ref().is_some_and(|(code, ..)| *code == num) {
                let path = (!self.headings.is_empty()).then(|| self.headings.join(" > "));
                self.open(num.clone(), num, path);
            }
            self.add(html);
            return;
        }
        let heading = HEADING
            .captures(html)
            .map(|c| {
                (
                    c[1].parse::<usize>().unwrap_or(2) - 2,
                    c.get(0),
                    c[2].to_string(),
                )
            })
            .or_else(|| {
                CENTRED
                    .captures(html)
                    .map(|c| (2, c.get(0), c[1].to_string()))
            });
        if let Some((depth, Some(whole), inner)) = heading {
            let rest = format!("{}{}", &html[..whole.start()], &html[whole.end()..]);
            if lines(&rest).is_empty() {
                self.flush();
                let text = BREAK
                    .split(&inner.replace("</span>", " </span>"))
                    .map(plain)
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" - ");
                self.headings.truncate(depth);
                self.headings.push(text);
                return;
            }
        }
        if !ASIDE.is_match(html) {
            self.add(html);
        }
    }
}

/// A page's two columns, read alike, each its sections and schedules in page order.
pub fn manitoba_text(page: &str) -> Result<MbText, String> {
    let mut titles = [None, None];
    for c in TITLE.captures_iter(page) {
        let inner = &c[2];
        let cut = CITATION.find(inner).map_or(inner.len(), |m| m.start());
        let name = plain(&inner[..cut])
            .trim_end_matches(',')
            .trim()
            .to_string();
        let citation = plain(&inner[cut..]);
        titles[usize::from(&c[1] == "fr")] = Some((name, citation));
    }
    let [Some((name, citation)), french] = titles else {
        return Err("no English title".to_string());
    };
    let (number, regulation) = match (ACT.captures(&citation), REGULATION.captures(&citation)) {
        (Some(c), _) if citation.contains("C.C.S.M.") => (c[1].to_string(), false),
        (_, Some(c)) => (c[1].to_string(), true),
        _ => return Err(format!("no number in {citation:?}")),
    };
    let start = page
        .find(r#"<div id="mainContent">"#)
        .ok_or("no main content")?;
    let head = plain(&page[..start]);
    let asof = ASOF.captures(&head).and_then(|c| {
        Some(format!(
            "{}-{:02}-{:02}",
            &c[3],
            month(&c[1])?,
            c[2].parse::<u32>().ok()?
        ))
    });
    let end = MAIN_END
        .find(&page[start..])
        .ok_or("no end of the main content")?;
    let body = &page[start..start + end.start()];
    let (mut english, mut french_column) = (Column::new(), Column::new());
    let rows: Vec<_> = ROW.captures_iter(body).collect();
    for (n, row) in rows.iter().enumerate() {
        let whole = row.get(0).expect("a match");
        let end = rows
            .get(n + 1)
            .map_or(body.len(), |next| next.get(0).expect("a match").start());
        let rest = &body[whole.end()..end];
        let (html, between) = rest.split_at(closing(rest));
        let id = row.get(1).map(|m| m.as_str());
        if id == Some("mainTOCdiv") {
            continue;
        }
        let (en, fr) = match FRENCH.find(html) {
            Some(m) => (&html[..m.start()], &html[m.end()..]),
            None => (html, ""),
        };
        english.row(id, en);
        french_column.row(id, fr);
        let between = COMMENT.replace_all(between, "");
        if !SIGNATURE.is_match(&between) {
            english.add(&between);
            french_column.add(&between);
        }
    }
    english.flush();
    french_column.flush();
    let [english, french_articles] = [english, french_column].map(|column| {
        column
            .articles
            .into_iter()
            .filter(|(_, a)| !a.texte.is_empty())
            .collect::<Vec<_>>()
    });
    Ok(MbText {
        number,
        regulation,
        name,
        name_fr: french.map(|(name, _)| name).filter(|n| !n.is_empty()),
        asof,
        english,
        french: french_articles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACT: &str = r##"<html><head><title>C.C.S.M. c. A2</title></head><body>
<p>This is an unofficial version. This version is current as of <b>November 19, 2026</b>. It has been in effect since June 4, 2024.</p>
<div class="regrow"> <div id="title_en" class="regcol-e"> <h1 class="left">The Adoption Act, <span class="nowrap s_9em">C.C.S.M. c. A2</span></h1> </div> <div id="title_fr" class="regcol-f"> <h1 class="left">Loi sur l'adoption, <span class="nowrap s_9em">c. A2 de la C.P.L.M.</span></h1> </div> </div>
<div id="mainContent">
<div class="regrow" id="mainTOCdiv"> <div class="regcol-e"> <details><div class="toc"><p class="hi"><span class="num">1</span><a href="#1">Definitions</a></p></div></details> </div> </div>
<div class="regrow"> <div class="regcol-e"> <p>HER MAJESTY enacts as follows:</p> </div> <div class="regcol-f"> <p>SA MAJESTÉ édicte&nbsp;:</p> </div> </div>
<div class="regrow" id="P1"> <div class="regcol-e"> <h2 class="part">PART 1 <br>INTERPRETATION</h2> </div> <div class="regcol-f"> <h2 class="part">PARTIE 1 <br>DÉFINITIONS</h2> </div> </div>
<div class="regrow" id="1"> <div class="regcol-e"> <h6 class="secheading">Definitions</h6> <p><span class="secnum" title="show/hide bilingual">1(1) &nbsp; </span>In this Act,</p> <p class="def1"><b>"agency"</b> means an <i>adoption</i> agency; <span class="termFr">(«&#8239;agence&#8239;»)</span></p> </div> <div class="regcol-f"> <h6 class="secheading">Définitions</h6> <p><span class="secnum">1(1) &nbsp; </span>Les définitions qui suivent s'appliquent à la présente loi.</p> </div> </div>
<div class="regrow" id="1(2)"> <div class="regcol-e"> <p><span class="secnum">1(2) &nbsp; </span>A child is a person under 18.</p> <p class="note"><a href="../2001/c00901e.php#29">S.M. 2001, c. 9, s. 29</a>.</p> </div> <div class="regcol-f"> <p><span class="secnum">1(2) &nbsp; </span>Un enfant a moins de 18 ans.</p> <p class="note">L.M. 2001, c. 9, art. 29.</p> </div> </div>
<div class="regrow"> <div class="regcol-e"> <p class="ind1"><span class="clause">(c)&nbsp;</span>a ward.</p> </div> <div class="regcol-f"> <p class="ind1"><span class="clause">c)&nbsp;</span>un pupille.</p> </div> </div>
<div class="regrow"> <div class="regcol-e"> <p class="centred1">GENERAL</p> </div> <div class="regcol-f"> <p class="centred1">DISPOSITIONS GÉNÉRALES</p> </div> </div>
<div class="regrow" id="2"> <div class="regcol-e"> <p><span class="secnum">2 &nbsp; </span>[Repealed]</p> <p class="note">S.M. 2017, c. 8, s. 42.</p> </div> <div class="regcol-f"> <p><span class="secnum">2 &nbsp; </span>[Abrogé]</p> <p class="note">L.M. 2017, c. 8, art. 42.</p> </div> </div>
<div class="regrow" id="2.1" id="2"> <div class="regcol-e"> <p><span class="secnum">2.1 &nbsp; </span>Fees are set by the minister.</p> </div> <div class="regcol-f"> <p><span class="secnum">2.1 &nbsp; </span>Le ministre fixe les droits.</p> </div> </div>
<div class="regsign_ef"> <p class="signature"><span class="signDate">January 30, 2008</span><b>Manitoba Turkey Producers:</b></p> </div>
<div class="regrow"> <div class="regcol-e"> <p class="end_note">NOTE: S.M. 1997, c. 47 came into force on March 15, 1999.</p> </div> <div class="regcol-f"> <p class="end_note">NOTE : en vigueur le 15 mars 1999.</p> </div> </div>
<div class="regrow"> <div class="regcol-e"> <hr> <h2 class="sch" id="Sch<br>CONVENTION">SCHEDULE <br>CONVENTION ON ADOPTION</h2> </div> <div class="regcol-f"> <hr> <h2 class="sch">ANNEXE <br>CONVENTION SUR L'ADOPTION</h2> </div> </div>
<div class="regrow" id="1"> <div class="regcol-e"> <p>Article 1</p> <table><tr><td>State</td><td>Date</td></tr></table> </div> <div class="regcol-f"> <p>Article premier</p> </div> </div>
<div class="regrow" id="SchB"> <div class="regcol-e"> <hr /> <h2>SCHEDULE B</h2> <h4>(Section 2)</h4> </div> <div class="regcol-f"> <hr /> <h2 id="AnnB">ANNEXE B</h2> <h4>(article 2)</h4> </div> </div>
<div class="regrow" id="B_1"> <div class="regcol-e"> <p>1 Quotas belong to the Board.</p> </div> <div class="regcol-f"> <p>1 Les contingents appartiennent à l'Office.</p> </div> </div>
</div> <!-- end of regrow --></div> <!-- end of mainContent DIV -->
<!--   </div> end of flex-container -->
</main><footer id="footer"><p>Accessibility</p></footer></body></html>"##;

    #[test]
    fn an_act_reads_each_column_as_its_sections_under_their_headings_then_its_schedule() {
        let text = manitoba_text(ACT).unwrap();
        assert_eq!(text.number, "A2");
        assert!(!text.regulation);
        assert_eq!(text.name, "The Adoption Act");
        assert_eq!(text.name_fr.as_deref(), Some("Loi sur l'adoption"));
        assert_eq!(text.asof.as_deref(), Some("2026-11-19"));
        let codes: Vec<&str> = text.english.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, ["1", "2", "2.1", "sch:1", "sch:2"]);
        let first = &text.english[0].1;
        assert_eq!(first.num, "1");
        assert_eq!(first.title_path.as_deref(), Some("PART 1 - INTERPRETATION"));
        assert_eq!(
            first.texte,
            "Definitions\n1(1) In this Act,\n\"agency\" means an adoption agency; (\u{ab} agence \u{bb})\n1(2) A child is a person under 18.\n(c) a ward."
        );
        assert_eq!(first.nota.as_deref(), Some("S.M. 2001, c. 9, s. 29."));
        assert_eq!(text.english[1].1.texte, "2 [Repealed]");
        assert_eq!(
            text.english[1].1.title_path.as_deref(),
            Some("PART 1 - INTERPRETATION > GENERAL")
        );
        let schedule = &text.english[3].1;
        assert_eq!(schedule.num, "Schedule");
        assert_eq!(
            schedule.texte,
            "CONVENTION ON ADOPTION\nArticle 1\nState | Date"
        );
        let french: Vec<(&str, &str)> = text
            .french
            .iter()
            .map(|(c, a)| (c.as_str(), a.num.as_str()))
            .collect();
        assert_eq!(
            french,
            [
                ("1", "1"),
                ("2", "2"),
                ("2.1", "2.1"),
                ("sch:1", "Annexe"),
                ("sch:2", "Annexe B")
            ]
        );
        assert_eq!(
            text.french[0].1.title_path.as_deref(),
            Some("PARTIE 1 - DÉFINITIONS")
        );
        assert_eq!(
            text.french[0].1.nota.as_deref(),
            Some("L.M. 2001, c. 9, art. 29.")
        );
        assert_eq!(
            text.french[3].1.texte,
            "CONVENTION SUR L'ADOPTION\nArticle premier"
        );
        let second = &text.english[4].1;
        assert_eq!(second.num, "Schedule B");
        assert_eq!(second.texte, "(Section 2)\n1 Quotas belong to the Board.");
        assert_eq!(text.english[2].1.texte, "2.1 Fees are set by the minister.");
    }
}
