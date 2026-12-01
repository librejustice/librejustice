//! A text an instruction names, found among the texts a country's journal
//! holds by the reference each title opens on.

use std::collections::HashMap;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;

use crate::refs::{texts, Nature, TextRef};
use crate::simplify::simplify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolved<'a> {
    One(&'a str),
    Several,
    None,
}

#[derive(Default)]
pub struct Index {
    uids: Vec<String>,
    dates: Vec<Option<Date>>,
    tokens: Vec<Vec<String>>,
    numbers: HashMap<(Nature, Vec<String>), Vec<usize>>,
    /// A number's first group, for a reference naming it with its date alone
    /// (« n° 29503 du 8 novembre 2012 » for « 29503/2012 »).
    firsts: HashMap<(Nature, String), Vec<usize>>,
    by_date: HashMap<(Nature, Date), Vec<usize>>,
    codes: Vec<(String, usize)>,
}

/// A uid that carries the act's nature and number (`SN/LOI-2024-12`), for a title that does not.
static UID_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Z]{2}/([A-Z]+)-(\d+(?:-\d+)+)$").unwrap());
static THOUSANDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d)\.(\d{3})\b").unwrap());

/// A number's tokens, digits without their leading zeros or thousands dots:
/// « 2016-095/PR/MEFCI » and « 2016-95 » share their first two.
fn tokens(number: &str) -> Vec<String> {
    let number = zeros(&THOUSANDS.replace_all(number, "$1$2"));
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut digits = false;
    for c in number.chars().chain([' ']) {
        let same = !cur.is_empty() && c.is_alphanumeric() && c.is_ascii_digit() == digits;
        if same {
            cur.push(c);
            continue;
        }
        if !cur.is_empty() {
            let t = std::mem::take(&mut cur);
            out.push(if digits {
                t.trim_start_matches('0').to_string()
            } else {
                t
            });
        }
        if c.is_alphanumeric() {
            digits = c.is_ascii_digit();
            cur.push(c);
        }
    }
    out
}

/// The letters a scan reads for a digit: O for a zero beside a digit
/// (« 99-O85 »), l for a one opening digits (« 2021-l356 »).
fn zeros(number: &str) -> String {
    let chars: Vec<char> = number.chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    let letter = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|c| c.is_alphabetic())
    };
    chars
        .iter()
        .enumerate()
        .map(|(i, c)| match c {
            'o' | 'O' if digit(i.checked_sub(1)) || digit(Some(i + 1)) => '0',
            'l' | 'I' if digit(Some(i + 1)) && !letter(i.checked_sub(1)) => '1',
            c => *c,
        })
        .collect()
}

/// No digit group of one number contradicts the other's, a legislature's
/// (« 4ème L ») aside: « 1/AN/92 » is not « 1/AN/81 », but may be « 1/AN/92/2ème L ».
fn agree(a: &[String], b: &[String]) -> bool {
    fn plain(t: &[String]) -> Vec<&str> {
        t.iter()
            .enumerate()
            .filter(|(i, x)| {
                x.bytes().all(|c| c.is_ascii_digit())
                    && !t
                        .get(i + 1)
                        .is_some_and(|n| matches!(n.as_str(), "e" | "er" | "ere" | "eme" | "ieme"))
            })
            .map(|(_, x)| x.as_str())
            .collect()
    }
    let same = |x: &str, y: &str| x == y || (x.len() == 2 && y.len() == 4 && y.ends_with(x));
    plain(a)
        .into_iter()
        .zip(plain(b))
        .all(|(x, y)| same(x, y) || same(y, x))
}

fn year_of(token: &str) -> Option<i16> {
    let y: i16 = token.parse().ok()?;
    (token.len() == 4 && (1890..=2030).contains(&y)).then_some(y)
}

/// A journal's reference that is no act number: a date (« 26 mars 1937 »,
/// « 18/01/1973 »), an issue, page and year (« 20-339-1925 »), or « ne 263 ».
pub fn is_pseudo(number: &str) -> bool {
    static MONTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b(?:janvier|fevrier|mars|avril|mai|juin|juillet|aout|septembre|octobre|novembre|decembre)\b").unwrap()
    });
    let joined = THOUSANDS.replace_all(number, "$1$2");
    let groups: Vec<&str> = joined
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    MONTH.is_match(number)
        || number.starts_with("ne ")
        || matches!(groups.as_slice(), [first, _, last] if first.len() <= 2 && last.len() == 4)
}

fn from_uid(uid: &str, title: &str) -> Option<(Nature, String)> {
    let c = UID_NUMBER.captures(uid)?;
    let head = match title.starts_with("loi organique") {
        true => "loi organique",
        false => title.split(' ').next().unwrap_or_default(),
    };
    let nature = Nature::parse(head).or_else(|| Nature::parse(&c[1].to_lowercase()))?;
    Some((nature, c[2].to_string()))
}

impl Index {
    /// `titles` holds each text's uid, title and own date.
    pub fn new<'a>(titles: impl IntoIterator<Item = (&'a str, &'a str, Option<Date>)>) -> Self {
        let mut ix = Index::default();
        for (uid, title, date) in titles {
            let i = ix.uids.len();
            ix.uids.push(uid.to_string());
            ix.dates.push(date);
            ix.tokens.push(Vec::new());
            let simple = simplify(title);
            if let Some(at) = simple.find("portant code ").map(|at| at + "portant ".len()) {
                ix.codes.push((simple[at..].to_string(), i));
            }
            if simple.starts_with("code ") {
                ix.codes.push((simple, i));
                continue;
            }
            let head = match texts(&simple, &[]).into_iter().next() {
                Some((
                    0,
                    TextRef::Act {
                        nature,
                        number,
                        date,
                    },
                )) => Some((nature, number, date)),
                _ => None,
            };
            let (nature, number, named) = match (head, from_uid(uid, &simple)) {
                (Some((nature, Some(n), named)), _) => (nature, Some(n), named),
                (head, Some((nature, n))) => (nature, Some(n), head.and_then(|(_, _, d)| d)),
                (Some(head), None) => head,
                (None, None) => continue,
            };
            if let Some(n) = number.filter(|n| !is_pseudo(n)) {
                let toks = tokens(&n);
                ix.tokens[i] = toks.clone();
                if toks.len() > 2 {
                    ix.numbers
                        .entry((nature.clone(), toks[..2].to_vec()))
                        .or_default()
                        .push(i);
                }
                if toks.len() > 1 {
                    ix.firsts
                        .entry((nature.clone(), toks[0].clone()))
                        .or_default()
                        .push(i);
                }
                ix.numbers
                    .entry((nature.clone(), toks))
                    .or_default()
                    .push(i);
            }
            if let Some(d) = named.or(date) {
                ix.by_date.entry((nature, d)).or_default().push(i);
            }
        }
        for v in ix
            .numbers
            .values_mut()
            .chain(ix.by_date.values_mut())
            .chain(ix.firsts.values_mut())
        {
            v.dedup();
        }
        ix
    }

    /// The texts dated as the reference, else of the year it gives: a
    /// colony's numbering restarts every year.
    fn of_year(&self, hits: Vec<usize>, date: Option<Date>, year: Option<i16>) -> Vec<usize> {
        let exact: Vec<usize> = hits
            .iter()
            .copied()
            .filter(|i| date.is_some() && self.dates[*i] == date)
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        hits.into_iter()
            .filter(|i| self.dates[*i].map(|d| d.year()) == year)
            .collect()
    }

    pub fn resolve(&self, t: &TextRef) -> Resolved<'_> {
        self.resolve_via(t).0
    }

    /// The text found, and how: by a code, by its number, by its first
    /// groups, by its first group and year, by its year among several, by its date.
    pub fn resolve_via(&self, t: &TextRef) -> (Resolved<'_>, &'static str) {
        let mut via = "by its number";
        let found: Vec<usize> = match t {
            TextRef::Code(words) => {
                via = "by a code";
                self.codes
                    .iter()
                    .filter(|(c, _)| c.starts_with(words.as_str()))
                    .map(|(_, i)| *i)
                    .collect()
            }
            TextRef::Act {
                number: Some(n), ..
            } if is_pseudo(n) => Vec::new(),
            TextRef::Act {
                nature,
                number: Some(n),
                date,
            } => {
                let toks = tokens(n);
                let mut hits = self
                    .numbers
                    .get(&(nature.clone(), toks.clone()))
                    .cloned()
                    .unwrap_or_default();
                if hits.is_empty() && toks.len() > 2 {
                    via = "by its first groups";
                    hits = self
                        .numbers
                        .get(&(nature.clone(), toks[..2].to_vec()))
                        .cloned()
                        .unwrap_or_default();
                    hits.retain(|i| {
                        agree(&self.tokens[*i], &toks)
                            || date.is_some_and(|d| self.dates[*i] == Some(d))
                    });
                }
                // « 213/1914 »: a number and its year.
                let year_named = match toks.as_slice() {
                    [n, y] if year_of(n).is_none() => year_of(y),
                    _ => None,
                };
                let year = date.map(|d| d.year()).or(year_named);
                // A number that restarts every year is told apart by the year alone, and the
                // journal may key it with more groups (« 213-218-1914 » for « 213 »).
                if (toks.len() == 1 || year_named.is_some()) && year.is_some() {
                    let grouped = self
                        .firsts
                        .get(&(nature.clone(), toks[0].clone()))
                        .cloned()
                        .unwrap_or_default();
                    let mut all: Vec<usize> = hits.iter().chain(&grouped).copied().collect();
                    all.sort_unstable();
                    all.dedup();
                    let dated = self.of_year(all, *date, year);
                    if dated.iter().any(|i| !hits.contains(i)) {
                        via = "by its first group and year";
                    } else if hits.len() > 1 || dated.is_empty() {
                        via = "by its year among several";
                    }
                    hits = if dated.is_empty() {
                        hits.into_iter()
                            .filter(|i| self.dates[*i].is_none())
                            .collect()
                    } else {
                        dated
                    };
                } else if hits.len() > 1 && year.is_some() {
                    via = "by its year among several";
                    hits = self.of_year(hits, *date, year);
                }
                hits
            }
            TextRef::Act {
                nature,
                number: None,
                date: Some(d),
            } => {
                via = "by its date";
                self.by_date
                    .get(&(nature.clone(), *d))
                    .cloned()
                    .unwrap_or_default()
            }
            TextRef::Act { .. } => Vec::new(),
        };
        let found = match found.as_slice() {
            [i] => Resolved::One(&self.uids[*i]),
            [] => Resolved::None,
            _ => Resolved::Several,
        };
        (found, via)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_finds_the_title_that_opens_on_it() {
        let d = |y, m, day| Date::new(y, m, day).ok();
        let ix = Index::new([
            ("DJ/DECRET-2016-095", "Décret n° 2016-095/PR/MEFCI portant organisation du ministère", d(2016, 4, 3)),
            ("MG/DECRET-2020-1338", "Décret n° 2020-1338 du 15 octobre 2020 portant nomination", d(2020, 10, 15)),
            ("MG/DECRET-2021-1087", "Décret n° 2021-1087 du 13 octobre 2021 portant abrogation du décret n°2020-1338", d(2021, 10, 13)),
            ("DJ/LOI-1926", "Loi du 17 décembre 1926 portant Code disciplinaire et pénal de la Marine Marchande", None),
            ("MG/CODE-TRAVAIL", "Code du travail", None),
            ("DJ/LOI-1-195-1913", "Loi n° 01-195-1913 modifiant l'article 340 du Code civil", d(1913, 5, 2)),
            ("DJ/DECISION-26-MARS-1937", "Décision n° 26 mars 1937", d(1937, 3, 26)),
            ("DJ/ARRETE-18-1-1973", "Arrêté n° 18/01/1973 portant nomination", d(1973, 1, 18)),
            ("MG/ARRETE-31273-2010", "Arrêté n° 31273/2010 du 13 août 2010 portant fixation du cautionnement", d(2010, 8, 13)),
            ("MG/ARRETE-29503-2012", "Arrêté n° 29503/2012 du 8 novembre 2012 fixant les modalités", d(2012, 11, 8)),
            ("MG/LOI-2003-044", "Loi n° 2003-044 du 28 juillet 2004 portant Code du travail maritime", None),
            ("SN/LOI-2024-12", "Loi Organique Modifiant et Complétant la Loi Organique N° 2002-20 du 15 Mai 2002, Modifiée", None),
            ("SN/LOI-94-66", "Loi Abrogeant et Remplaçant l'Article 541 du Code des Obligations Civiles et Commerciales", None),
            ("SN/ARRETE-2025-1575", "Décret Relatif aux Attributions du Ministre de la Famille", None),
            ("DJ/LOI-1-AN-81", "Loi Organique n° 1/AN/81 Conformément à l'article 3 de la loi constitutionnelle", None),
            ("DJ/LOI-1-AN-92-2L", "Loi organique n° 1/AN/92/2ème L du 29 octobre 1992 relative aux élections", d(1992, 10, 29)),
            ("DJ/LOI-100-AN-0-4L", "Loi n° 100/AN/00/4ème L relative aux attributions du Ministère de la Justice", d(2000, 7, 10)),
            ("DJ/LOI-100-AN-84-1ERE-L", "Loi n° 100/AN/84/1ère L portant transfert des attributions", d(1984, 5, 2)),
        ]);
        let act = |s: &str| texts(&simplify(s), &[]).into_iter().next().unwrap().1;
        assert_eq!(
            ix.resolve(&act("du décret n° 2016-95/PR/MEFCI")),
            Resolved::One("DJ/DECRET-2016-095")
        );
        assert_eq!(
            ix.resolve(&act("du décret n° 2016-095")),
            Resolved::One("DJ/DECRET-2016-095")
        );
        assert_eq!(
            ix.resolve(&act("le décret n°2020-1338 du 15 octobre 2020")),
            Resolved::One("MG/DECRET-2020-1338")
        );
        assert_eq!(
            ix.resolve(&act("la loi du 17 décembre 1926")),
            Resolved::One("DJ/LOI-1926")
        );
        assert_eq!(ix.resolve(&act("le décret n° 98-001")), Resolved::None);
        assert_eq!(
            ix.resolve(&act("l'arrêté n° 31.273/2010 du 13 août 2010")),
            Resolved::One("MG/ARRETE-31273-2010")
        );
        assert_eq!(
            ix.resolve(&act("l'arrêté n° 29503 du 8 novembre 2012")),
            Resolved::One("MG/ARRETE-29503-2012")
        );
        assert_eq!(ix.resolve(&act("l'arrêté n° 29503")), Resolved::None);
        for pseudo in [
            "la loi n° 01-195-1913",
            "la décision n° 26 mars 1937",
            "l'arrêté n° 18/01/1973",
        ] {
            assert_eq!(ix.resolve(&act(pseudo)), Resolved::None, "{pseudo}");
        }
        assert_eq!(
            ix.resolve(&TextRef::Code("code du travail maritime".into())),
            Resolved::One("MG/LOI-2003-044")
        );
        for (r, uid) in [
            ("la loi organique n° 2024-12", "SN/LOI-2024-12"),
            ("la loi n° 94-66", "SN/LOI-94-66"),
            ("le décret n° 2025-1575", "SN/ARRETE-2025-1575"),
            ("la loi organique n°1/AN/92", "DJ/LOI-1-AN-92-2L"),
            ("la loi organique n° 1/AN/81", "DJ/LOI-1-AN-81"),
            (
                "la loi n°100/AN/4ème L du 10 juillet 2000",
                "DJ/LOI-100-AN-0-4L",
            ),
            (
                "la loi n° 100/AN/85/1ère L du 2 mai 1984",
                "DJ/LOI-100-AN-84-1ERE-L",
            ),
        ] {
            assert_eq!(ix.resolve(&act(r)), Resolved::One(uid), "{r}");
        }
    }

    #[test]
    fn a_number_told_apart_by_its_year_or_read_through_the_scan() {
        let d = |y, m, day| Date::new(y, m, day).ok();
        let ix = Index::new([
            (
                "DJ/ARRETE-213-218-1914",
                "Arrêté n° 213-218-1914 portant tarif des patentes",
                d(1914, 5, 2),
            ),
            (
                "DJ/ARRETE-213-102-1913",
                "Arrêté n° 213-102-1913 portant nomination",
                d(1913, 3, 1),
            ),
            (
                "DJ/DECISION-66-1907",
                "Décision n° 66 du 4 mai 1907 déléguant M. Bellot",
                d(1907, 5, 4),
            ),
            (
                "DJ/DECISION-66-1908",
                "Décision n° 66 du 3 avril 1908 portant congé",
                d(1908, 4, 3),
            ),
            (
                "MG/DECRET-2019-896",
                "Décret n° 2019-896 du 15 mai 2019 fixant les attributions",
                d(2019, 5, 15),
            ),
            (
                "MG/DECRET-99-085",
                "Décret n° 99-085 du 3 février 1999 portant statut",
                d(1999, 2, 3),
            ),
            (
                "MG/DECRET-2021-1356",
                "Décret n° 2021-1356 du 8 décembre 2021 portant statut",
                d(2021, 12, 8),
            ),
            (
                "MG/ORDONNANCE-60-158",
                "Ordonnance n° 60-158 du 3 octobre 1960 portant statut",
                d(1960, 10, 3),
            ),
            (
                "DJ/ARRETE-107-WP131830",
                "Arrêté n° 107 fixant les soldes des miliciens",
                d(1943, 2, 3),
            ),
            (
                "DJ/ARRETE-107-468-1935",
                "Arrêté n° 107-468-1935 Libérations",
                d(1935, 11, 26),
            ),
        ]);
        let act = |s: &str| texts(&simplify(s), &[]).into_iter().next().unwrap().1;
        for (named, uid) in [
            ("l'arrêté n° 213 du 2 mai 1914", "DJ/ARRETE-213-218-1914"),
            ("l'arrêté n° 213 du 9 juin 1914", "DJ/ARRETE-213-218-1914"),
            ("la décision n° 66, du 4 mai 1907", "DJ/DECISION-66-1907"),
            ("du décret n° 2019- 896", "MG/DECRET-2019-896"),
            ("du décret n° 99-O85", "MG/DECRET-99-085"),
            ("du décret n° 2021-l356", "MG/DECRET-2021-1356"),
            (
                "l'arrêté n° 107 du 26 novembre 1935",
                "DJ/ARRETE-107-468-1935",
            ),
            (
                "l'arrêté n° 107 du 3 février 1943",
                "DJ/ARRETE-107-WP131830",
            ),
        ] {
            assert_eq!(ix.resolve(&act(named)), Resolved::One(uid), "{named}");
        }
        assert_eq!(ix.resolve(&act("l'arrêté n° 213")), Resolved::None);
        assert_eq!(
            ix.resolve(&act("l'arrêté n° 107 du 8 mars 1950")),
            Resolved::None
        );
        assert_eq!(
            ix.resolve(&act("l'ordonnance n° 60-157 du 3 octobre 1960")),
            Resolved::None
        );
        assert_eq!(ix.resolve(&act("la décision n° 66")), Resolved::Several);
    }
}
