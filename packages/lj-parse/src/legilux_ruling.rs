//! A ruling of Luxembourg's Cour constitutionnelle as the Mémorial publishes it on Legilux, its
//! number written over the year as the court cites it, `205/26`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_core::error::{CoreError, Result};

use crate::entscheidsuche::language;
use crate::justice_lu::LuCourt;

pub const LU_CONSTITUTIONAL_COURT: LuCourt = LuCourt {
    slugs: &[],
    jurisdiction_type: "COUR_CONSTITUTIONNELLE",
    code: "lu_cour_constitutionnelle",
    label: "Cour constitutionnelle (Luxembourg)",
};

/// A ruling as Legilux lists it.
#[derive(Debug, Clone, Copy)]
pub struct LegiluxRuling<'a> {
    /// `acc/2026/07/03/a323`.
    pub key: &'a str,
    /// `2026-07-03`.
    pub day: &'a str,
    pub title: &'a str,
    pub issue: &'a str,
}

#[derive(Debug)]
pub struct LegiluxRulingParsed {
    pub decision: Decision,
    pub source_fields: Value,
}

const RULING_FLOOR: usize = 200;
/// How many lines above its case number a ruling's heading stands, its date and blanks between.
const HEADING_REACH: usize = 6;

/// `Arrêt n° 00205`, `Arrêt N° 01/98`, `n° 117/2015`: the case's number, its zeros dropped.
static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bn[°o]\s*0*(\d{1,4})\b").expect("regex"));

/// The issue's editor and printer, on its last page.
static COLOPHON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:[ée]diteur|imprimeur)\s*:|^\s*(?:Ministère d'Etat, )?Service Central de Législation, 43, boulevard|^\s*Imprimerie de la Cour Victor Buck")
        .expect("regex")
});
/// The court's name the issue prints over the next ruling's heading.
static BANNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[\s*\-\x{2013}\x{2014}]*(?:cour constitutionnelle)?\s*(?:du\b)?\s*(?:grand-duch[ée] de luxembourg)?[\s*\-\x{2013}\x{2014}]*$")
        .expect("regex")
});
/// A table of contents' dotted leader, `. . .` or `.  .  .`.
static LEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.\s+\.\s+\.").expect("regex"));
/// A ruling's heading, `ARRÊT DE LA COUR CONSTITUTIONNELLE` or `Arrêt n° 2/98`.
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*arr[êe]t\s+(?:de la cour constitutionnelle\s*$|n[°o]\.?\s*\d)")
        .expect("regex")
});

/// The number a ruling's title gives, over the two digits of the year it was given in.
fn number(title: &str, day: &str) -> Option<String> {
    let n = NUMBER.captures(title)?.get(1)?.as_str();
    let year = day.get(2..4)?;
    Some(format!("{n}/{year}"))
}

/// The line its Mémorial issue prints a ruling's heading on, `Arrêt n° 2 / 98`, `Arrêt no 18/03`,
/// else the court's name over `Dans l'affaire n° 00117 du registre`, the table of contents left out.
pub fn memorial_ruling_heading<'a>(issue_text: &'a str, title: &str, day: &str) -> Option<&'a str> {
    let number = number(title, day)?;
    let (n, year) = number.split_once('/')?;
    let numbered = Regex::new(&format!(
        r"(?i)^\s*arr[êe]t\s+n[°o]\.?\s*0*{n}\s*/\s*(?:\d\d)?{year}\b"
    ))
    .ok()?;
    let case = Regex::new(&format!(r"(?i)\baffaire\s+n[°o]\.?\s*0*{n}\b")).ok()?;
    let lines: Vec<&str> = issue_text.lines().collect();
    let heading = |i: usize| HEADING.is_match(lines[i]) && !LEADER.is_match(lines[i]);
    let found = (0..lines.len())
        .find(|&i| numbered.is_match(lines[i]) && !LEADER.is_match(lines[i]))
        .or_else(|| {
            let at = lines.iter().position(|l| case.is_match(l))?;
            (at.saturating_sub(HEADING_REACH)..at)
                .rev()
                .find(|&i| heading(i))
        })?;
    Some(lines[found].trim())
}

/// A ruling cut from its issue without the issue's colophon, the court's name the issue prints over
/// the next ruling, nor a rectifying ruling printed after it.
pub fn memorial_ruling_text(cut: &str) -> String {
    let mut lines: Vec<&str> = cut.lines().filter(|l| !COLOPHON.is_match(l)).collect();
    let mut headings = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| HEADING.is_match(l) && !LEADER.is_match(l))
        .map(|(i, _)| i);
    if let (Some(_), Some(next)) = (headings.next(), headings.next()) {
        lines.truncate(next);
    }
    while lines.last().is_some_and(|l| BANNER.is_match(l)) {
        lines.pop();
    }
    lines.join("\n")
}

fn decision_of(source_uid: String, number: String, day: String, text: String) -> Decision {
    let court = &LU_CONSTITUTIONAL_COURT;
    Decision {
        member_name: source_uid
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string(),
        source_uid,
        ecli: None,
        jurisdiction_source_code: Some(court.code.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(court.label.to_string()),
        jurisdiction_type: Some(court.jurisdiction_type.to_string()),
        jurisdiction_location: None,
        numero_dossier: Some(number.clone()),
        numero_dossiers: Some(vec![number]),
        numero_role: None,
        date_lecture: Some(day),
        date_audience: None,
        date_mise_jour: None,
        formation: None,
        type_decision: None,
        type_recours: None,
        solution: None,
        publication_codes: Vec::new(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: text.clone(),
        texte_integral_clean: text,
        sections: Vec::new(),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

/// Parses a ruling's text, one block a line: its Akoma Ntoso file's, or the part of its issue's
/// PDF it fills, `from_issue`.
pub fn parse_legilux_ruling(
    ruling: &LegiluxRuling<'_>,
    text: &str,
    from_issue: bool,
) -> Result<LegiluxRulingParsed> {
    let fail = |why: &str| CoreError::Xml(format!("legilux {}: {why}", ruling.key));
    if text.chars().filter(|c| !c.is_whitespace()).count() < RULING_FLOOR {
        return Err(fail("no ruling text"));
    }
    let number = number(ruling.title, ruling.day).ok_or_else(|| fail("no number in its title"))?;
    let source_uid = format!("legilux/{}", ruling.key);
    let source_fields = json!({
        "eli": format!("http://data.legilux.public.lu/eli/etat/leg/{}/jo", ruling.key),
        "title": ruling.title,
        "issue": ruling.issue,
        "from_issue": from_issue,
        "court": LU_CONSTITUTIONAL_COURT.code,
        "date": ruling.day,
        "number": number,
        "source_url": format!("https://legilux.public.lu/eli/etat/leg/{}/jo", ruling.key),
        "lang": language(text),
    });
    Ok(LegiluxRulingParsed {
        decision: decision_of(source_uid, number, ruling.day.to_string(), text.to_string()),
        source_fields,
    })
}

/// Branch of [`Decision::from_source_fields`] for `legilux/`, on what the parse stored.
pub(crate) fn from_source_fields_legilux(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let field = |k: &str| {
        source_fields
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("source_fields legilux without {k} ({source_uid})"))
    };
    decision_of(
        source_uid.to_string(),
        field("number").to_string(),
        field("date").to_string(),
        full_text.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ruling_is_numbered_over_the_year_it_was_given_in() {
        for (title, day, n) in [
            ("Arrêt de la Cour constitutionnelle - Arrêt n° 00205 du 3 juillet 2026.", "2026-07-03", "205/26"),
            ("Arrêt N° 01/98 de la Cour Constitutionnelle du 6 mars 1998 du Grand-Duché de Luxembourg", "1998-03-06", "1/98"),
            ("Arrêt de la Cour Constitutionnelle n° 73/12 du 7 décembre 2012.", "2012-12-07", "73/12"),
            ("Arrêt n° 117/2015 du 28 novembre 2015.", "2015-03-20", "117/15"),
            ("Arrêt de la Cour constitutionnelle - Arrêt n° 119 du 16 juin 2017.", "2017-06-16", "119/17"),
            ("Arrêt rectificatif de la Cour constitutionnelle - Arrêt n° 00192 du 5 mars 2024.", "2024-03-05", "192/24"),
        ] {
            assert_eq!(number(title, day).as_deref(), Some(n), "{title}");
        }
    }

    #[test]
    fn a_ruling_heading_is_the_one_printed_past_the_table_of_contents() {
        let issue = "Sommaire\n\nCOUR CONSTITUTIONNELLE\n\nArrêt du 13 novembre 1998 de la Cour Constitutionnelle du Grand-Duché de\nLuxembourg . . . . . . . . . . page 2500\n\n\x0c2500\nCOUR CONSTITUTIONNELLE DU GRAND-DUCHE DE LUXEMBOURG\nArrêt n° 2 / 98\ndu 13 novembre 1998\nNuméro 0002 du registre.";
        let title = "Arrêt N° 02/98 du 13 novembre 1998 de la Cour Constitutionnelle du Grand-Duché de Luxembourg";
        assert_eq!(
            memorial_ruling_heading(issue, title, "1998-11-13"),
            Some("Arrêt n° 2 / 98")
        );
        let issue = "Sommaire\n\nARRÊT DE LA COUR CONSTITUTIONNELLE\n\nArrêt n° 117/15 du 20 mars 2015 .  .  .  .  .  .  .  .  .\n\npage 1098\n\n\x0c1098\nLUXEMBOURG\n\nArrêt de la Cour constitutionnelle\n\n20 mars 2015\n\nDans l’affaire n° 00117 du registre ayant pour objet une demande de décision préjudicielle";
        let title = "Arrêt n° 117/2015 du 28 novembre 2015.";
        assert_eq!(
            memorial_ruling_heading(issue, title, "2015-03-20"),
            Some("Arrêt de la Cour constitutionnelle")
        );
    }

    #[test]
    fn a_ruling_cut_from_its_issue_ends_at_its_signatures() {
        let cut = "ARRÊT DE LA COUR CONSTITUTIONNELLE\n6 juin 2008\nPar ces motifs:\nLe vice-président,\nGeorges Ravarani\nLe greffier désigné,\nMarie-Paule Kurt\nARRÊT DE LA COUR CONSTITUTIONNELLE\n4 juillet 2008\nVu la requête en rectification de cet arrêt présentée par Maître Patrick KINSCH au nom de Danièle GRETHEN;\nLily Wampach";
        assert!(memorial_ruling_text(cut).ends_with("Le greffier désigné,\nMarie-Paule Kurt"));
        let cut = "Arrêt n° 2 / 98\ndu 13 novembre 1998\nLe Greffier\nA. Pettinger\nEditeur:\nImprimeur:\nMinistère d'Etat, Service Central de Législation, 43, boulevard F.-D. Roosevelt, L-2450 Luxembourg.\nImprimerie de la Cour Victor Buck, s.à r.l., Luxembourg";
        assert!(memorial_ruling_text(cut).ends_with("Le Greffier\nA. Pettinger"));
        let cut =
            "Arrêt n° 34/06 du 12 mai 2006\nLe greffier,\nLily Wampach\nCOUR CONSTITUTIONNELLE\nDU";
        assert!(memorial_ruling_text(cut).ends_with("Le greffier,\nLily Wampach"));
    }
}
