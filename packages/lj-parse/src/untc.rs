//! A treaty's French text in the UN Treaty Series, read from the PDF's runs as `pdftohtml -xml` renders them.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

static FONT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<fontspec id="(\d+)" size="(\d+)""#).expect("font pattern"));
static RUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<text top="(-?\d+)" left="-?\d+" width="-?\d+" height="-?\d+" font="(\d+)">(.*?)</text>"#)
        .expect("run pattern")
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("tag pattern"));
/// A page's year, number, series title or treaty mark.
static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:\d{1,4}|.*recueil des trait.*|.*treaty series.*|vol(?:ume|\.)?\s*\d+\s*[,.]\s*[i1l]\s*-\s*\d+)$")
        .expect("furniture pattern")
});
/// A note's call glued to the word it follows, `l'homme2`.
static CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\p{L}{3})\d{1,2}\b").expect("call pattern"));
static WITNESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^en foi de quoi").expect("witness pattern"));
static FIRST_ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^article\s+(?:premier|1er|1|i)\b").expect("first article pattern")
});
static AUTHENTIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)textes?\s+(?:authentiques?|officiels?)\s*:?([^.]*)")
        .expect("authentic pattern")
});
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{L}+(?:['\x{2019}-]\p{L}+)*$").expect("word pattern"));

/// A text run's top, font size and text.
type TextRun = (i32, u32, String);

/// Each page's runs, and the characters each size sets.
fn pages(xml: &str) -> (Vec<Vec<TextRun>>, HashMap<u32, usize>) {
    let sizes: HashMap<&str, u32> = FONT
        .captures_iter(xml)
        .filter_map(|c| Some((c.get(1)?.as_str(), c[2].parse().ok()?)))
        .collect();
    let mut weight: HashMap<u32, usize> = HashMap::new();
    let mut pages = Vec::new();
    for page in xml.split("<page ").skip(1) {
        let mut runs = Vec::new();
        for c in RUN.captures_iter(page) {
            let text = html_escape::decode_html_entities(&TAG.replace_all(&c[3], "")).into_owned();
            let size = sizes.get(&c[2]).copied().unwrap_or(0);
            *weight.entry(size).or_default() += text.trim().len();
            runs.push((c[1].parse().unwrap_or(0), size, text));
        }
        pages.push(runs);
    }
    (pages, weight)
}

/// The French text of a Treaty Series PDF past its registration's cover up to the testimonium following its first article, the runs a few points under the body's, furniture and notes, left out.
pub fn untc_text(xml: &str) -> String {
    let (pages, weight) = pages(xml);
    let body = weight
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map_or(0, |(s, _)| s);
    let cover = usize::from(pages.len() > 1);
    let mut lines: Vec<String> = Vec::new();
    for page in pages.into_iter().skip(cover) {
        let mut last: Option<i32> = None;
        for (top, size, text) in page {
            if size + 2 < body {
                continue;
            }
            match (last, lines.last_mut()) {
                (Some(at), Some(line)) if (at - top).abs() <= 3 => {
                    line.push(' ');
                    line.push_str(&text);
                }
                _ => lines.push(text),
            }
            last = Some(top);
        }
    }
    let lines: Vec<String> = lines
        .into_iter()
        .map(|l| {
            let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
            CALL.replace_all(&l, "$1").into_owned()
        })
        .filter(|l| !l.is_empty() && !FURNITURE.is_match(l))
        .collect();
    let first = lines
        .iter()
        .position(|l| FIRST_ARTICLE.is_match(l))
        .unwrap_or(0);
    let end = lines
        .iter()
        .skip(first)
        .position(|l| WITNESS.is_match(l))
        .map_or(lines.len(), |at| first + at);
    lines[..end].join("\n")
}

/// Whether the cover names French among the treaty's authentic texts.
pub fn untc_french_authentic(xml: &str) -> bool {
    let (pages, _) = pages(xml);
    let all = pages
        .iter()
        .flatten()
        .map(|(_, _, t)| t.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    AUTHENTIC
        .captures(&all)
        .is_some_and(|c| lj_fold::fold(&c[1]).contains("francais"))
}

/// The share of a text's words read clean, letters alone around an apostrophe or a hyphen.
pub fn untc_clean_share(text: &str) -> f64 {
    let words: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| w.chars().any(char::is_alphabetic))
        .collect();
    let clean = words.iter().filter(|w| WORD.is_match(w)).count();
    clean as f64 / words.len().max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal_text_articles;

    fn run(top: u32, font: u32, text: &str) -> String {
        format!(
            r#"<text top="{top}" left="66" width="500" height="17" font="{font}">{text}</text>"#
        )
    }

    #[test]
    fn a_volume_s_page_furniture_notes_and_signatures_are_not_the_treaty_s_text() {
        let fonts = r##"<fontspec id="0" size="13" family="Times" color="#000000"/><fontspec id="2" size="16" family="Times" color="#000000"/><fontspec id="4" size="11" family="Times" color="#000000"/>"##;
        let xml = [
            r#"<page number="1" position="absolute" top="0" left="0" height="1000" width="700">"#.to_string(),
            fonts.to_string(),
            run(50, 2, "MULTILATERAL"),
            run(80, 2, "Textes authentiques : arabe, chinois, anglais, fran&#231;ais, russe"),
            run(96, 2, "et espagnol."),
            r#"</page><page number="2" position="absolute" top="0" left="0" height="1000" width="700">"#.to_string(),
            run(50, 0, "<b>1987</b>"),
            run(50, 0, "<b>United Nations \u{2014} Treaty Series \u{2022} Nations Unies \u{2014} Recueil des Trait&#233;s</b>"),
            run(50, 0, "<b>123</b>"),
            run(180, 2, "Tenant compte de la D&#233;claration universelle des droits de l'homme2"),
            run(200, 2, "Sont convenus de ce qui suit :"),
            run(220, 2, "<i>Article premier. </i>"),
            run(220, 2, "1. Aux fins de la pr&#233;sente Convention, le terme"),
            run(240, 2, "&#171; torture &#187; d&#233;signe tout acte"),
            run(568, 4, "1 Entr&#233;e en vigueur le 26 juin 1987."),
            run(580, 4, "2 Nations Unies, Documents officiels."),
            run(600, 2, "Vol. 1465, 1-24841"),
            r#"</page><page number="3" position="absolute" top="0" left="0" height="1000" width="700">"#.to_string(),
            run(50, 0, "<b>124</b>"),
            run(100, 2, "par lequel une douleur est inflig&#233;e."),
            run(120, 2, "<i>Article 2. </i>"),
            run(120, 2, "Tout Etat partie prend des mesures."),
            run(140, 2, "EN FOI DE QUOI les soussign&#233;s ont sign&#233;."),
            run(160, 2, "Au nom de l'Afghanistan :"),
            "</page>".to_string(),
        ]
        .concat();
        let read: Vec<(String, String)> = journal_text_articles(&untc_text(&xml))
            .into_iter()
            .map(|a| (a.num, a.texte))
            .collect();
        assert_eq!(
            read,
            [
                (
                    "premier".to_string(),
                    "1. Aux fins de la présente Convention, le terme\n« torture » désigne tout acte\npar lequel une douleur est infligée.".to_string()
                ),
                ("2".to_string(), "Tout Etat partie prend des mesures.".to_string()),
            ]
        );
        assert!(untc_french_authentic(&xml));
    }
}
