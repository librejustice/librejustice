//! Morocco's Bulletin officiel, French edition: an issue's text and the acts it publishes.

use std::sync::LazyLock;

use regex::Regex;

use crate::adala::{dashed, PROMULGATED};
use crate::joradp::{bare, day_of, join, DASH_CUT, DATE, NUMBER, SIGN_TWICE};

/// What an act's heading opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoNature {
    Dahir,
    DecretLoi,
    Decret,
    Arrete,
    Decision,
    Other,
}

impl BoNature {
    pub fn nature(self) -> &'static str {
        match self {
            Self::Dahir => "DAHIR",
            Self::DecretLoi => "DECRET_LOI",
            Self::Decret => "DECRET",
            Self::Arrete => "ARRETE",
            Self::Decision => "DECISION",
            Self::Other => "AUTRE",
        }
    }

    fn of(words: &str) -> Self {
        let w = lj_fold::fold(words).to_uppercase().replace('-', " ");
        match w.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["DAHIR", ..] => Self::Dahir,
            ["DECRET", "LOI", ..] => Self::DecretLoi,
            ["DECRET", ..] => Self::Decret,
            ["ARRETE", ..] => Self::Arrete,
            ["DECISION", ..] => Self::Decision,
            _ => Self::Other,
        }
    }
}

/// One act an issue publishes, as its heading names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoAct {
    pub nature: BoNature,
    /// As printed after `n°`, dashed: `2-26-814`, `1899-26`.
    pub number: Option<String>,
    /// The law a dahir promulgates: organic or not, and its number, `14-16`.
    pub promulgates: Option<(bool, String)>,
    /// The act's Gregorian day, `YYYY-MM-DD`, the one its heading gives after the Hijri one.
    pub day: Option<String>,
    /// The heading, its lines joined.
    pub title: String,
    /// Printed under « TEXTES PARTICULIERS »: an act about one person, one body or one case.
    pub particular: bool,
    /// The act's text, from its heading to the next act; a promulgated law's from its own heading.
    pub text: String,
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(Dahir(?:\s+portant\s+loi)?|DAHIR(?:\s+PORTANT\s+LOI)?|D[ée]cret[\-\s]loi|D[ÉE]CRET[\-\s]LOI|D[ée]cret\s+royal(?:\s+portant\s+loi)?|D[ée]cret|D[ÉE]CRET|Arr[êe]t[ée](?:\s+conjoint|\s+viziriel|\s+r[ée]sidentiel)?|ARR[ÊE]T[ÉE](?:\s+CONJOINT|\s+VIZIRIEL)?|D[ée]cision|D[ÉE]CISION|Circulaire)\b(?:\s+(?:n\s*[°º]|du|de|des|d['\x{2019}]|portant|relati|fixant|modifiant|compl[ée]tant|approuvant|pris|abrogeant|instituant)|$)",
    )
    .expect("regex")
});

/// What opens a dahir's preamble, a decree's or an arrêté's, closing the heading above it.
/// A summary's page after its line, `... 596`, which the OCR of the 1940s gives with three dots.
static PAGED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\.{3}|…)\s*\d{1,4}\b").expect("regex"));

static PREAMBLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:LOUANGE\s+[AÀ]\s+DIEU|Louange\s+[àa]\s+Dieu|\(?\s*Grand\s+Sceau|Que\s+l['\x{2019}]on\s+sache|Vu\s|VU\s|AU\s+NOM\s+D|(?i:l[ae]s?\s+(?:chef|cheffe|premier\s+ministre|ministres?|secr[ée]taire|directeur|directrice|gouverneur|pr[ée]sidente?|haute?|d[ée]l[ée]gu[ée]e?|conseil|commissaire|wali|grand|chancelier|procureur|cour|bureau|comit[ée]|autorit[ée]|assembl[ée]e|commission|agence|office|instance)\b[^.]{0,200}[,:]$))",
    )
    .expect("regex")
});

/// A page's running head: the bulletin's name, its number and day, the page number.
static RUNNING_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\d{1,5}\s+)?BULLETIN\s+OFFICIEL(?:\s+\d{1,5})?$|^\d{1,5}$|^(?:\d{1,5}\s+)?(?:BULLETIN\s+OFFICIEL\s+)?N\s*[°º]\s*\d+(?:\s*-?\s*bis)?\s*[\-\x{2013}\x{2014}][^()]*\(\d{1,2}-\d{1,2}-\d{4}\)(?:\s+BULLETIN\s+OFFICIEL)?(?:\s+\d{1,5})?$")
        .expect("regex")
});

static SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^TEXTES\s+(G[ÉE]N[ÉE]RAUX|PARTICULIERS)$").expect("regex"));

static UNOFFICIAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^AVIS\s+ET\s+COMMUNICATIONS$").expect("regex"));

/// A number's dash the layout spaced, `n°3 - 47-26`.
static SPACED_DASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d)\s+-\s*(\d)").expect("regex"));

/// Where the number a heading gives ends: its day.
static DAY_OPENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s(?:du|en\s+date\s+du)\s+\d").expect("regex"));

/// The heading of the law a dahir promulgates, under the dahir's signature.
static LAW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Loi|LOI)(?:\s+(?:organique|ORGANIQUE))?(?:\s+(?:de\s+finances|DE\s+FINANCES)(?:\s+rectificative|\s+RECTIFICATIVE)?)?\s+n\s*[°º]").expect("regex")
});

/// An article's opening in capitals, or in small capitals the layer spreads, `A RT . 2. -`.
static ARTICLE_CAPS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(\s*)A\s?R\s?T\s?(?:(I\s?C\s?L\s?E)\b|\.)").expect("regex"));

/// An issue's text from its pages, the running heads at each page's top and foot dropped but the cover's.
pub fn bo_text(pages: &[String]) -> String {
    pages
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let lines: Vec<&str> = page.lines().collect();
            let head = |l: &&&str| l.trim().is_empty() || RUNNING_HEAD.is_match(l.trim());
            let start = match i {
                0 => 0,
                _ => lines.iter().take_while(head).count(),
            };
            let end = match i {
                0 => lines.len(),
                _ => lines.len() - lines[start..].iter().rev().take_while(head).count(),
            };
            lines[start..end].join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

struct Head {
    line: usize,
    /// The preamble's first line.
    body: usize,
    title: String,
}

/// The dated heading at `i` its preamble closes within 24 lines, with an object after its day.
fn head(lines: &[&str], i: usize) -> Option<Head> {
    HEADING.captures(lines[i])?;
    let mut title = vec![lines[i]];
    for (j, &l) in lines.iter().enumerate().skip(i + 1).take(24) {
        if PREAMBLE.is_match(l) {
            let title = join(&title);
            if title.contains("....") || title.contains(". . .") || PAGED.is_match(&title) {
                return None;
            }
            let object = DATE
                .captures_iter(&title)
                .find(|c| day_of(&c[1], &c[2], &c[3]).is_some())
                .map(|c| {
                    title[c.get(0).map_or(0, |m| m.end())..].trim_matches([' ', '.', ',', ';', ')'])
                })?;
            if object.is_empty() {
                return None;
            }
            return Some(Head {
                line: i,
                body: j,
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

fn act(words: &str, title: &str, text: String, particular: bool) -> BoAct {
    let title = SPACED_DASH
        .replace_all(
            &DASH_CUT.replace_all(
                &SIGN_TWICE.replace_all(title.trim_end_matches(['.', ' ']), "°"),
                "$1-$2",
            ),
            "$1-$2",
        )
        .into_owned();
    let before_day = DAY_OPENS
        .find(&title)
        .map_or(title.as_str(), |m| &title[..m.start()]);
    BoAct {
        nature: BoNature::of(words),
        number: NUMBER.captures(before_day).map(|c| {
            dashed(
                &c[1]
                    .trim_end_matches(['.', ',', '/', '-', ' '])
                    .replace(char::is_whitespace, ""),
            )
        }),
        promulgates: PROMULGATED
            .captures(&title)
            .map(|c| (c.get(1).is_some(), dashed(&c[2]))),
        day: DATE
            .captures_iter(&title)
            .find_map(|c| day_of(&c[1], &c[2], &c[3])),
        particular,
        text: ARTICLE_CAPS
            .replace_all(&text, |c: &regex::Captures| {
                format!(
                    "{}{}",
                    &c[1],
                    if c.get(2).is_some() {
                        "ARTICLE"
                    } else {
                        "Article"
                    }
                )
            })
            .into_owned(),
        title,
    }
}

/// The acts an issue publishes, each to the next heading, the official part ending at « AVIS ET COMMUNICATIONS ».
pub fn bo_acts(text: &str) -> Vec<BoAct> {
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
            let particular = lines[..h.line]
                .iter()
                .rev()
                .find_map(|l| SECTION.captures(l))
                .is_some_and(|c| c[1].starts_with('P'));
            let from = match PROMULGATED.is_match(&h.title) {
                true => (h.body..next)
                    .find(|&i| LAW.is_match(lines[i]))
                    .unwrap_or(h.line),
                false => h.line,
            };
            let text = lines[from..next.max(h.body)].join("\n");
            act(words, &h.title, text, particular)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_s_running_heads_are_dropped_at_its_top_and_foot_and_the_cover_kept() {
        let pages = [
            "Cent-quinzième année \u{2013} N° 7558 24 joumada I 1448 (5 novembre 2026)\nBULLETIN OFFICIEL".to_string(),
            "1648\nBULLETIN OFFICIEL\nNº 7558 \u{2013} 24 joumada I 1448 (5-11-2026)\n\nTEXTES GENERAUX\nDécret n°2-26-814\n\n1648".to_string(),
            "Nº 7558 \u{2013} 24 joumada I 1448 (5-11-2026) BULLETIN OFFICIEL 1663\nTEXTES PARTICULIERS".to_string(),
        ];
        assert_eq!(
            bo_text(&pages),
            "Cent-quinzième année \u{2013} N° 7558 24 joumada I 1448 (5 novembre 2026)\nBULLETIN OFFICIEL\n\nTEXTES GENERAUX\nDécret n°2-26-814\n\nTEXTES PARTICULIERS"
        );
    }

    #[test]
    fn a_summary_line_its_page_after_three_dots_opens_no_act() {
        let lines = [
            "Arrêté du directeur des eaux et forêts du 3 mai 1945 portant création de réserves de chasse ... 596",
            "PERSONNEL DES ADMINISTRATIONS PUBLIQUES DU PROTECTORAT",
            "LE DIRECTEUR DES EAUX ET FORÊTS,",
        ];
        assert!(head(&lines, 0).is_none());
        assert!(head(&[lines[0].trim_end_matches(" ... 596"), lines[2]], 0).is_some());
    }

    #[test]
    fn an_issue_is_cut_at_each_heading_its_preamble_closes_and_its_summary_opens_none() {
        let text = "\
SOMMAIRE
TEXTES GENERAUX
Décret n°2-26 - 814 du 14 joumada I 1448
(26 octobre 2026) relatif aux attributions du
ministre de l’intérieur...................................... 1648
TEXTES GENERAUX
**Dahir n°1-19-43 du 4 réjeb 1440 (11 mars 2019) portant promulgation de la loi n° 14-16 relative à l’Institution du Médiateur.**

LOUANGE A DIEU SEUL !

Est promulguée et sera publiée au *Bulletin officiel*, à la suite du présent dahir, la loi n° 14-16.

\\*

**Loi n° 14-16**

**relative à l’Institution du Médiateur**

#### Article premier

L’Institution du Médiateur est réorganisée.

Décret n°2-26 - 814 du 14 joumada I 1448 (26 octobre 2026)
relatif aux attributions du ministre de l’intérieur

LA CHEFFE DU GOUVERNEMENT,

Vu la Constitution, notamment son article 93 ;

ARTICLE PREMIER. \u{2013} Les attributions sont exercées.

ART. 2. \u{2013} Le présent décret est publié au Bulletin officiel.

TEXTES PARTICULIERS

Arrêté de la Cheffe du gouvernement n°3 - 47-26 du
11 joumada I 1448 (23 octobre 2026) portant délégation
de signature.

LA CHEFFE DU GOUVERNEMENT,

ARTICLE PREMIER. \u{2013} Délégation est donnée.

AVIS ET COMMUNICATIONS

Décision du directeur n° 12-26 du 2 rabii I 1448 (4 septembre 2026) portant homologation.

LE DIRECTEUR,
";
        let acts = bo_acts(text);
        let heads: Vec<_> = acts
            .iter()
            .map(|a| {
                (
                    a.nature,
                    a.number.as_deref(),
                    a.promulgates.clone(),
                    a.day.as_deref(),
                    a.particular,
                )
            })
            .collect();
        assert_eq!(
            heads,
            [
                (
                    BoNature::Dahir,
                    Some("1-19-43"),
                    Some((false, "14-16".to_string())),
                    Some("2019-03-11"),
                    false
                ),
                (
                    BoNature::Decret,
                    Some("2-26-814"),
                    None,
                    Some("2026-10-26"),
                    false
                ),
                (
                    BoNature::Arrete,
                    Some("3-47-26"),
                    None,
                    Some("2026-10-23"),
                    true
                ),
            ]
        );
        assert!(acts[0].text.starts_with("Loi n° 14-16\n"));
        assert!(acts[1].text.contains("\nArticle 2. \u{2013}"));
        assert_eq!(
            acts[2].title,
            "Arrêté de la Cheffe du gouvernement n°3-47-26 du 11 joumada I 1448 (23 octobre 2026) portant délégation de signature"
        );
    }
}
