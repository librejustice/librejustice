//! Togo's Journal officiel as jo.gouv.tg's API serves it: each issue with the acts its index
//! names and the text its OCR read, cut into acts at their headings.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::jors::{jors_acts, JorsAct, JorsNature};

/// An act the site's index names in an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoTgListed {
    pub id: u64,
    /// `None` for a type of publication that is no act: an avis, a communiqué.
    pub nature: Option<JorsNature>,
    /// As the index types it: `79-7`, `2026-173/PC`, `14/INT/SG/DSTCL`.
    pub number: String,
    /// Its title without its number, `Ordonnance autorisant la ratification de…`.
    pub name: String,
    /// The day it is signed on, `YYYY-MM-DD`.
    pub signed: Option<String>,
    pub page: Option<u32>,
    /// The issuer and the issuing body the index names, `Président de la République /
    /// Assemblée nationale`.
    pub issuer: String,
}

/// An issue as the API lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoTgIssue {
    pub id: u64,
    /// As the masthead prints it, `7`, `72 BIS`.
    pub number: String,
    pub day: String,
    /// `ordinaire`, `special` or `supplement`.
    pub kind: String,
    pub name: String,
    /// The acts the index names, which a listing page gives ten at most of.
    pub act_count: usize,
    pub acts: Vec<JoTgListed>,
    /// The text the site's OCR read, `None` while the site has not read the issue.
    pub text: Option<String>,
    /// The site keeps the issue and its file behind a password.
    pub private: bool,
}

impl JoTgIssue {
    /// The listing page gave every act the index names.
    pub fn acts_complete(&self) -> bool {
        self.acts.len() >= self.act_count
    }

    pub fn year(&self) -> i32 {
        self.day.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0)
    }
}

/// One page of the issues' listing and the listing's total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoTgListing {
    pub total: usize,
    pub issues: Vec<JoTgIssue>,
}

fn nature(code: &str, name: &str) -> Option<JorsNature> {
    let folded = lj_fold::fold(name).to_lowercase();
    match code {
        "loi" if folded.starts_with("loi organique") => Some(JorsNature::LoiOrganique),
        "loi" if folded.starts_with("loi constitutionnelle") => {
            Some(JorsNature::LoiConstitutionnelle)
        }
        "loi" => Some(JorsNature::Loi),
        "ordonnance" => Some(JorsNature::Ordonnance),
        "decret" => Some(JorsNature::Decret),
        "arrete" => Some(JorsNature::Arrete),
        "decision" => Some(JorsNature::Decision),
        _ => None,
    }
}

fn string(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn day(v: &Value, k: &str) -> Option<String> {
    Some(string(v, k)).filter(|d| d.len() == 10)
}

fn listed(v: &Value) -> Result<JoTgListed, String> {
    let name = string(v, "name");
    let code = v
        .get("type_publication_code")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| lj_fold::fold(&string(v, "type_publication_name")).to_lowercase());
    Ok(JoTgListed {
        id: v
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("a publication without id")?,
        nature: nature(&code, &name),
        number: string(v, "numero"),
        name,
        signed: day(v, "date_signature"),
        page: v
            .get("page_debut")
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok())
            .filter(|p| *p > 0),
        issuer: [string(v, "emetteur_name"), string(v, "entite_emettrice")]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" / "),
    })
}

/// A `<sup>` the OCR prints around `er`, or a `<br/>` it breaks a line with.
static INLINE_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?sup>|<(br)\s*/?>").expect("regex"));

/// The site's OCR text, its `<pre>` wrapper dropped, its entities decoded and its inline tags
/// dropped.
fn text(raw: &str) -> Option<String> {
    let inner = raw
        .trim()
        .strip_prefix("<pre")
        .and_then(|r| r.split_once('>'))
        .map_or(raw, |(_, r)| r);
    let inner = inner.trim_end().strip_suffix("</pre>").unwrap_or(inner);
    let text = html_escape::decode_html_entities(inner);
    let text = INLINE_TAG.replace_all(&text, |c: &regex::Captures| match c.get(1) {
        Some(_) => " ",
        None => "",
    });
    (text.chars().filter(|c| c.is_alphanumeric()).count() >= 500).then(|| text.into_owned())
}

/// A file the site has not read is listed under its year and a reference, `1968 (Ref 13291)`,
/// or a number without its suffix, its number whole in its name, `JO 1968-388`, `JO 2009-038ter`.
static FILE_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^JO\s+\d{4}-0*(\d+)\s*(bis|ter|quater|quarto)?\s*$").expect("regex")
});

fn number(v: &Value) -> String {
    let numero = string(v, "numero");
    match FILE_NUMBER.captures(&string(v, "name")) {
        Some(c) => match c.get(2) {
            Some(suffix) => format!("{} {}", &c[1], suffix.as_str().to_uppercase()),
            None => c[1].to_string(),
        },
        None => numero,
    }
}

static MASTHEAD_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})\s*(?:er)?\s+(janvier|f[ée]vrier|mars|avril|mai|juin|juillet|ao[uû]t|septembre|octobre|novembre|d[ée]cembre)\s+(\d{4})\b")
        .expect("regex")
});

/// The day an issue's masthead prints, the first day of its year in its first 3,000 characters:
/// the site lists the files it has not read on the 1st of January.
pub fn jo_tg_masthead_day(text: &str, year: i32) -> Option<String> {
    let head: String = text.chars().take(3000).collect();
    MASTHEAD_DAY
        .captures_iter(&head)
        .filter(|c| c[3].parse::<i32>().ok() == Some(year))
        .find_map(|c| {
            lj_core::dates::parse_date_fr(&format!("{} {} {}", &c[1], c[2].to_lowercase(), &c[3]))
        })
        .map(|d| d.to_string())
}

fn issue(v: &Value) -> Result<JoTgIssue, String> {
    let acts = v
        .get("publications")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(listed).collect::<Result<Vec<_>, _>>())
        .transpose()?
        .unwrap_or_default();
    Ok(JoTgIssue {
        id: v
            .get("id")
            .and_then(Value::as_u64)
            .ok_or("an issue without id")?,
        number: number(v),
        day: day(v, "date_publication").ok_or("an issue without its day")?,
        kind: string(v, "type_journal"),
        name: string(v, "name"),
        act_count: v
            .get("publication_count")
            .and_then(Value::as_u64)
            .map_or(acts.len(), |n| n as usize),
        acts,
        text: v
            .get("texte_extrait")
            .and_then(Value::as_str)
            .and_then(text),
        private: v.get("is_private").and_then(Value::as_bool) == Some(true),
    })
}

/// A page of `/api/journal-officiel/journals`.
pub fn jo_tg_listing(json: &str) -> Result<JoTgListing, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let r = v.get("result").ok_or("no result")?;
    Ok(JoTgListing {
        total: r.get("total").and_then(Value::as_u64).unwrap_or(0) as usize,
        issues: r
            .get("data")
            .and_then(Value::as_array)
            .ok_or("no data")?
            .iter()
            .map(issue)
            .collect::<Result<_, _>>()?,
    })
}

/// `/api/journal-officiel/journals/<id>`: the issue with every act its index names.
pub fn jo_tg_issue(json: &str) -> Result<JoTgIssue, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    issue(v.get("result").ok_or("no result")?)
}

/// The natures a number is told apart within.
fn class(n: JorsNature) -> u8 {
    match n {
        JorsNature::Loi | JorsNature::LoiOrganique | JorsNature::LoiConstitutionnelle => 0,
        JorsNature::Ordonnance => 1,
        JorsNature::Decret => 2,
        JorsNature::Arrete => 3,
        JorsNature::Decision => 4,
    }
}

/// What an index number and a printed one are matched by: their leading figures, without
/// leading zeros, and the first word after them when one figure leads, `15-PR` against
/// `15/INT/SG/DSTCL`.
fn lead(number: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in number
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        if t.chars().all(|c| c.is_ascii_digit()) {
            out.push(match t.trim_start_matches('0') {
                "" => "0".to_string(),
                t => t.to_string(),
            });
            continue;
        }
        if out.len() == 1 {
            out.push(lj_fold::fold(t).to_uppercase());
        }
        break;
    }
    out
}

/// A dash between two figures of a number, `2011 – 032`.
static DASHED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d)\s*[\x{2013}\x{2014}]\s*(\d)").expect("regex"));

/// A heading's day in figures, `du 2-8-71`, `DU 30/12/11`, `du 24 / 12 / 2024`.
static FIGURED_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+(du)\s+(\d{1,2})\s*[-/.]\s*(\d{1,2})\s*[-/.]\s*(\d{4}|\d{2})\b")
        .expect("regex")
});

/// A number its title follows after a dash, `96-009/PR`, a dash, `Portant programme`.
static DASH_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d[0-9A-Za-z/.-]*)\s+[\x{2013}\x{2014}-]\s+(\p{L})").expect("regex")
});

/// A number closed by a slash before its day, `97-11 / du 9 juillet 1997`.
static SLASH_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\d)\s*/\s+(du)\b").expect("regex"));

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

/// The text as the heading cut reads it: a number's dashes made hyphens, and a heading's day in
/// figures written out, a two-figure year taken in the century that puts it at or before the
/// issue's.
fn headings_spelled(text: &str, issue_year: i32) -> String {
    let text = DASHED.replace_all(text, "$1-$2");
    let lines: Vec<&str> = text.lines().collect();
    let mut joined: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let next = (i + 1..lines.len()).find(|&j| !lines[j].trim().is_empty());
        match next {
            Some(j)
                if opens(line)
                    && ENDS_AT_NUMBER.is_match(line)
                    && lines[j].starts_with(char::is_lowercase) =>
            {
                joined.push(format!("{} {}", line.trim_end(), lines[j].trim()));
                i = j + 1;
            }
            _ => {
                joined.push(line.to_string());
                i += 1;
            }
        }
    }
    joined
        .iter()
        .map(|line| {
            if !opens(line) {
                return line.to_string();
            }
            let line = SLASH_DAY.replace(line, "$1 $2");
            let line = DASH_TITLE.replace(&line, "$1 $2");
            FIGURED_DAY
                .replace(&line, |c: &regex::Captures| {
                    let (d, m) = (c[2].parse::<u32>(), c[3].parse::<usize>());
                    let year = match c[4].len() {
                        2 => {
                            let y = c[4].parse::<i32>().unwrap_or(0) + issue_year / 100 * 100;
                            if y > issue_year {
                                y - 100
                            } else {
                                y
                            }
                        }
                        _ => c[4].parse::<i32>().unwrap_or(0),
                    };
                    match (d, m) {
                        (Ok(d @ 1..=31), Ok(m @ 1..=12)) => {
                            format!(" {} {d} {} {year}", &c[1], MONTHS[m - 1])
                        }
                        _ => c[0].to_string(),
                    }
                })
                .into_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A heading line that ends at its number, `LOI N° 2016-009`, its title on the next line.
static ENDS_AT_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bn\s*[°º]\s*\d[0-9A-Za-z/.-]*[\s*_]*$").expect("regex"));

fn opens(line: &str) -> bool {
    line.trim_start_matches(['#', ' ', '*', '_'])
        .split_whitespace()
        .next()
        .is_some_and(nature_word)
}

fn nature_word(w: &str) -> bool {
    matches!(
        lj_fold::fold(w).to_uppercase().as_str(),
        "LOI" | "ORDONNANCE" | "DECRET" | "ARRETE" | "DECISION"
    )
}

/// An act of an issue: as cut from its text, and as the index names it when it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoTgAct {
    pub act: JorsAct,
    pub listed: Option<JoTgListed>,
    /// Its heading was found in the issue's text.
    pub cut: bool,
}

/// The issue's acts: each heading [`jors_acts`] finds in its text, matched to the act the index
/// names by nature and number, whose number, day and title it takes; then each act the index names
/// whose heading was not found, without its text.
pub fn jo_tg_acts(text: Option<&str>, issue_year: i32, listed: &[JoTgListed]) -> Vec<JoTgAct> {
    let cut: Vec<JorsAct> = text
        .map(|t| jors_acts(&headings_spelled(t, issue_year)))
        .unwrap_or_default();
    let mut left: Vec<&JoTgListed> = listed.iter().filter(|l| l.nature.is_some()).collect();
    let mut matched: Vec<Option<JoTgListed>> = vec![None; cut.len()];
    for loose in [false, true] {
        for (act, slot) in cut.iter().zip(matched.iter_mut()) {
            if slot.is_some() {
                continue;
            }
            let found = left.iter().position(|l| {
                l.nature.is_some_and(|n| class(n) == class(act.nature))
                    && fits(&l.number, &act.number, l.signed.as_deref(), loose)
            });
            *slot = found.map(|k| left.remove(k).clone());
        }
    }
    let mut out: Vec<JoTgAct> = cut
        .into_iter()
        .zip(matched)
        .map(|(mut act, listed)| {
            if let Some(l) = &listed {
                if lead(&l.number).len() >= lead(&act.number).len() {
                    act.number = l.number.clone();
                }
                act.day = l.signed.clone().or(act.day);
                act.title = titled(&act.title, &l.name);
            }
            JoTgAct {
                act,
                listed,
                cut: true,
            }
        })
        .collect();
    for l in left {
        let nature = l.nature.expect("listed acts kept have a nature");
        out.push(JoTgAct {
            act: JorsAct {
                nature,
                number: l.number.clone(),
                day: l.signed.clone(),
                title: l.name.clone(),
                text: String::new(),
            },
            listed: Some(l.clone()),
            cut: false,
        });
    }
    out
}

/// A heading that ends at its day, `LOI N° 2023-008 DU 19 mai 2023`.
static ENDS_AT_DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d{4}[\s.*_]*$").expect("regex"));

/// An act's title: the index's when it gives the number, `Loi n° 2009-030 du 23 décembre 2009
/// portant loi de finances`; else the heading, followed by the index's object when the heading
/// ends at its day.
fn titled(heading: &str, name: &str) -> String {
    let folded = lj_fold::fold(name).to_lowercase();
    if folded.contains(" n°") || folded.contains(" n °") {
        return name.to_string();
    }
    match (ENDS_AT_DAY.is_match(heading), name.split_once(' ')) {
        (true, Some((_, object))) => format!(
            "{} {object}",
            heading.trim_end_matches(['*', '_', ' ', '.'])
        ),
        _ => heading.to_string(),
    }
}

/// An index number fits a printed one by the same leading figures; loosely, when the index
/// drops the year the heading prints first, `04` for `99-004` signed in 1999.
fn fits(index: &str, printed: &str, signed: Option<&str>, loose: bool) -> bool {
    let (i, p) = (lead(index), lead(printed));
    if i.is_empty() || p.is_empty() {
        return false;
    }
    if i == p {
        return true;
    }
    let year = signed.and_then(|d| d.get(..4));
    let of_year = |y: &str| year.is_none_or(|full| y == full || y.len() == 2 && full.ends_with(y));
    loose
        && i.len() <= 2
        && p.len() >= 2
        && p[1] == i[0]
        && i.get(1)
            .is_none_or(|w| !w.starts_with(|c: char| c.is_ascii_digit()))
        && of_year(&p[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issue_gives_its_acts_and_its_text_without_the_pre_wrapper() {
        let body = "ORDONNANCE N° 79-7 du 9 février 1979 autorisant la ratification de l&#x27;accord.\n\nLE PRESIDENT DE LA REPUBLIQUE,\n\nArticle premier \u{2014} Est autorisée la ratification de l&#x27;accord entre le gouvernement de la République togolaise et le gouvernement de la République gabonaise relatif aux transports aériens, signé à Lomé le 12 janvier 1977, dont le texte est annexé.\n\nArt. 2 \u{2014} La présente ordonnance sera publiée au Journal officiel de la République togolaise et exécutée comme loi de l&#x27;Etat.\n\nLomé, le 9 février 1979, le 1&lt;sup&gt;er&lt;/sup&gt; mars, relatives&lt;br/&gt;à l&#x27;élection\n\nDECRET N° 79-20 du 9 février 1979 portant reconnaissance de la désignation d&#x27;un chef de canton.\n\nArticle premier \u{2014} M. Welessa Kodjo est reconnu chef de canton.";
        let json = serde_json::json!({"jsonrpc": "2.0", "id": null, "result": {"id": 4296, "name": "JOURNAL OFFICIEL 24E ANNEE N° 7 du 1979-03-16", "numero": "7", "date_publication": "1979-03-16", "type_journal": "ordinaire", "publication_count": 3, "texte_extrait": format!("<pre style=\"white-space: pre-wrap;\">{body}</pre>"), "publications": [
            {"id": 1, "numero": "79-7", "name": "Ordonnance autorisant la ratification de l'accord", "date_signature": "1979-02-09", "type_publication_name": "Ordonnance", "page_debut": 156},
            {"id": 2, "numero": "79-20", "name": "Décret portant reconnaissance de la désignation de M. Welessa Kodjo", "date_signature": "1979-02-09", "type_publication_name": "Décret", "page_debut": 158},
            {"id": 3, "numero": "5-D-PR-MDN", "name": "Arrêté portant promotions dans le corps des forces armées togolaises", "date_signature": "1979-01-30", "type_publication_name": "Arrêté", "page_debut": 159}
        ]}});
        let issue = jo_tg_issue(&json.to_string()).unwrap();
        assert_eq!(
            (issue.number.as_str(), issue.day.as_str()),
            ("7", "1979-03-16")
        );
        assert!(issue.acts_complete());
        assert_eq!(issue.acts[0].nature, Some(JorsNature::Ordonnance));
        let text = issue.text.as_deref().unwrap();
        assert!(text.starts_with("ORDONNANCE N° 79-7") && text.contains("l'accord"));
        assert!(text.contains("le 1er mars, relatives à l'élection"));
        let acts = jo_tg_acts(issue.text.as_deref(), issue.year(), &issue.acts);
        let seen: Vec<(&str, bool, bool)> = acts
            .iter()
            .map(|a| (a.act.number.as_str(), a.cut, a.listed.is_some()))
            .collect();
        assert_eq!(
            seen,
            [
                ("79-7", true, true),
                ("79-20", true, true),
                ("5-D-PR-MDN", false, true)
            ]
        );
        assert!(acts[0].act.text.contains("Art. 2") && !acts[0].act.text.contains("DECRET"));
        assert_eq!(acts[0].act.day.as_deref(), Some("1979-02-09"));
    }

    #[test]
    fn a_heading_day_in_figures_and_a_dashed_number_are_spelled_for_the_cut() {
        assert_eq!(
            headings_spelled("ORDONNANCE No 27 du 2-8-71 complétant l'article 259", 1971),
            "ORDONNANCE No 27 du 2 août 1971 complétant l'article 259"
        );
        assert_eq!(
            headings_spelled("**LOI N° 2011 – 043 DU 30/12/11 PORTANT STATUT**", 2011),
            "**LOI N° 2011-043 DU 30 décembre 2011 PORTANT STATUT**"
        );
        assert_eq!(
            headings_spelled(
                "ORDONNANCE N° 2024 - 006 /PR du 24 / 12 / 2024 modifiant",
                2024
            ),
            "ORDONNANCE N° 2024 - 006 /PR du 24 décembre 2024 modifiant"
        );
        assert_eq!(
            headings_spelled("Loi N° 97-11 / du 9 juillet 1997", 1997),
            "Loi N° 97-11 du 9 juillet 1997"
        );
        assert_eq!(
            headings_spelled(
                "LOI N° 96-009/PR \u{2014} Portant programme des investissements",
                1996
            ),
            "LOI N° 96-009/PR Portant programme des investissements"
        );
        assert_eq!(
            headings_spelled(
                "LOI N° 2016-009\n\nautorisant la ratification\n\nL'Assemblée",
                2016
            ),
            "LOI N° 2016-009 autorisant la ratification\n\nL'Assemblée"
        );
        assert_eq!(
            headings_spelled("Vu la loi n° 64-16 du 11-7-64 ;", 1964),
            "Vu la loi n° 64-16 du 11-7-64 ;"
        );
    }

    #[test]
    fn an_index_number_without_its_year_fits_the_heading_that_prints_it() {
        assert!(fits("04", "99-004", Some("1999-03-15"), true));
        assert!(!fits("04", "99-004", Some("1999-03-15"), false));
        assert!(!fits("04", "98-004", Some("1999-03-15"), true));
        assert!(fits("20", "98-020/PR", Some("1998-12-31"), true));
        assert!(!fits("79-7", "79-17", None, true));
    }

    #[test]
    fn a_file_the_site_has_not_read_takes_its_number_from_its_name_and_its_day_from_its_masthead() {
        let v = serde_json::json!({"numero": "1968 (Ref 13291)", "name": "JO 1968-388"});
        assert_eq!(number(&v), "388");
        let v = serde_json::json!({"numero": "038", "name": "JO 2009-038ter"});
        assert_eq!(number(&v), "38 TER");
        let v = serde_json::json!({"numero": "72 BIS", "name": "JOURNAL OFFICIEL 71E ANNEE N° 72 BIS du 2026-10-28"});
        assert_eq!(number(&v), "72 BIS");
        let md = "13e ANNEE N° 388\n\nREPUBLIQUE TOGOLAISE, proclamée le 27 avril 1960\n\n1er Janvier 1968\n\n# JOURNAL OFFICIEL";
        assert_eq!(jo_tg_masthead_day(md, 1968).as_deref(), Some("1968-01-01"));
        assert_eq!(jo_tg_masthead_day(md, 1969), None);
    }

    #[test]
    fn a_title_is_the_index_s_when_it_gives_the_number_else_the_heading_with_the_index_s_object() {
        assert_eq!(
            titled(
                "LOI N° 2023-008 DU 19 mai 2023",
                "Loi autorisant la ratification de la charte"
            ),
            "LOI N° 2023-008 DU 19 mai 2023 autorisant la ratification de la charte"
        );
        assert_eq!(
            titled(
                "Loi n° 2009-030 du 23 décembre 2009",
                "Loi n° 2009-030 du 23 décembre 2009 portant loi de finances"
            ),
            "Loi n° 2009-030 du 23 décembre 2009 portant loi de finances"
        );
        assert_eq!(
            titled(
                "ORDONNANCE N° 31 du 26 juin 1968 portant amnistie.",
                "Ordonnance portant amnistie"
            ),
            "ORDONNANCE N° 31 du 26 juin 1968 portant amnistie."
        );
    }

    #[test]
    fn numbers_are_matched_by_their_figures_and_the_word_after_a_lone_one() {
        assert_eq!(lead("2026 - 173/PC"), ["2026", "173"]);
        assert_eq!(lead("15-PR"), ["15", "PR"]);
        assert_eq!(lead("14-INT-SG-DSTCL"), lead("14/INT/SG/DSTCL"));
        assert_ne!(lead("15-PR"), lead("15/INT/SG/DSTCL"));
        assert_eq!(lead("003/MFB/MESPTN/2026"), ["3", "MFB"]);
        assert_eq!(lead("97-05"), lead("97-5"));
    }
}
