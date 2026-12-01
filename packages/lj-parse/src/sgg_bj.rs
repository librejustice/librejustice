//! The laws and ordinances of the documenthèque of Benin's Secrétariat général du Gouvernement.

use std::sync::LazyLock;

use regex::Regex;

use crate::anbenin_constitution;

/// The listing a document is filed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SggBjKind {
    Loi,
    Ordonnance,
}

impl SggBjKind {
    /// The listing's path segment, `/documentheque/<listing>/<page>/`.
    pub fn listing(self) -> &'static str {
        match self {
            Self::Loi => "lois",
            Self::Ordonnance => "ordonnances",
        }
    }
}

/// A document as its listing block describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SggBjDoc {
    pub id: u64,
    pub kind: SggBjKind,
    /// As the listing writes it: `1998-007`, `98-039`, `2009-22-A-`.
    pub number: String,
    /// Its page's and file's path segment, percent-encoded as the listing writes it.
    pub slug: String,
    /// `Loi N° 2009-21 du 02 juil. 2009`.
    pub label: String,
    /// What the act does, `portant régime financier des communes en République du Bénin`.
    pub summary: String,
}

/// The act a document holds, titled as the act prints its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SggBjAct {
    /// `LOI`, `LOI_ORGANIQUE`, `ORDONNANCE`, or `CONSTITUTION` for the law making it.
    pub nature: &'static str,
    /// `98-007`, `2009-22-A`.
    pub number: String,
    pub day: Option<String>,
    /// `Loi n° 98-007 du 15 janvier 1998 portant régime financier des communes …`.
    pub title: String,
}

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"value='doc-(\d+)'").unwrap());
static NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<i class='num[^']*'>([^<]*)</i>").unwrap());
static SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"href='/doc/([^/']+)/'").unwrap());
static LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"class='doc-title[^>]*>([^<]*)</a>").unwrap());
static SUMMARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)class='[^']*\bdoc-desc\b[^>]*>(.*?)</p>").unwrap());
/// `du 02 juil. 2009`, `du 1er août 1990`.
static DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bdu\s+(\d{1,2})(?:er)?\s+(\p{L}+)\.?\s+(\d{4})\b").unwrap());
/// The SGG's own `Loi portant …` before what the title already names.
static NATURE_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:loi\s+organique|loi|ordonnance)\s+(portant\b)").unwrap());

/// A nomination, a designation, or an act that names a person.
static INDIVIDUAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:portant\s+(?:nomination|d[ée]signation)|nommant|monsieur|madame|mme|mlle)\b|\bM\.\s")
        .unwrap()
});

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

fn words(s: &str) -> String {
    html_escape::decode_html_entities(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The documents of a listing page, none past its last page.
pub fn sgg_bj_listing(html: &str, kind: SggBjKind) -> Result<Vec<SggBjDoc>, String> {
    html.split("<aside class='doc")
        .skip(1)
        .map(|block| {
            let field = |re: &Regex, name: &str| {
                re.captures(block)
                    .map(|c| c[1].to_string())
                    .ok_or_else(|| format!("a listing block without its {name}"))
            };
            Ok(SggBjDoc {
                id: field(&ID, "id")?
                    .parse()
                    .map_err(|e| format!("a document id: {e}"))?,
                kind,
                number: words(&field(&NUM, "number")?),
                slug: field(&SLUG, "slug")?,
                label: words(&field(&LABEL, "title")?),
                summary: SUMMARY
                    .captures(block)
                    .map(|c| words(&c[1]))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// A number as the act prints it, a year before 2000 in two digits: `1998-007` is `98-007`.
pub fn sgg_bj_number(number: &str) -> Option<String> {
    let parts: Vec<String> = number
        .split(|c: char| c == '-' || c == '\u{2013}' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(|p| match p.bytes().any(|b| b.is_ascii_digit()) {
            true => p.replace(['O', 'o'], "0"),
            false => p.to_uppercase(),
        })
        .collect();
    let (year, rest) = parts.split_first()?;
    let year = match (year.len(), year.parse::<u16>().ok()?) {
        (4, y) if (1900..2000).contains(&y) => format!("{:02}", y % 100),
        (4, _) | (2, _) => year.clone(),
        _ => return None,
    };
    if rest.is_empty() {
        return None;
    }
    Some(format!("{year}-{}", rest.join("-")))
}

/// The day a label gives the act, `YYYY-MM-DD`.
pub fn sgg_bj_day(label: &str) -> Option<String> {
    let c = DAY.captures(label)?;
    let day = lj_core::dates::parse_date_fr(&format!("{} {} {}", &c[1], &c[2], &c[3]))?;
    (day.year() >= 1900).then(|| day.to_string())
}

fn day_words(day: &str) -> Option<String> {
    let d: jiff::civil::Date = day.parse().ok()?;
    let month = MONTHS[d.month() as usize - 1];
    Some(match d.day() {
        1 => format!("1er {month} {}", d.year()),
        n => format!("{n} {month} {}", d.year()),
    })
}

/// A title that nominates or names a person, `Mettant fin aux fonctions de Monsieur …`.
pub fn sgg_bj_individual(title: &str) -> bool {
    INDIVIDUAL.is_match(title)
}

/// The act a document holds, `None` when its number gives no year.
pub fn sgg_bj_act(doc: &SggBjDoc) -> Option<SggBjAct> {
    let number = sgg_bj_number(&doc.number)?;
    let day = sgg_bj_day(&doc.label);
    let (nature, word) = match doc.kind {
        SggBjKind::Ordonnance => ("ORDONNANCE", "Ordonnance"),
        SggBjKind::Loi if doc.slug.starts_with("loi-organique") => {
            ("LOI_ORGANIQUE", "Loi organique")
        }
        SggBjKind::Loi => ("LOI", "Loi"),
    };
    let summary = NATURE_FIRST.replace(&doc.summary, "$1");
    let summary = match summary.chars().collect::<Vec<_>>()[..] {
        [first, second, ..] if first.is_uppercase() && second.is_lowercase() => first
            .to_lowercase()
            .chain(summary.chars().skip(1))
            .collect(),
        _ => summary.into_owned(),
    };
    let mut title = format!("{word} n° {number}");
    if let Some(words) = day.as_deref().and_then(day_words) {
        title = format!("{title} du {words}");
    }
    if !summary.is_empty() {
        title = format!("{title} {summary}");
    }
    let nature = match anbenin_constitution(&title) {
        Some(_) => "CONSTITUTION",
        None => nature,
    };
    Some(SggBjAct {
        nature,
        number,
        day,
        title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(kind: SggBjKind, number: &str, slug: &str, label: &str, summary: &str) -> SggBjDoc {
        SggBjDoc {
            id: 741,
            kind,
            number: number.to_string(),
            slug: slug.to_string(),
            label: label.to_string(),
            summary: summary.to_string(),
        }
    }

    #[test]
    fn a_listing_block_gives_its_document_and_a_page_past_the_last_none() {
        let html = "<aside class='doc relative alt'>
            <input type='checkbox' value='doc-741' name='doc-741'>
            <i class='cat white padding-5 adapt '>ordon<br>nance</i>
            <i class='num black alt'>2008-02</i>
            <span class='block semibold bottom-15 adapt'>Publié le 18.11.2016</span>
            <a href='/doc/ordonnance-2008-02/' class='doc-title ' data-keywords=\"\">Ordonnance N° 2008-02 du 28 juil. 2016</a>
            <p class='black adapt bottom-15 adapt light text-justify doc-desc ' data-keywords=\"\">Portant autorisation de ratification de l&#039;Accord
de prêt signé à Cotonou</p>
            <a href='/doc/ordonnance-2008-02/download'>";
        assert_eq!(
            sgg_bj_listing(html, SggBjKind::Ordonnance).unwrap(),
            vec![doc(
                SggBjKind::Ordonnance,
                "2008-02",
                "ordonnance-2008-02",
                "Ordonnance N° 2008-02 du 28 juil. 2016",
                "Portant autorisation de ratification de l'Accord de prêt signé à Cotonou",
            )]
        );
        assert_eq!(
            sgg_bj_listing("<title>Lois promulguées</title>", SggBjKind::Loi).unwrap(),
            vec![]
        );
    }

    #[test]
    fn a_number_reads_as_the_act_prints_it() {
        assert_eq!(sgg_bj_number("1998-007").as_deref(), Some("98-007"));
        assert_eq!(sgg_bj_number("1964-2").as_deref(), Some("64-2"));
        assert_eq!(sgg_bj_number("98-039").as_deref(), Some("98-039"));
        assert_eq!(sgg_bj_number("2009-22-A-").as_deref(), Some("2009-22-A"));
        assert_eq!(sgg_bj_number("-2010-03").as_deref(), Some("2010-03"));
        assert_eq!(sgg_bj_number("2005\u{2013}01").as_deref(), Some("2005-01"));
        assert_eq!(sgg_bj_number("2008-O9").as_deref(), Some("2008-09"));
        assert_eq!(sgg_bj_number("8"), None);
    }

    #[test]
    fn an_act_is_titled_by_its_printed_number_and_day() {
        let law = doc(
            SggBjKind::Loi,
            "1998-007",
            "loi-1998-007",
            "Loi N° 1998-007 du 15 janv. 1998",
            "Portant régime financier des communes en République du Bénin.",
        );
        assert_eq!(
            sgg_bj_act(&law),
            Some(SggBjAct {
                nature: "LOI",
                number: "98-007".to_string(),
                day: Some("1998-01-15".to_string()),
                title: "Loi n° 98-007 du 15 janvier 1998 portant régime financier des communes en République du Bénin.".to_string(),
            })
        );
        let ratification = doc(
            SggBjKind::Loi,
            "2009-21",
            "loi-2009-21",
            "Loi N° 2009-21 du 01 juil. 2009",
            "Loi portant autorisation d'adhésion à la Convention",
        );
        assert_eq!(
            sgg_bj_act(&ratification).unwrap().title,
            "Loi n° 2009-21 du 1er juillet 2009 portant autorisation d'adhésion à la Convention"
        );
        let typo = doc(
            SggBjKind::Loi,
            "2024-09",
            "loi-2024-09",
            "Loi N° 2024-09 du 20 févr. 0204",
            "portant code",
        );
        assert_eq!(sgg_bj_act(&typo).unwrap().day, None);
        let constitution = doc(
            SggBjKind::Loi,
            "1990-32",
            "loi-1990-32",
            "Loi N° 1990-32 du 11 déc. 1990",
            "portant Constitution de la République du Bénin",
        );
        assert_eq!(sgg_bj_act(&constitution).unwrap().nature, "CONSTITUTION");
    }

    #[test]
    fn an_act_naming_a_person_is_individual_and_a_rule_on_pensions_is_not() {
        for title in [
            "Ordonnance n° 2010-053 du 3 septembre 2010 PORTANT NOMINATION DE MONSIEUR LAFIA YAROU Séro",
            "Ordonnance n° 96-30 du 31 décembre 1996 mettant fin aux fonctions de Monsieur AGBOMENOU",
            "Ordonnance n° 92-27 du 14 mai 1992 désignant M. AMOUSSOU-KPAKPA Henri pour assurer l'intérim",
        ] {
            assert!(sgg_bj_individual(title), "{title}");
        }
        for title in [
            "Loi n° 2005-24 du 9 août 2005 modifiant la loi n° 86-014 portant code des pensions civiles et militaires de retraite",
            "Loi n° 2024-31 du 2 septembre 2024 relative à la reconnaissance de la nationalité béninoise aux Afro-descendants",
            "Ordonnance n° 74-41 du 23 mai 1974 portant création d'une taxe forfaitaire pour la Promotion Touristique",
        ] {
            assert!(!sgg_bj_individual(title), "{title}");
        }
    }
}
