//! The acts of a recueil the State's publishing tool compiles: each opens on a cover page
//! printing its number on a line of its own, `51-2026-11-19-00002`, and the sommaire before
//! the first cover gives its title. A search hit lands on the act holding its words.

use std::ops::RangeInclusive;
use std::sync::LazyLock;

use lj_textsearch::highlight::Highlight;
use regex::Regex;

use crate::notice_pages::{page_window, PageWindow};

/// An act's number: the département, a region (`R93`) or `IDF`, then the day it was signed
/// and its rank that day; Nord's numbers carry no prefix.
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|[^\w-])((?:(?:\d{2,3}|2[AB]|R\d{2}|IDF)-)?20\d{2}-\d{2}-\d{2}-\d{5})(?:$|[^\w-])",
    )
    .unwrap()
});

/// The page count closing an entry of the sommaire, « (9 pages) ».
static PAGE_COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(\d+\s+pages?\)").unwrap());

/// Characters of a hit's passage around its first matched word.
const PASSAGE_BEFORE: usize = 120;
const PASSAGE_AFTER: usize = 180;

#[derive(Debug, PartialEq)]
pub struct Act {
    pub number: String,
    pub title: Option<String>,
    /// Numbered from 1, its cover first.
    pub pages: RangeInclusive<usize>,
}

/// The acts of a recueil, by their cover pages; none when it prints no cover.
pub fn acts(pages: &[&str]) -> Vec<Act> {
    let covers: Vec<(usize, String)> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, page)| Some((i + 1, cover(page)?)))
        .collect();
    let Some(&(first, _)) = covers.first() else {
        return Vec::new();
    };
    let sommaire = pages[..first - 1]
        .iter()
        .flat_map(|page| page.split_whitespace())
        .collect::<Vec<_>>()
        .join(" ");
    covers
        .iter()
        .enumerate()
        .map(|(k, (start, number))| Act {
            title: entry(&sommaire, number),
            pages: *start..=covers.get(k + 1).map_or(pages.len(), |(next, _)| next - 1),
            number: number.clone(),
        })
        .collect()
}

/// The act a page opens, its number alone on one of its first lines and no other number on it.
fn cover(page: &str) -> Option<String> {
    let mut numbers = NUMBER.captures_iter(page).map(|c| c[1].to_string());
    let number = numbers.next()?;
    if numbers.any(|other| other != number) {
        return None;
    }
    page.lines()
        .take(8)
        .any(|line| {
            line.trim_matches(|c: char| c == '#' || c == '*' || c.is_whitespace()) == number
        })
        .then_some(number)
}

/// The title the sommaire gives `number`: « 51-2026-11-19-00002 - Arrêté … (9 pages) ».
fn entry(sommaire: &str, number: &str) -> Option<String> {
    let at = sommaire.find(&format!("{number} - "))? + number.len() + 3;
    let rest = &sommaire[at..];
    let title = rest[..PAGE_COUNT.find(rest)?.start()].trim();
    (!title.is_empty() && !NUMBER.is_match(title)).then(|| title.to_string())
}

/// The part of a recueil served from page `from`: the act holding it, or the cover and
/// sommaire before the first act, and that act.
pub fn serve<'a>(pages: &[&str], acts: &'a [Act], from: usize) -> (PageWindow, Option<&'a Act>) {
    let act = acts.iter().find(|a| a.pages.contains(&from));
    let unit = match (act, acts.first()) {
        (Some(act), _) => act.pages.clone(),
        (None, Some(first)) => 1..=first.pages.start() - 1,
        (None, None) => 1..=pages.len(),
    };
    (page_window(pages, from, unit), act)
}

/// Where a hit lands in a recueil: the page its words are on.
#[derive(Debug, PartialEq)]
pub struct Landing {
    /// Numbered from 1.
    pub page: usize,
    /// The index in `acts` of the act holding the page.
    pub act: Option<usize>,
    /// The page's words around the first one matched.
    pub passage: String,
}

/// The act holding the most words of `query`, those in its title next, then the most matches,
/// the first on a tie, and its first page holding the most; without acts, or when none holds
/// a word, the first page holding the most.
pub fn land(pages: &[&str], acts: &[Act], query: &Highlight) -> Option<Landing> {
    let marks: Vec<Vec<Vec<std::ops::Range<usize>>>> =
        pages.iter().map(|page| query.term_marks(page)).collect();
    let terms = marks.first()?.len();
    let held = |range: RangeInclusive<usize>| -> Vec<bool> {
        (0..terms)
            .map(|t| range.clone().any(|p| !marks[p - 1][t].is_empty()))
            .collect()
    };
    let count = |held: &[bool]| held.iter().filter(|h| **h).count();
    let mut best: Option<(usize, (usize, usize, usize))> = None;
    for (i, act) in acts.iter().enumerate() {
        let in_title = act.title.as_deref().map_or(0, |t| {
            query.term_marks(t).iter().filter(|m| !m.is_empty()).count()
        });
        let matches = act
            .pages
            .clone()
            .map(|p| marks[p - 1].iter().map(Vec::len).sum::<usize>())
            .sum();
        let score = (count(&held(act.pages.clone())), in_title, matches);
        if score.0 > 0 && best.is_none_or(|(_, top)| score > top) {
            best = Some((i, score));
        }
    }
    let (act, range) = match best {
        Some((i, _)) => (Some(i), acts[i].pages.clone()),
        None => (None, 1..=pages.len()),
    };
    let page = range
        .clone()
        .filter(|&p| count(&held(p..=p)) > 0)
        .max_by_key(|&p| (count(&held(p..=p)), std::cmp::Reverse(p)))?;
    let first = marks[page - 1]
        .iter()
        .filter_map(|m| m.first())
        .map(|m| m.start)
        .min()?;
    Some(Landing {
        page,
        act,
        passage: passage(pages[page - 1], first),
    })
}

/// The words of `page` around the codepoint `at`, on one line.
fn passage(page: &str, at: usize) -> String {
    let chars: Vec<char> = page.chars().collect();
    let mut start = at.saturating_sub(PASSAGE_BEFORE);
    if start > 0 {
        start = chars[start..at]
            .iter()
            .position(|c| c.is_whitespace())
            .map_or(at, |ws| start + ws + 1);
    }
    let mut end = (at + PASSAGE_AFTER).min(chars.len());
    if end < chars.len() {
        end = chars[at..end]
            .iter()
            .rposition(|c| c.is_whitespace())
            .map_or(end, |ws| at + ws);
    }
    chars[start..end]
        .iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recueil() -> Vec<String> {
        vec![
            "MARNE\nRECUEIL DES ACTES\nADMINISTRATIFS\nN°51-2026-241\nPUBLIÉ LE 23 NOVEMBRE 2026".into(),
            "Sommaire\nServices déconcentrés\n51-2026-11-23-00001 - arrêté portant renouvellement de la\ncomposition de la Commission de surendettement (6 pages) Page 3\n51-2026-11-19-00002 - Arrêté préfectoral N°AL-051-454-26-0008 autorisant\nl'abattage d'arbres (9 pages) Page 6\n2".into(),
            "Services déconcentrés\n51-2026-11-23-00001\narrêté portant renouvellement de la composition\n3".into(),
            "# Arrêté préfectoral portant renouvellement\nVu le code de la consommation ;\nVu l'arrêté portant délégation de signature au directeur ;".into(),
            "Article 1 : la commission est renouvelée.".into(),
            "Services déconcentrés\n51-2026-11-19-00002\nArrêté préfectoral N°AL-051-454-26-0008\n6".into(),
            "Direction départementale des territoires\nServices déconcentrés - 51-2026-11-19-00002 - Arrêté préfectoral\nLe préfet autorise l'abattage de deux arbres rue Jean Legros à Reims.".into(),
            "Délégation de signature est donnée au directeur départemental des territoires pour signer la présente autorisation d'abattage.".into(),
        ]
    }

    fn refs(pages: &[String]) -> Vec<&str> {
        pages.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_recueil_is_cut_into_acts_at_their_covers_titled_by_the_sommaire() {
        let pages = recueil();
        let acts = acts(&refs(&pages));
        assert_eq!(
            acts,
            vec![
                Act {
                    number: "51-2026-11-23-00001".into(),
                    title: Some("arrêté portant renouvellement de la composition de la Commission de surendettement".into()),
                    pages: 3..=5,
                },
                Act {
                    number: "51-2026-11-19-00002".into(),
                    title: Some("Arrêté préfectoral N°AL-051-454-26-0008 autorisant l'abattage d'arbres".into()),
                    pages: 6..=8,
                },
            ]
        );
    }

    #[test]
    fn a_recueil_without_covers_has_no_act() {
        let pages = [
            "Arrêté du 3 mars 2026 portant fermeture",
            "Article 1 : la fermeture est prononcée.",
        ];
        assert!(acts(&pages).is_empty());
    }

    #[test]
    fn a_hit_lands_on_the_act_holding_the_most_words_not_the_first_naming_one() {
        let pages = recueil();
        let pages = refs(&pages);
        let acts = acts(&pages);
        let q = Highlight::parse("délégation de signature territoires");
        let landing = land(&pages, &acts, &q).unwrap();
        assert_eq!((landing.page, landing.act), (8, Some(1)));
        assert!(landing
            .passage
            .starts_with("Délégation de signature est donnée"));
    }

    #[test]
    fn a_number_lands_on_its_act_rather_than_on_the_sommaire() {
        let pages = recueil();
        let pages = refs(&pages);
        let acts = acts(&pages);
        let landing = land(&pages, &acts, &Highlight::parse("AL-051-454-26-0008")).unwrap();
        assert_eq!((landing.page, landing.act), (6, Some(1)));
    }

    #[test]
    fn without_acts_a_hit_lands_on_the_first_page_holding_the_most_words() {
        let pages = [
            "Arrêté portant fermeture.",
            "Délégation de signature au sous-préfet.",
            "Signature du préfet.",
        ];
        let landing = land(&pages, &[], &Highlight::parse("délégation signature")).unwrap();
        assert_eq!((landing.page, landing.act), (2, None));
        assert_eq!(
            land(&pages, &[], &Highlight::parse("vidéoprotection")),
            None
        );
    }
}
