//! Algeria's Journal officiel (JORADP): an issue's text, its two columns read in order, and the
//! acts it publishes.

use std::sync::LazyLock;

use regex::Regex;

/// What an act's heading opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoradpNature {
    Loi,
    LoiOrganique,
    Ordonnance,
    DecretLegislatif,
    DecretPresidentiel,
    DecretExecutif,
    Decret,
    Arrete,
    Decision,
    Avis,
    Other,
}

impl JoradpNature {
    pub fn nature(self) -> &'static str {
        match self {
            Self::Loi => "LOI",
            Self::LoiOrganique => "LOI_ORGANIQUE",
            Self::Ordonnance => "ORDONNANCE",
            Self::DecretLegislatif => "DECRET_LEGISLATIF",
            Self::DecretPresidentiel => "DECRET_PRESIDENTIEL",
            Self::DecretExecutif => "DECRET_EXECUTIF",
            Self::Decret => "DECRET",
            Self::Arrete => "ARRETE",
            Self::Decision => "DECISION",
            Self::Avis => "AVIS",
            Self::Other => "AUTRE",
        }
    }

    fn of(words: &str) -> Self {
        let w = lj_fold::fold(words).to_uppercase();
        let w: Vec<&str> = w
            .split_whitespace()
            .map(|t| match t {
                "AVIS" => t,
                _ => t.strip_suffix('S').unwrap_or(t),
            })
            .collect();
        match w.as_slice() {
            ["LOI", "ORGANIQUE", ..] => Self::LoiOrganique,
            ["LOI", ..] => Self::Loi,
            ["ORDONNANCE", ..] => Self::Ordonnance,
            ["DECRET", "LEGISLATIF", ..] => Self::DecretLegislatif,
            ["DECRET", "PRESIDENTIEL", ..] => Self::DecretPresidentiel,
            ["DECRET", "EXECUTIF", ..] => Self::DecretExecutif,
            ["DECRET", ..] => Self::Decret,
            ["ARRETE", ..] => Self::Arrete,
            ["DECISION", ..] => Self::Decision,
            ["AVIS", ..] => Self::Avis,
            _ => Self::Other,
        }
    }
}

/// One act an issue publishes, as its heading names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoradpAct {
    pub nature: JoradpNature,
    /// As printed after `n°`: `84-11`, `01/D.CC/19`; `None` for an arrêté or an individual decree.
    pub number: Option<String>,
    /// The act's Gregorian day, `YYYY-MM-DD`, the one its heading gives after the Hijri one.
    pub day: Option<String>,
    /// The heading, its lines joined, to its closing rule.
    pub title: String,
    /// The act's text, from its heading to the next act or the end of the official part.
    pub text: String,
}

/// The rule of em dashes that closes a heading, or parts two acts around a star.
static RULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\s\-\x{2010}-\x{2015}_*★☆]{3,}$").expect("regex"));

static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(Loi\s+organique|LOI\s+ORGANIQUE|Loi|LOI|Ordonnance|ORDONNANCE|D[ée]crets?\s+l[ée]gislatifs?|D[ée]crets?\s+pr[ée]sidentiels?|D[ée]crets?\s+ex[ée]cutifs?|D[ée]crets?|D[ÉE]CRETS?|Arr[êe]t[ée]s?|ARR[ÊE]T[ÉE]S?|D[ée]cisions?|D[ÉE]CISIONS?|Avis|AVIS|D[ée]lib[ée]rations?|Instruction|R[èe]glement)\b(?:\s+\p{Ll}+)?(?:\s+(?:n\s*[°º]|du|des|de|d['\x{2019}]|portant|relati|fixant|modifiant|compl[ée]tant)|$)",
    )
    .expect("regex")
});

/// What opens an act's preamble or an individual act's text, the line after a heading an OCR wrote
/// without its rule.
static PREAMBLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:Le\s+Pr[ée]sident|Le\s+Chef\s+du\s+Gouvernement|Le\s+Premier\s+ministre|Les?\s+ministres?|Le\s+Gouverneur|L['\x{2019}]Assembl[ée]e|Le\s+Parlement|Le\s+Conseil|Vu\s|Par\s+(?:arr[êe]t[ée]s?|d[ée]crets?|d[ée]cisions?)\b)",
    )
    .expect("regex")
});

/// An article's opening, `Art. 2. \u{2014}`, `Article 1er.\u{2014}`.
static ARTICLE_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:Art\.|Article)\s*\d+(?:er)?\s*\.?\s*[\-\x{2013}\x{2014}]").expect("regex")
});

/// `n° 14-75`, the sign typed twice, `n° ° 02-08`, a number spaced at its separators,
/// `n° 04- 425`, `n° 01 / D.CC / 17`, and a number given a second act, `n° 64-185 bis`.
pub(crate) static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bn\s*(?:[°º]\s*)+([0-9](?:[0-9A-Za-z]|\s*[-/.]\s*)*)(?:\s+(bis|ter)\b)?")
        .expect("regex")
});
pub(crate) static SIGN_TWICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[°º](?:\s*[°º])+").expect("regex"));
pub(crate) static DASH_CUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d)-\s+(\d)").expect("regex"));

pub(crate) static DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,2})\s*(?:er)?\s+(\p{L}+)\s+(\d{4})\b").expect("regex"));

static UNOFFICIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:ANNONCES\s+ET\s+COMMUNICATIONS|ANNONCES|COMMUNICATIONS)$").expect("regex")
});

/// A page's running head: the journal's name, its date lines, the page number.
static RUNNING_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"JOURNAL\s+OFFICIEL\s+DE\s+LA\s+REPUBLIQUE\s+ALGERIENNE|^\d{1,4}$|^(?:\d{1,4}\s+)?\d{1,2}(?:er)?\s+[\p{L} ]+\s+\d{4}(?:\s+\d{1,4})?$")
        .expect("regex")
});

/// A line as its markdown heading or emphasis leaves it.
pub(crate) fn bare(line: &str) -> &str {
    line.trim()
        .trim_start_matches(['#', ' ', '*', '_'])
        .trim_end_matches(['*', '_', ' '])
}

/// An issue's text from its pages read column by column, each page's running head dropped but
/// the cover's, which carries the issue's day.
pub fn joradp_text(pages: &[String]) -> String {
    pages
        .iter()
        .enumerate()
        .map(|(i, page)| match i {
            0 => page.as_str(),
            _ => {
                let mut rest = page.as_str();
                while let Some((line, after)) = rest.split_once('\n') {
                    let line = line.trim();
                    if !line.is_empty() && !RUNNING_HEAD.is_match(line) {
                        break;
                    }
                    rest = after;
                }
                rest
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The issue's Gregorian day its cover prints, `Correspondant au 7 janvier 2025`.
pub fn joradp_masthead_day(text: &str) -> Option<String> {
    static COVER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)correspondant\s+au\s+(\d{1,2})\s*(?:er)?\s+(\p{L}+)\s+(\d{4})")
            .expect("regex")
    });
    let head: String = text.chars().take(4000).collect();
    COVER
        .captures(&head)
        .and_then(|c| day_of(&c[1], &c[2], &c[3]))
        .or_else(|| {
            DATE.captures_iter(&head)
                .find_map(|c| day_of(&c[1], &c[2], &c[3]))
        })
}

pub(crate) fn day_of(d: &str, month: &str, year: &str) -> Option<String> {
    lj_core::dates::parse_date_fr(&format!("{d} {} {year}", month.to_lowercase()))
        .map(|d| d.to_string())
}

/// Lines joined, a word a line break cut, `régle-` then `mentation`, made whole.
pub(crate) fn join(lines: &[&str]) -> String {
    let mut out = String::new();
    for l in lines {
        if out.ends_with('-') && l.starts_with(|c: char| c.is_lowercase()) {
            out.pop();
        } else if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&l.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    out
}

struct Head {
    line: usize,
    /// The line after the heading's rule, else the preamble's.
    body: usize,
    title: String,
}

/// The heading that opens at `i`, closed within 24 lines, a justified line the text layer splits
/// word by word, by its rule or by the preamble; a summary's line, dotted to its page, is none.
fn head(lines: &[&str], i: usize) -> Option<Head> {
    let nature = JoradpNature::of(&HEADING.captures(lines[i])?[1]);
    let ruling = matches!(
        nature,
        JoradpNature::Decision | JoradpNature::Avis | JoradpNature::Other
    );
    let mut title = vec![lines[i]];
    for (j, &l) in lines.iter().enumerate().skip(i + 1).take(24) {
        let rule = RULE.is_match(l);
        if rule || PREAMBLE.is_match(l) {
            let title = join(&title);
            // A table's cell, « Décision du directeur », runs into an article that dates it.
            let before_article = ARTICLE_OPEN.find(&title).map_or(title.len(), |m| m.start());
            let heading = &title[..before_article];
            if title.contains("....") || !DATE.is_match(heading) {
                return None;
            }
            // A table's row names a decree and its day, and stops there; an act goes on to its object.
            let object = DATE
                .captures_iter(heading)
                .find(|c| day_of(&c[1], &c[2], &c[3]).is_some())
                .map(|c| {
                    heading[c.get(0).map_or(0, |m| m.end())..].trim_matches([' ', '.', ',', ';'])
                });
            if !ruling && object == Some("") {
                return None;
            }
            return Some(Head {
                line: i,
                body: if rule { j + 1 } else { j },
                title,
            });
        }
        if HEADING.is_match(l) {
            return None;
        }
        if !l.is_empty() {
            title.push(l);
        }
    }
    None
}

fn act(nature_words: &str, title: &str, text: String) -> JoradpAct {
    let before_day = title.find(" du ").map_or(title, |at| &title[..at]);
    JoradpAct {
        nature: JoradpNature::of(nature_words),
        number: NUMBER.captures(before_day).map(|c| {
            let number = c[1]
                .trim_end_matches(['.', ',', '/', '-', ' '])
                .replace(char::is_whitespace, "");
            match c.get(2) {
                Some(again) => format!("{number} {}", again.as_str()),
                None => number,
            }
        }),
        day: DATE
            .captures_iter(title)
            .find_map(|c| day_of(&c[1], &c[2], &c[3])),
        title: DASH_CUT
            .replace_all(
                &SIGN_TWICE.replace_all(title.trim_end_matches(['.', ' ']), "°"),
                "$1-$2",
            )
            .into_owned(),
        text,
    }
}

/// The act a heading names, as an issue's table of contents keeps it, its text empty.
pub fn joradp_heading(title: &str) -> Option<JoradpAct> {
    let words = HEADING.captures(title)?.get(1)?.as_str();
    Some(act(words, title, String::new()))
}

/// The acts an issue publishes, each from its heading to the next one, the official part ending at
/// « ANNONCES ET COMMUNICATIONS ».
pub fn joradp_acts(text: &str) -> Vec<JoradpAct> {
    let lines: Vec<&str> = text.lines().map(bare).collect();
    let heads: Vec<Head> = (0..lines.len()).filter_map(|i| head(&lines, i)).collect();
    let first = heads.first().map_or(lines.len(), |h| h.line);
    let end = (first..lines.len())
        .find(|&i| UNOFFICIAL.is_match(lines[i]))
        .unwrap_or(lines.len());
    let heads: Vec<&Head> = heads.iter().filter(|h| h.line < end).collect();
    heads
        .iter()
        .enumerate()
        .map(|(k, h)| {
            let next = heads.get(k + 1).map_or(end, |n| n.line);
            let words = HEADING
                .captures(lines[h.line])
                .and_then(|c| c.get(1))
                .map_or("", |m| m.as_str());
            let text = lines[h.line..next.max(h.body)].join("\n");
            act(words, &h.title, text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_s_running_head_is_dropped_and_the_cover_kept() {
        let pages = [
            "N° 10\n\n3 Joumada El Oula 1436\n\nCorrespondant au 22 février 2015".to_string(),
            "112\n\n3 Joumada El Oula 1436\n\nJOURNAL OFFICIEL DE LA REPUBLIQUE ALGERIENNE N° 10\n\n22 février 2015\n\nDécret exécutif n° 15-38 du 11 Rabie Ethani 1436\ncorrespondant au 1er février 2015".to_string(),
        ];
        assert_eq!(
            joradp_text(&pages),
            "N° 10\n\n3 Joumada El Oula 1436\n\nCorrespondant au 22 février 2015\n\nDécret exécutif n° 15-38 du 11 Rabie Ethani 1436\ncorrespondant au 1er février 2015"
        );
    }

    #[test]
    fn an_issue_is_cut_at_each_closed_heading_and_its_summary_opens_none() {
        let text = "\
SOMMAIRE
LOIS
Loi n° 84-11 du 9 Ramadhan 1404 correspondant au 9 juin 1984 portant code de la famille ...... 3
Décret exécutif n° 14-75 du 17 Rabie Ethani 1435 correspondant au 17 février 2014 fixant
les pièces de l'état civil ........................................................ 5

LOIS
Loi n° 84-11 du 9 Ramadhan 1404 correspondant au
9 juin 1984 portant code de la famille.
\u{2014}\u{2014}\u{2014}\u{2014}
L'Assemblée populaire nationale,
Article 1er. \u{2014} Toutes les relations entre les personnes sont régies par la présente loi.
Art. 2. \u{2014} La famille est la cellule de base de la société.
\u{2014}\u{2014}\u{2014}\u{2014}★\u{2014}\u{2014}\u{2014}\u{2014}
## Décret exécutif n° ° 14- 75 du 17 Rabie Ethani 1435 correspondant au 17 février 2014 fixant les pièces
de    l'état civil.
Le Premier ministre,
Vu la Constitution ;
Article 1er. \u{2014} Le présent décret fixe les pièces.
Décision du directeur
Art. 2. \u{2014} Le présent décret sera publié. Fait à Alger, le 17 février 2014.
Décret présidentiel n° 11-312 du 8 Chaoual 1432
correspondant au 6 septembre 2011.
\u{2014}\u{2014}\u{2014}\u{2014}★\u{2014}\u{2014}\u{2014}\u{2014}
Décret présidentiel du 7 Rajab 1446 correspondant au 7 janvier 2025 mettant fin aux fonctions d'un
directeur.
\u{2014}\u{2014}\u{2014}\u{2014}
Par décret présidentiel du 7 Rajab 1446, il est mis fin aux fonctions.
Décision n° 01 / D.CC / 19 du 14 Rabie El Aouel 1441 correspondant au 11 novembre 2019.
\u{2014}\u{2014}\u{2014}\u{2014}
Le Conseil constitutionnel,
ANNONCES ET COMMUNICATIONS
Loi n° 99-99 du 1er janvier 1999 citée dans une annonce.
\u{2014}\u{2014}\u{2014}\u{2014}
";
        let acts = joradp_acts(text);
        let got: Vec<(JoradpNature, Option<&str>, Option<&str>)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_deref(), a.day.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (JoradpNature::Loi, Some("84-11"), Some("1984-06-09")),
                (
                    JoradpNature::DecretExecutif,
                    Some("14-75"),
                    Some("2014-02-17")
                ),
                (JoradpNature::DecretPresidentiel, None, Some("2025-01-07")),
                (
                    JoradpNature::Decision,
                    Some("01/D.CC/19"),
                    Some("2019-11-11")
                ),
            ]
        );
        assert_eq!(
            acts[0].title,
            "Loi n° 84-11 du 9 Ramadhan 1404 correspondant au 9 juin 1984 portant code de la famille"
        );
        assert!(acts[0].text.contains("Art. 2. \u{2014} La famille"));
        assert_eq!(
            acts[1].title,
            "Décret exécutif n° 14-75 du 17 Rabie Ethani 1435 correspondant au 17 février 2014 fixant les pièces de l'état civil"
        );
        assert!(acts[1]
            .text
            .contains("Art. 2. \u{2014} Le présent décret sera publié"));
        assert!(acts[1].text.contains("6 septembre 2011"));
        assert!(!acts[3].text.contains("citée dans une annonce"));
    }

    #[test]
    fn a_scan_read_by_the_ocr_opens_an_individual_act_on_its_par_line_and_a_plural_heading_too() {
        let text = "\
### MINISTERE DES POSTES ET TELECOMMUNICATIONS

Arrêté du 19 janvier 1984 portant création de guichets-annexes.

Par arrêté du 19 janvier 1984, est autorisée la création des trois (3) établissements.

Arrêtés du 19 janvier 1984 portant création d'agences postales.

Par arrêté du 19 janvier 1984, est autorisée la création d'une agence postale.

Décrets présidentiels du 27 Ramadhan 1424 correspondant au 22 novembre 2003 portant
nomination de chefs de daïras.

Par décret présidentiel du 27 Ramadhan 1424, sont nommés chefs de daïras.

Décret n° 64-185 bis du 22 juin 1964 créant un comité de gestion provisoire.

Le Président de la République,
";
        let got: Vec<(JoradpNature, Option<String>, Option<String>)> = joradp_acts(text)
            .into_iter()
            .map(|a| (a.nature, a.number, a.day))
            .collect();
        let day = |d: &str| Some(d.to_string());
        assert_eq!(
            got,
            vec![
                (JoradpNature::Arrete, None, day("1984-01-19")),
                (JoradpNature::Arrete, None, day("1984-01-19")),
                (JoradpNature::DecretPresidentiel, None, day("2003-11-22")),
                (JoradpNature::Decret, day("64-185 bis"), day("1964-06-22")),
            ]
        );
    }

    #[test]
    fn the_cover_gives_the_issue_gregorian_day() {
        let cover = "N° 01  Mardi 7 Rajab 1446  64ème ANNEE  Correspondant au 7 janvier 2025";
        assert_eq!(joradp_masthead_day(cover).as_deref(), Some("2025-01-07"));
    }
}
