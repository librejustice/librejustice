//! The acts of a Mémorial issue cut from its pages' text, the French of a bilingual page kept.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

/// An act of the issue: the printed page it opens on, and its title.
pub struct MemorialAct<'a> {
    pub page: u32,
    pub title: &'a str,
}

/// The dots that lead a table of contents' entry to its page.
static LEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\.\s{0,2}){4}").unwrap());
static PAGE_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[-\x{2013}\x{2014}\s(]*(\d{1,4})[-\x{2013}\x{2014}\s.)]*$").unwrap()
});

/// The date and the number the register's title gives an act, which its printed heading often
/// leaves out.
/// The line an act is signed under, such as `Luxembourg, le 4 avril 1887.`
static SIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[*_\s]*\p{Lu}[\p{L}.'\- ]{1,40}, le \d{1,2}(?:er)?\s+\p{L}+\s+\d{4}\.?[*_\s]*$")
        .unwrap()
});

static DATE_AND_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bdu\s+\d{1,2}(?:er)?\s+\p{L}+\s+\d{4}|\bN°\s*[\w./-]+").unwrap()
});

/// The number a Mémorial page prints alone on a line, such as `( 41 )` or `- 41 -`.
pub fn memorial_page_number(line: &str) -> Option<i64> {
    PAGE_NUMBER
        .captures(line.trim())
        .and_then(|c| c[1].parse().ok())
}

const FRENCH: [&str; 26] = [
    "le", "la", "les", "de", "du", "et", "pour", "par", "est", "qui", "que", "une", "au", "aux",
    "sur", "dans", "sont", "il", "elle", "ce", "cette", "ses", "leur", "à", "en", "été",
];
const GERMAN: [&str; 26] = [
    "der", "die", "das", "und", "von", "zu", "mit", "für", "ist", "den", "dem", "ein", "eine",
    "nicht", "auf", "im", "zur", "zum", "werden", "wird", "sich", "vom", "bei", "nach", "durch",
    "sind",
];
/// The share of a title's first words a heading carries.
const MATCHED: f64 = 0.6;
const TITLE_WORDS: usize = 12;
const HEADING_LINES: usize = 6;

struct Line<'a> {
    page: usize,
    text: &'a str,
}

fn words(s: &str) -> Vec<String> {
    lj_fold::fold(s)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// How far the printed page numbers run ahead of the PDF's, else the issue opens on its first act's page.
fn offset(pages: &[Vec<&str>], acts: &[MemorialAct]) -> i64 {
    let mut votes: HashMap<i64, usize> = HashMap::new();
    for (i, lines) in pages.iter().enumerate() {
        let filled: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| !l.trim().is_empty())
            .collect();
        let edges = filled.iter().take(2).chain(filled.iter().rev().take(2));
        let on_page: HashSet<i64> = edges
            .filter_map(|l| memorial_page_number(l))
            .map(|n| n - (i as i64 + 1))
            .collect();
        for o in on_page {
            *votes.entry(o).or_default() += 1;
        }
    }
    votes
        .into_iter()
        .filter(|(_, n)| *n >= 2)
        .max_by_key(|&(o, n)| (n, -o))
        .map(|(o, _)| o)
        .unwrap_or_else(|| i64::from(acts.iter().map(|a| a.page).min().unwrap_or(1)) - 1)
}

/// The lines among the first or last three of three pages or more: the issue's running heads.
fn running_lines<'a>(pages: &[Vec<&'a str>]) -> HashSet<&'a str> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for page in pages {
        let filled: Vec<&str> = page
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        let edges: HashSet<&str> = filled
            .iter()
            .take(3)
            .chain(filled.iter().rev().take(3))
            .copied()
            .collect();
        for line in edges {
            *seen.entry(line).or_default() += 1;
        }
    }
    seen.into_iter()
        .filter(|(_, n)| *n >= 3)
        .map(|(l, _)| l)
        .collect()
}

/// Where the act's heading opens among `lines`, from `from` on and on the pages around its own.
fn heading(lines: &[Line], from: usize, pages: (usize, usize), title: &str) -> Option<usize> {
    let first = words(title).into_iter().next()?;
    let head =
        |title: &str| -> HashSet<String> { words(title).into_iter().take(TITLE_WORDS).collect() };
    let full = head(title);
    let undated = head(&DATE_AND_NUMBER.replace_all(title, " "));
    let mut wanted = vec![(if full.len() < 5 { 1.0 } else { MATCHED }, full)];
    if undated.len() >= 5 {
        wanted.push((MATCHED, undated));
    }
    let mut best: Option<(f64, usize)> = None;
    for (j, line) in lines.iter().enumerate().skip(from) {
        if line.page > pages.1 {
            break;
        }
        if line.page < pages.0
            || !words(line.text)
                .iter()
                .take(4)
                .any(|w| w.starts_with(&first))
        {
            continue;
        }
        let lines_after = &lines[j..(j + HEADING_LINES).min(lines.len())];
        if lines_after.iter().take(3).any(|l| LEADER.is_match(l.text)) {
            continue;
        }
        let window: HashSet<String> = lines_after
            .iter()
            .flat_map(|l| words(l.text))
            .take(TITLE_WORDS * 3)
            .collect();
        let score = wanted
            .iter()
            .map(|(needed, head)| {
                let score =
                    head.iter().filter(|w| window.contains(*w)).count() as f64 / head.len() as f64;
                if score >= *needed {
                    score
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max);
        if score > 0.0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, j));
        }
    }
    best.map(|(_, j)| j)
}

/// Where an act read by the OCR ends: at the first heading after the line it is signed under, past
/// which the issue goes on with notices or the next act's German heading.
fn signed_end(lines: &[Line]) -> usize {
    lines
        .iter()
        .position(|l| SIGNED.is_match(l.text))
        .and_then(|d| {
            lines[d..]
                .iter()
                .position(|l| l.text.trim_start().starts_with('#'))
                .map(|k| d + k)
        })
        .unwrap_or(lines.len())
}

fn german(paragraph: &[&str]) -> Option<bool> {
    let (mut fr, mut de) = (0usize, 0usize);
    for line in paragraph {
        for w in line
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| !w.is_empty())
        {
            let w = w.to_lowercase();
            fr += usize::from(FRENCH.contains(&w.as_str()));
            de += usize::from(GERMAN.contains(&w.as_str()));
        }
    }
    match (fr, de) {
        (fr, de) if de > fr && de >= 2 => Some(true),
        (fr, de) if fr > de => Some(false),
        _ => None,
    }
}

fn flush<'a>(paragraph: &mut Vec<&'a str>, out: &mut Vec<&'a str>, is_german: &mut bool) {
    if let Some(g) = german(paragraph) {
        *is_german = g;
    }
    if !*is_german && !paragraph.is_empty() {
        out.extend(paragraph.iter().copied());
        out.push("");
    }
    paragraph.clear();
}

/// The French paragraphs of `lines`; a paragraph with no telling word follows the one before.
fn french(lines: &[Line]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut is_german = false;
    let mut paragraph: Vec<&str> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 && lines[i - 1].page != line.page {
            flush(&mut paragraph, &mut out, &mut is_german);
        }
        if line.text.trim().is_empty() {
            flush(&mut paragraph, &mut out, &mut is_german);
        } else {
            paragraph.push(line.text);
        }
    }
    flush(&mut paragraph, &mut out, &mut is_german);
    out.join("\n").trim().to_string()
}

/// Each act's French text in the issue's order, from its heading to the next act's, `None` where no heading is found.
pub fn memorial_acts(pages: &[String], acts: &[MemorialAct]) -> Vec<Option<String>> {
    let split: Vec<Vec<&str>> = pages.iter().map(|p| p.lines().collect()).collect();
    let offset = offset(&split, acts);
    let running = running_lines(&split);
    let lines: Vec<Line> = split
        .iter()
        .enumerate()
        .flat_map(|(i, page)| {
            let running = &running;
            page.iter().filter_map(move |text| {
                let number = memorial_page_number(text);
                (number != Some(i as i64 + 1 + offset) && !running.contains(text.trim()))
                    .then_some(Line { page: i + 1, text })
            })
        })
        .collect();
    let mut starts: Vec<Option<usize>> = Vec::with_capacity(acts.len());
    let mut from = 0;
    for act in acts {
        let at = usize::try_from(i64::from(act.page) - offset).unwrap_or(0);
        let found = heading(
            &lines,
            from,
            (at.saturating_sub(1).max(1), at + 1),
            act.title,
        );
        if let Some(j) = found {
            from = j + 1;
        }
        starts.push(found);
    }
    let mut ends = vec![lines.len(); acts.len()];
    let mut next = lines.len();
    for (k, start) in starts.iter().enumerate().rev() {
        ends[k] = next;
        if let Some(j) = start {
            next = *j;
        }
    }
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| start.map(|j| french(&lines[j..j + signed_end(&lines[j..end])])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_act_runs_from_its_heading_to_the_next_one_on_its_printed_page_in_french_alone() {
        let pages = [
            "\u{2014} 41 \u{2014}\n\nGesetz vom 2. März 1872, über die Jagd.\n\nArt. 1. Die Jagd ist verboten und wird bestraft.\n\nLoi du 2 mars 1872, sur la chasse.\n\nArt. 1er. La chasse est interdite pour les étrangers.\nMémorial A \u{2013} N° 9",
            "\u{2014} 42 \u{2014}\n\nArt. 2. Die Strafe ist von zehn Franken.\n\nArt. 2. La peine est de dix francs.\n\nArrêté du 3 mars 1872, portant règlement de la pêche.\n\nArt. 1er. La pêche est ouverte.\nMémorial A \u{2013} N° 9",
            "\u{2014} 43 \u{2014}\n\nArt. 2. Le présent arrêté sera inséré au Mémorial.\nMémorial A \u{2013} N° 9",
        ]
        .map(str::to_string);
        let acts = [
            MemorialAct {
                page: 41,
                title: "Loi du 2 mars 1872 sur la chasse.",
            },
            MemorialAct {
                page: 42,
                title: "Arrêté du 3 mars 1872 portant règlement de la pêche.",
            },
            MemorialAct {
                page: 43,
                title: "Arrêté du 4 mars 1872 concernant les foires.",
            },
        ];
        assert_eq!(
            memorial_acts(&pages, &acts),
            vec![
                Some("Loi du 2 mars 1872, sur la chasse.\n\nArt. 1er. La chasse est interdite pour les étrangers.\n\nArt. 2. La peine est de dix francs.".to_string()),
                Some("Arrêté du 3 mars 1872, portant règlement de la pêche.\n\nArt. 1er. La pêche est ouverte.\n\nArt. 2. Le présent arrêté sera inséré au Mémorial.".to_string()),
                None,
            ]
        );
    }

    #[test]
    fn a_heading_that_leaves_out_the_date_and_number_of_the_registers_title_is_found() {
        let pages = ["( 1 )\n\nARRÊTÉS\nrelatif à l'examen des étalons destinés\nà la monte pendant l'année 1853.\n\nArt. 1er. Il sera procédé à l'examen.".to_string()];
        let acts = [MemorialAct {
            page: 1,
            title: "Arrêté du 28 décembre 1852 N° 3698-619 relatif à l'examen des étalons destinés à la monte pendant l'année 1853.",
        }];
        let cut = memorial_acts(&pages, &acts);
        assert!(cut[0]
            .as_deref()
            .is_some_and(|t| t.starts_with("ARRÊTÉS") && t.ends_with("procédé à l'examen.")));
    }

    #[test]
    fn an_act_ends_at_the_first_heading_past_its_signature_and_keeps_its_annex() {
        let pages = ["( 7 )\n\nArrêté du 4 avril 1887, déterminant le nombre de conseillers.\n\nArt. 1er. Le nombre est fixé au tableau.\n\nLuxembourg, le 4 avril 1887.\n\n*Le Directeur général,*\nH. KIRPACH.\n\n(Suit le tableau.)\n\n| Commune | Conseillers |\n\n# **Bekanntmachung. \u{2014} Zollwesen.**\n\nListe des permis de chasse.".to_string()];
        let acts = [MemorialAct {
            page: 7,
            title: "Arrêté du 4 avril 1887 déterminant le nombre de conseillers.",
        }];
        let cut = memorial_acts(&pages, &acts);
        assert!(cut[0]
            .as_deref()
            .is_some_and(|t| t.ends_with("| Commune | Conseillers |")));
    }
}
