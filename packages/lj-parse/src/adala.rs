//! Morocco's legal texts as the Justice ministry's Adala portal files them: folders of PDFs.

use std::ops::RangeInclusive;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// A folder's page: the folders under it and its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdalaFolder {
    pub folders: Vec<u64>,
    pub files: Vec<AdalaFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdalaFile {
    pub id: u64,
    pub name: String,
    /// Under the portal's `/api/`, `uploads/2024/02/28/Code de procédure civile-1709129409071.pdf`.
    pub path: String,
    pub updated: Option<String>,
    /// Filed among the conventions Morocco is party to rather than among its own acts.
    pub convention: bool,
}

/// A file as a norm: its uid head, its nature, and its number, `None` for a code or a constitution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdalaIdentity {
    pub code: String,
    pub nature: &'static str,
    pub number: Option<String>,
}

static NEXT_DATA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<script id="__NEXT_DATA__" type="application/json">(.*?)</script>"#).unwrap()
});
pub(crate) static PROMULGATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)promulgation\s+de\s+la\s+loi(\s+organique)?(?:\s+de\s+finances(?:\s+rectificative)?)?\s+n(?:\s*[°º]|o)\s*(\d[\d\-\x{2011}.]*\d)",
    )
    .unwrap()
});
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(loi\s+organique|loi|dahir(?:\s+portant\s+loi)?|d[ée]cret(?:-loi)?|arr[êe]t[ée](?:\s+conjoint|\s+viziriel|\s+r[ée]sidentiel)?|d[ée]cision|circulaire)\s+n(?:\s*[°º]|o)\s*(\d[\d\-\x{2011}/.]*\d)").unwrap()
});
/// A law a title names after its article, `La loi n° 51-00 relatif à …`.
static OWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:la|le|l['\x{2019}])\s*(loi\s+organique|loi)\s+n(?:\s*[°º]|o)\s*(\d[\d\-\x{2011}/.]*\d)").unwrap()
});
/// A name that opens on an act other than a law, whose text names the law it applies.
static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:d[ée]cret|arr[êe]t[ée]|circulaire|d[ée]cision)\b").unwrap()
});
/// An arrêté numbered after its author, `Arrêté du ministre de l'équipement nº 02-11 du …`.
static MINISTERIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(arr[êe]t[ée](?:\s+conjoint)?)\s+(?:du|de\s+la|des)\s+(?:ministres?|chef\s+du\s+gouvernement|premier\s+ministre)\b([^(]{0,240}?)\bn(?:\s*[°º]|o)\s*(\d[\d\-\x{2011}/.]*\d)").unwrap()
});
static CITED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(loi|dahir|d[ée]cret|article)").unwrap());
static CONSTITUTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*constitution\s+(?:de\s+)?(\d{4})\b").unwrap());
static CONSOLIDATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)version\s+consolid[ée]e\s+(?:en\s+date\s+)?du\s+(1er|\d{1,2})\s+(\p{L}+)\s+(\d{4})",
    )
    .unwrap()
});
static PROMULGATES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\best\s+(?:promulgu|approuvé\s+le\s+texte\s+formant)|à\s+la\s+suite\s+du\s+présent\s+dahir").unwrap()
});
static SIGNED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*Fait\s+à\s+\p{Lu}").unwrap());
/// The Bulletin officiel's issue a file cites with its day, in French or in Arabic.
static PUBLISHED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(?i:bulletin\s+officiel\s+n[°º])|الجريدة\s+الرسمية\s+عدد)\s*\d+[^()]{0,80}[()][^()]*[()]?").unwrap()
});
/// A signature line and the next, where its day can wrap.
static SIGNATURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*Fait\s+à\s+\p{Lu}[^\n]*\n?[^\n]*").unwrap());
/// The portal's upload stamp closing a file's name, `…consolidé-1794401787865.pdf`.
pub(crate) static UPLOADED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-\d{10,}(?:\.pdf)?$").unwrap());
const STOPWORDS: [&str; 10] = ["DE", "DES", "DU", "LA", "LE", "LES", "L", "D", "ET", "AU"];
/// The acts that made the codes, a code a later one replaced keyed with its year.
pub(crate) const CODES: [(&str, &str); 11] = [
    ("70-03", "CODE-FAMILLE"),
    ("65-99", "CODE-TRAVAIL"),
    ("1-59-413", "CODE-PENAL"),
    ("15-95", "CODE-COMMERCE"),
    ("39-08", "CODE-DROITS-REELS"),
    ("15-97", "CODE-RECOUVREMENT-CREANCES-PUBLIQUES"),
    ("17-04", "CODE-MEDICAMENT-PHARMACIE"),
    ("1-58-250", "CODE-NATIONALITE-MAROCAINE"),
    ("1-74-447", "CODE-PROCEDURE-CIVILE-1974"),
    ("58-25", "CODE-PROCEDURE-CIVILE"),
    ("22-01", "CODE-PROCEDURE-PENALE"),
];
/// The code the act numbered `number` made, `CODE-FAMILLE` for loi 70-03.
pub fn adala_code(number: &str) -> Option<&'static str> {
    CODES
        .iter()
        .find(|(n, _)| *n == number)
        .map(|(_, code)| *code)
}

/// The 1913 dahirs Adala names by their subject alone: the code each formed, and its day.
const NAMED: [(&str, &str, &str); 1] = [(
    "DAHIR SUR LA PROCEDURE CIVILE 1913",
    "CODE-PROCEDURE-CIVILE-1913",
    "1913-08-12",
)];

/// A folder's page as its Next.js data holds it, its files in `language`, `FR` or `AR`.
pub fn adala_folder(html: &str, language: &str) -> Result<AdalaFolder, String> {
    let data = NEXT_DATA
        .captures(html)
        .ok_or("a page without __NEXT_DATA__")?;
    let data: Value = serde_json::from_str(&data[1]).map_err(|e| e.to_string())?;
    let content = data
        .pointer("/props/pageProps/content")
        .ok_or("a page without content")?;
    let folders = content
        .get("folders")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|f| f.get("id")?.as_u64()).collect())
        .unwrap_or_default();
    let files = content
        .get("files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|f| f.get("deleted").and_then(Value::as_bool) != Some(true))
                .filter(|f| f.get("language").and_then(Value::as_str) == Some(language))
                .filter_map(|f| {
                    Some(AdalaFile {
                        id: f.get("id")?.as_u64()?,
                        name: f
                            .get("name")?
                            .as_str()?
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" "),
                        path: f.get("path")?.as_str()?.to_string(),
                        updated: f
                            .get("updatedAt")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        convention: false,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(AdalaFolder { folders, files })
}

fn nature(kind: &str) -> (&'static str, &'static str) {
    let kind = lj_fold::fold(kind).to_uppercase();
    match kind.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["LOI", "ORGANIQUE"] => ("LOI", "LOI_ORGANIQUE"),
        ["LOI"] => ("LOI", "LOI"),
        ["DAHIR", ..] => ("DAHIR", "DAHIR"),
        ["DECRET-LOI"] => ("DECRET-LOI", "DECRET_LOI"),
        ["DECRET"] => ("DECRET", "DECRET"),
        ["ARRETE", ..] => ("ARRETE", "ARRETE"),
        ["DECISION"] => ("DECISION", "DECISION"),
        _ => ("CIRCULAIRE", "CIRCULAIRE"),
    }
}

/// A number as Morocco writes it, `58.11` or `1\u{2011}11\u{2011}170`, with dashes.
pub(crate) fn dashed(number: &str) -> String {
    number.replace(['\u{2011}', '.'], "-")
}

fn numbered(caps: &regex::Captures) -> AdalaIdentity {
    let (code, nature) = nature(&caps[1]);
    AdalaIdentity {
        code: code.to_string(),
        nature,
        number: Some(dashed(&caps[2])),
    }
}

fn ministerial(line: &str) -> Option<AdalaIdentity> {
    let c = MINISTERIAL.captures(line)?;
    (!CITED.is_match(&c[2])).then(|| AdalaIdentity {
        code: "ARRETE".to_string(),
        nature: "ARRETE",
        number: Some(dashed(&c[3])),
    })
}

fn promulgated(caps: &regex::Captures) -> AdalaIdentity {
    AdalaIdentity {
        code: "LOI".to_string(),
        nature: match caps.get(1) {
            Some(_) => "LOI_ORGANIQUE",
            None => "LOI",
        },
        number: Some(dashed(&caps[2])),
    }
}

/// Where a consolidated text starts listing the acts that amended it, whose numbers are not
/// its own: `Modifiée par :`, `Tel qu'il a été modifié par :`.
static AMENDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)(?:\btel(?:le)?s?\s+qu(?:e|['\x{2019}]\s*(?:il|elle)s?\s+(?:a|ont)\s+été)|^)\s*modifi\S*\s+(?:et\s+compl\S*\s+)?par\b").unwrap()
});
/// The law a dahir promulgates, else the act the name numbers, else a constitution, a 1913
/// dahir or a code by title, a code its head's first act numbers when a later one replaced it,
/// else the law its path's name promulgates, a number the portal did not cut, else the text's
/// first lines before the acts that amended it: the act a decree's or an arrêté's name
/// announces, else the law a dahir promulgates, the act a line numbers, the law a title names.
pub fn adala_identity(name: &str, path: &str, text: &str) -> Option<AdalaIdentity> {
    if let Some(c) = PROMULGATED.captures(name) {
        return Some(promulgated(&c));
    }
    if let Some(c) = NUMBERED.captures(name).or_else(|| OWN.captures(name)) {
        return Some(numbered(&c));
    }
    if let Some(identity) = ministerial(name) {
        return Some(identity);
    }
    if let Some(c) = CONSTITUTION.captures(name) {
        return Some(AdalaIdentity {
            code: format!("CONSTITUTION-{}", &c[1]),
            nature: "CONSTITUTION",
            number: None,
        });
    }
    let head: String = text.chars().take(1500).collect();
    let head = AMENDED
        .find(&head)
        .map_or(head.as_str(), |m| &head[..m.start()]);
    let lines: Vec<&str> = head
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(8)
        .collect();
    let folded = lj_fold::fold(name).to_uppercase();
    if let Some((_, code, _)) = NAMED.iter().find(|(n, _, _)| *n == folded.trim()) {
        return Some(AdalaIdentity {
            code: code.to_string(),
            nature: "CODE",
            number: None,
        });
    }
    if folded.starts_with("CODE ") {
        let words: Vec<&str> = folded
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty() && !STOPWORDS.contains(w))
            .collect();
        let coded = lines
            .iter()
            .find_map(|l| NUMBERED.captures(l))
            .and_then(|c| {
                let number = dashed(&c[2]);
                CODES.iter().find(|(n, _)| *n == number)
            });
        return Some(AdalaIdentity {
            code: coded.map_or_else(|| words.join("-"), |(_, code)| code.to_string()),
            nature: "CODE",
            number: None,
        });
    }
    let stem = UPLOADED.replace(path.rsplit('/').next().unwrap_or(path), "");
    let whole = |c: &regex::Captures| !stem[c.get_match().end()..].starts_with(char::is_alphabetic);
    if let Some(c) = PROMULGATED.captures(&stem).filter(whole) {
        return Some(promulgated(&c));
    }
    let act = |laws: bool| {
        lines.iter().find_map(|l| {
            NUMBERED
                .captures(l)
                .map(|c| numbered(&c))
                .filter(|i| laws || !matches!(i.nature, "LOI" | "LOI_ORGANIQUE" | "DAHIR"))
                .or_else(|| ministerial(l))
        })
    };
    if ACT.is_match(name) {
        return act(false);
    }
    PROMULGATED
        .captures(head)
        .map(|c| promulgated(&c))
        .or_else(|| act(true))
        .or_else(|| {
            lines
                .iter()
                .find_map(|l| OWN.captures(l).map(|c| numbered(&c)))
        })
}

/// The Cyrillic and Greek letters a text layer sets for their Latin look-alikes.
const LOOK_ALIKES: [(char, char); 32] = [
    ('\u{0410}', 'A'),
    ('\u{0412}', 'B'),
    ('\u{0415}', 'E'),
    ('\u{041A}', 'K'),
    ('\u{041C}', 'M'),
    ('\u{041D}', 'H'),
    ('\u{041E}', 'O'),
    ('\u{0420}', 'P'),
    ('\u{0421}', 'C'),
    ('\u{0422}', 'T'),
    ('\u{0425}', 'X'),
    ('\u{0406}', 'I'),
    ('\u{0430}', 'a'),
    ('\u{0435}', 'e'),
    ('\u{043E}', 'o'),
    ('\u{0440}', 'p'),
    ('\u{0441}', 'c'),
    ('\u{0443}', 'y'),
    ('\u{0445}', 'x'),
    ('\u{0456}', 'i'),
    ('\u{0442}', 't'),
    ('\u{0391}', 'A'),
    ('\u{0392}', 'B'),
    ('\u{0395}', 'E'),
    ('\u{0396}', 'Z'),
    ('\u{0397}', 'H'),
    ('\u{0399}', 'I'),
    ('\u{039A}', 'K'),
    ('\u{039C}', 'M'),
    ('\u{039D}', 'N'),
    ('\u{039F}', 'O'),
    ('\u{03A1}', 'P'),
];

/// A French file's text as the parsers read it, its look-alikes in Latin.
pub fn adala_french_text(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            LOOK_ALIKES
                .iter()
                .find(|(l, _)| *l == c)
                .map_or(c, |(_, latin)| *latin)
        })
        .collect()
}

/// The day of a 1913 dahir Adala names by its subject alone, which its file does not print.
pub fn adala_named_day(name: &str) -> Option<&'static str> {
    let folded = lj_fold::fold(name).to_uppercase();
    NAMED
        .iter()
        .find(|(n, _, _)| *n == folded.trim())
        .map(|(_, _, day)| *day)
}

/// Where the law a file prints after the dahir promulgating it, or approving it as its annex,
/// begins, and the line the dahir is signed on, `Fait à Rabat, le 12 hija 1424 (3 février
/// 2004).`; `None` when the file opens with no such dahir.
pub fn adala_promulgation(text: &str) -> Option<(usize, &str)> {
    let mut promulgates = false;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        at += line.len();
        promulgates |= PROMULGATES.is_match(line);
        if SIGNED.is_match(line) {
            return promulgates.then_some((at, line.trim()));
        }
    }
    None
}

/// A convention's kind, in French or Arabic, by the first word of a kind its name holds.
static CONVENTION_KIND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(convention|accord|protocole|trait[ée]|charte|pacte|amendement|avenant|m[ée]morandum|[ée]change\s+de\s+lettres|arrangement|d[ée]claration)\b|(اتفاقية|اتفاق|بروتوكول|معاهدة|ميثاق|العهد|تعديل|ملحق|مذكرة|تبادل\s+رسائل|إعلان)").unwrap()
});

/// The nature of a convention named `name`, `CONVENTION` when its name holds no kind.
pub fn adala_convention_nature(name: &str) -> &'static str {
    let Some(c) = CONVENTION_KIND.captures(name) else {
        return "CONVENTION";
    };
    let french = c.get(1).map(|m| lj_fold::fold(m.as_str()).to_lowercase());
    match (french.as_deref(), c.get(2).map(|m| m.as_str())) {
        (Some("accord"), _) | (_, Some("اتفاق")) => "ACCORD",
        (Some("protocole"), _) | (_, Some("بروتوكول")) => "PROTOCOLE",
        (Some("traite"), _) | (_, Some("معاهدة")) => "TRAITE",
        (Some("charte"), _) | (_, Some("ميثاق")) => "CHARTE",
        (Some("pacte"), _) | (_, Some("العهد")) => "PACTE",
        (Some("amendement"), _) | (_, Some("تعديل")) => "AMENDEMENT",
        (Some("avenant"), _) | (_, Some("ملحق")) => "AVENANT",
        (Some("memorandum"), _) | (_, Some("مذكرة")) => "MEMORANDUM",
        (Some(f), _) if f.starts_with("echange") => "ECHANGE_LETTRES",
        (_, Some(a)) if a.starts_with("تبادل") => "ECHANGE_LETTRES",
        (Some("arrangement"), _) => "ARRANGEMENT",
        (Some("declaration"), _) | (_, Some("إعلان")) => "DECLARATION",
        _ => "CONVENTION",
    }
}

/// The first of `days` in the years the act's number allows: the first day a file prints can be
/// the day of an act its visas cite or of one that amended it.
pub fn adala_dated(
    identity: &AdalaIdentity,
    until: i32,
    mut days: impl Iterator<Item = String>,
) -> Option<String> {
    let years = number_years(identity, until);
    days.find(|d| {
        years.as_ref().is_none_or(|y| {
            d.get(..4)
                .and_then(|s| s.parse().ok())
                .is_some_and(|v| y.contains(&v))
        })
    })
}

/// The first of `days` from the year before the act's number's up to `until`: a dahir publishing a
/// treaty is often signed years after its number was given, `1-11-53` in 2013.
pub fn adala_signed_on(
    identity: &AdalaIdentity,
    until: i32,
    mut days: impl Iterator<Item = String>,
) -> Option<String> {
    let floor = number_floor(identity, until)?;
    days.find(|d| {
        d.get(..4)
            .and_then(|s| s.parse().ok())
            .is_some_and(|y: i32| (floor..=until).contains(&y))
    })
}

/// The line an act names itself on with its day, `Dahir n° 1-09-269 du 5 rabii I 1437 (17 décembre
/// 2015)`, `مرسوم رقم 2.83.309 صادر في 7 جمادى الأولى 1405 (29 يناير 1985)`, in its first 3,000
/// characters.
pub fn adala_own_line<'a>(text: &'a str, identity: &AdalaIdentity) -> Option<&'a str> {
    let number = crate::journal_number_key(identity.number.as_deref()?);
    let parts: Vec<String> = number.split('-').map(regex::escape).collect();
    let own = Regex::new(&format!(
        r"(?:n[°º]|رقم)\s*{}\s+(?:du|(?:ال)?(?:صادر|مؤرخ)\s+(?:ب|في|فى)|بتاريخ)[^()]{{0,80}}[()][^()]*[()]?",
        parts.join(r"\s*[./\-]\s*")
    ))
    .expect("an escaped number makes a valid pattern");
    let end = text.char_indices().nth(3000).map_or(text.len(), |(i, _)| i);
    own.find(&text[..end]).map(|m| m.as_str())
}

/// The first line a French file is signed on, `Fait à Rabat, le 12 hija 1424 (3 février 2004).`,
/// and the next.
pub fn adala_signature(text: &str) -> Option<&str> {
    SIGNATURE.find(text).map(|m| m.as_str())
}

/// The first Bulletin officiel issue a file cites, up to its day, `Bulletin Officiel n° 5602 du 29
/// moharrem 1429 ( 7 février 2008)`, `الجريدة الرسمية عدد 2511 بتاريخ 20 جمادى الثانية 1380 (9 دجنبر
/// 1960)`: the day an act no line of its own dates came into force.
pub fn adala_published(text: &str) -> Option<&str> {
    PUBLISHED.find(text).map(|m| m.as_str())
}

/// The year before the act's number's, a law's `47-05` read as 1947 as well as 2005.
fn number_floor(identity: &AdalaIdentity, until: i32) -> Option<i32> {
    let start = *number_years(identity, until)?.start();
    let number = crate::journal_number_key(identity.number.as_deref()?);
    Some(
        match (
            identity.code.as_str(),
            &number.split('-').collect::<Vec<_>>()[..],
        ) {
            ("LOI", [yy, _]) => year(yy, until).map_or(start, |y| start.min(y - 1)),
            _ => start,
        },
    )
}

fn year(yy: &str, until: i32) -> Option<i32> {
    let yy: i32 = yy.parse().ok().filter(|_| yy.len() == 2)?;
    Some(if 2000 + yy <= until {
        2000 + yy
    } else {
        1900 + yy
    })
}

/// The years a day of the act falls in, read from its number up to the year `until`: a dahir's or
/// a decree's `1-58-261` within a year of 1958, a law's `9-88` from 1987 to 1998, a royal decree's
/// or an order's `514-65` from 1964 to 1967.
fn number_years(identity: &AdalaIdentity, until: i32) -> Option<RangeInclusive<i32>> {
    let number = crate::journal_number_key(identity.number.as_deref()?);
    let (yy, after) = match (
        identity.code.as_str(),
        &number.split('-').collect::<Vec<_>>()[..],
    ) {
        ("DAHIR" | "DECRET" | "DECRET-LOI", [_, yy, _]) => (*yy, 1),
        ("LOI", [_, yy]) => (*yy, 10),
        ("DAHIR" | "DECRET" | "ARRETE", [_, yy]) => (*yy, 2),
        _ => return None,
    };
    let year = year(yy, until)?;
    Some(year - 1..=year + after)
}

/// The day of the consolidation a text's first page names, `Version consolidée du 18 mars 2021`.
pub fn adala_consolidated(text: &str) -> Option<String> {
    let head: String = text.chars().take(1500).collect();
    let c = CONSOLIDATED.captures(&head)?;
    lj_core::dates::parse_date_fr(&format!("{} {} {}", &c[1], &c[2], &c[3])).map(|d| d.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_page_reads_its_folders_and_its_french_files() {
        let html = r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"content":{"id":415,
            "folders":[{"id":424},{"id":433}],
            "files":[{"id":2030,"name":"Code des Obligations et des Contrats","path":"uploads/2024/02/28/Code des Obligations-1709126934943.pdf","language":"FR","updatedAt":"2025-07-24T10:33:00.09Z","deleted":false},
                     {"id":2031,"name":"Loi","path":"uploads/x.pdf","language":"AR"},
                     {"id":2032,"name":"Gone","path":"uploads/y.pdf","language":"FR","deleted":true}]}}}}</script></html>"#;
        let folder = adala_folder(html, "FR").unwrap();
        assert_eq!(folder.folders, [424, 433]);
        assert_eq!(folder.files.len(), 1);
        assert_eq!(folder.files[0].id, 2030);
        assert_eq!(
            folder.files[0].updated.as_deref(),
            Some("2025-07-24T10:33:00.09Z")
        );
    }

    #[test]
    fn a_file_is_keyed_on_the_law_it_promulgates_else_its_act_else_its_title() {
        let id = |name: &str, text: &str| {
            adala_identity(name, "uploads/x.pdf", text).map(|i| (i.code, i.nature, i.number))
        };
        assert_eq!(
            id("Dahir n° 1-22-34 du 23 chaoual 1443 (24 mai 2022) portant promulgation de la loi n° 95-17 relative à l’arbitrage", ""),
            Some(("LOI".into(), "LOI", Some("95-17".into())))
        );
        assert_eq!(
            id(
                "Décret n° 2-07-975 relatif à la composition de la commission",
                ""
            ),
            Some(("DECRET".into(), "DECRET", Some("2-07-975".into())))
        );
        assert_eq!(
            id("Code des Obligations et des Contrats", ""),
            Some(("CODE-OBLIGATIONS-CONTRATS".into(), "CODE", None))
        );
        assert_eq!(
            id(
                "Code de procédure civile",
                "Code de procédure civile\nVersion consolidée en date du 2 février 2023\n\
                 Dahir portant loi n° 1-74-447 du 11 ramadan 1394\n(28 septembre 1974) approuvant le texte du code\n\
                 de procédure civile, tel qu'il a été modifié et\ncomplété par les textes suivants :\n\
                 1- Dahir n° 1-26-07 du 22 chaabane 1447 (11 février 2026) portant promulgation\nde la loi n° 58-25"
            ),
            Some(("CODE-PROCEDURE-CIVILE-1974".into(), "CODE", None))
        );
        assert_eq!(
            id(
                "Code de procédure civile",
                "Code de procédure civile\nDahir n° 1-26-07 du 22 chaabane 1447 (11 février 2026) portant\n\
                 promulgation de la loi n° 58-25 relative à la procédure civile"
            ),
            Some(("CODE-PROCEDURE-CIVILE".into(), "CODE", None))
        );
        assert_eq!(
            id(
                "Dahir sur la procédure civile 1913",
                "DAHIR SUR LA PROCÉDURE CIVILE\n1\nANNEXE III\n"
            ),
            Some(("CODE-PROCEDURE-CIVILE-1913".into(), "CODE", None))
        );
        assert_eq!(
            adala_named_day("Dahir sur la procédure civile 1913"),
            Some("1913-08-12")
        );
        let text = adala_french_text(
            "Art. 14. Les tribunaux.\n\u{0410}rt. 15. Tout tribunal.\n\u{0391}rt. 16. Les tribunaux.\n",
        );
        let nums: Vec<_> = crate::journal_text_articles(&text)
            .into_iter()
            .map(|a| a.num)
            .collect();
        assert_eq!(nums, ["14", "15", "16"]);
        assert_eq!(
            id("Constitution 2011", ""),
            Some(("CONSTITUTION-2011".into(), "CONSTITUTION", None))
        );
        assert_eq!(
            adala_identity(
                "La cour constitutionnelle",
                "uploads/2026/11/11/Dahir nº 1-14-139 portant promulgation de la loi organique n° 066-13 relative à la Cour constitutionnelle consolidé-1794401787865.pdf",
                "LA LOI ORGANIQUE N° 36-24\nMODIFIANT ET COMPLETANT LA\nLOI ORGANIQUE N° 066-13"
            )
            .map(|i| (i.code, i.nature, i.number)),
            Some(("LOI".into(), "LOI_ORGANIQUE", Some("066-13".into())))
        );
        assert_eq!(
            id(
                "La lutte contre les violences faites aux femmes",
                "Dahir n° 1-18-19 du 5 joumada II 1439 (22 février 2018) portant promulgation de la loi n° 103-13 relative à la lutte"
            ),
            Some(("LOI".into(), "LOI", Some("103-13".into())))
        );
        assert_eq!(
            id("Dahir no 1-11-165 du 16 kaada 1432 (14 octobre 2011) portant promulgation de la loi organique no 27-11 relative à la Chambre", ""),
            Some(("LOI".into(), "LOI_ORGANIQUE", Some("27-11".into())))
        );
        assert_eq!(
            id("Loi de finances 2013", "Dahir n° 1-12-57 portant promulgation de la loi de finances n° 115-12 pour l'année 2013"),
            Some(("LOI".into(), "LOI", Some("115-12".into())))
        );
        assert_eq!(
            id("Arrêté du ministre délégué auprès du Premier ministre, chargé des affaires économiques n° 1964-06 du 20 rejeb 1427", ""),
            Some(("ARRETE".into(), "ARRETE", Some("1964-06".into())))
        );
        assert_eq!(
            id(
                "Arrêté du ministre de l'agriculture pris pour l'application de la loi n° 28-07",
                "Le texte"
            ),
            None
        );
        assert_eq!(id("Grâces", "Le texte"), None);
        let amended = "Version consolidée en date du 26 octobre 2011\nLa loi n° 51-00 relatif à la location-accession\n\
            Telle qu\u{2019}elle a été modifiée par:\nDahir n° 1.11.170 portant promulgation de la loi n° 58.11 relative à la Cour de cassation";
        assert_eq!(
            id("Propriété immobilière", amended),
            Some(("LOI".into(), "LOI", Some("51-00".into())))
        );
        assert_eq!(
            id("Grâces", "Dahir n° 1-57-387 du 16 rejeb 1377 (6 février 1958) relatif aux grâces\n\
                Tel qu'il a été modifié par:\nDahir n° 1.11.170 portant promulgation de la loi n° 58.11"),
            Some(("DAHIR".into(), "DAHIR", Some("1-57-387".into())))
        );
        assert_eq!(
            id(
                "La société en nom collectif",
                "Version Consolidée en date du 19 Août 2021\nLOI N° 5-96 SUR LA SOCIETE EN NOM COLLECTIF\n\
                Modifiée par :\n- Dahir n° 1-21-75 du 3 hija 1442 (14 juillet 2021) portant\npromulgation de la loi n° 19-20 modifiant"
            ),
            Some(("LOI".into(), "LOI", Some("5-96".into())))
        );
        assert_eq!(
            id(
                "Décret pris pour l'application de la loi n° 104-12",
                "LOI N° 104-12 SUR LA LIBERTÉ DES PRIX\nDécret n° 2-14-652 du 8 safar 1436 (1er décembre 2014)\nVu le dahir n° 1-14-116 portant promulgation de la loi n° 104-12"
            ),
            Some(("DECRET".into(), "DECRET", Some("2-14-652".into())))
        );
        assert_eq!(
            id("La loi n° 112-12 relative aux coopératives", ""),
            Some(("LOI".into(), "LOI", Some("112-12".into())))
        );
        assert_eq!(
            id(
                "Décret pris pour l'application de la loi n° 20-13 du conseil de la concurrence",
                "La loi n° 20-13 relative au conseil de la concurrence\nDécret n° 2-15-109 du 16 chaabane 1436"
            ),
            Some(("DECRET".into(), "DECRET", Some("2-15-109".into())))
        );
        assert_eq!(
            id(
                "Arrêté de la ministre fixant la liste prévue par l'article 2",
                "La loi n° 44-12\nLe texte"
            ),
            None
        );
        assert_eq!(
            id("Dahir n° 1.11.170 portant promulgation de la loi n° 58.11 relative à la Cour de cassation", ""),
            Some(("LOI".into(), "LOI", Some("58-11".into())))
        );
        let text = "CODE DE LA FAMILLE\nDahir n° 1-16-2 portant promulgation de la loi n° 102-15\n\
            A DÉCIDÉ CE QUI SUIT:\nEst promulguée et sera publiée au Bulletin officiel la loi n° 70-03.\n\
            Fait à Rabat, le 12 hija 1424 (3 février 2004).\nPREAMBULE\nArticle premier\n";
        let (at, signed) = adala_promulgation(text).unwrap();
        assert_eq!(signed, "Fait à Rabat, le 12 hija 1424 (3 février 2004).");
        assert_eq!(&text[at..], "PREAMBULE\nArticle premier\n");
        let text =
            "Article premier\nEst approuvé le texte formant code pénal tel qu'il est publié en\n\
            annexe au présent dahir.\nFait à Rabat, le 28 joumada II 1382 (26 novembre 1962).\n\
            CODE PENAL\nArticle premier\n";
        let (at, _) = adala_promulgation(text).unwrap();
        assert_eq!(&text[at..], "CODE PENAL\nArticle premier\n");
        assert_eq!(
            adala_promulgation("DAHIR DES OBLIGATIONS\nFait à Rabat, le 12 août 1913.\n"),
            None
        );
        assert_eq!(
            adala_consolidated("CODE PENAL\nVersion consolidée en date du 20 avril 2023\n")
                .as_deref(),
            Some("2023-04-20")
        );
    }

    #[test]
    fn a_convention_takes_the_first_kind_its_name_holds() {
        let nature = adala_convention_nature;
        assert_eq!(
            nature("Dahir portant publication de l'Amendement à la Convention entre le Maroc et l'Inde"),
            "AMENDEMENT"
        );
        assert_eq!(
            nature("L'Accord relatif aux services aériens fait à Rabat"),
            "ACCORD"
        );
        assert_eq!(
            nature("Echange de lettres entre le Maroc et la France"),
            "ECHANGE_LETTRES"
        );
        assert_eq!(
            nature("بروتوكول تعديل الاتفاقية الموقعة بالرباط"),
            "PROTOCOLE"
        );
        assert_eq!(nature("الاتفاقية الدولية لقمع تمويل الإرهاب"), "CONVENTION");
        assert_eq!(nature("الإعلان العالمي لحقوق الإنسان"), "DECLARATION");
        assert_eq!(
            nature(
                "Ratification d'une convention adoptée par la Conférence internationale du travail"
            ),
            "CONVENTION"
        );
    }

    #[test]
    fn an_act_is_dated_by_its_own_line_else_its_signature_from_its_number_year_on() {
        let act = |code: &str, number: &str| AdalaIdentity {
            code: code.to_string(),
            nature: "DECRET",
            number: Some(number.to_string()),
        };
        let dated = |identity: &AdalaIdentity, text: &str| {
            adala_signed_on(
                identity,
                2026,
                adala_own_line(text, identity)
                    .into_iter()
                    .chain(crate::adala_arabic_signature(text))
                    .flat_map(|s| crate::adala_arabic_days(s, 2026).collect::<Vec<_>>()),
            )
        };
        let treaty = "اتفاقية نقل الأشخاص المحكوم عليهم\n\
            ظهير شريف رقم 1.10.66 صادر في 19 من ربيع الأول  \n1434 (31 يناير2013) بنشر الاتفاقية \
            الموقعة بالرباط في \n30 يونيو 2008 بين المملكة المغربية وجمهورية بولندة";
        assert_eq!(
            dated(&act("DAHIR", "1-10-66"), treaty).as_deref(),
            Some("2013-01-31")
        );
        let decree = "مرسوم رقم 2.83.309 صادر في 7 جمادى الأولى 1405\n\
            حرر بالرباط في 7 جمادى الأولى 1405 (29 يناير 1985).";
        assert_eq!(
            dated(&act("DECRET", "2-83-309"), decree).as_deref(),
            Some("1985-01-29")
        );
        let mirrored = "قانون رقم 71.17 يتعلق بتنظيم صناعات تركيب السيارات\n\
            حرر بالرباط في 20 ذي القعدة 1391 )7 يناير 1972(.";
        assert_eq!(
            dated(&act("LOI", "71-17"), mirrored).as_deref(),
            Some("1972-01-07")
        );
        let agreeing = "حرر بالرباط في 2 رمضان 1381 موافق 7 يبراير 1962.";
        assert_eq!(
            dated(&act("DAHIR", "1-62-008"), agreeing).as_deref(),
            Some("1962-02-07")
        );
        let garbled = "حرر بالدار البيضاء في 11 من جمادى الأولى 1529 (23 ماي .211).";
        assert_eq!(dated(&act("DAHIR", "1-08-56"), garbled), None);
        let before = "حرر بالرباط في 11 من شوال .125 (2 أغسطس 2012)9";
        assert_eq!(dated(&act("DECRET", "2-14-427"), before), None);
        let french = "Convention des Nations Unies sur le droit de la mer\n\
            Dahir n° 1-04-134 du 17 joumada I 1429 (23 mai 2008) portant publication de la Convention";
        assert_eq!(
            adala_own_line(french, &act("DAHIR", "1-04-134")),
            Some("n° 1-04-134 du 17 joumada I 1429 (23 mai 2008)")
        );
        assert_eq!(
            adala_published("Article 3\n1 - Bulletin Officiel n° 5602 du 29 moharrem 1429 ( 7 février 2008), p.94."),
            Some("Bulletin Officiel n° 5602 du 29 moharrem 1429 ( 7 février 2008)")
        );
        let published =
            "الجريدة الرسمية عدد  2511 بتاريخ 20 جمادى الثانية 1380 (9 دجنبر 1960)، ص 3409.";
        assert_eq!(
            adala_signed_on(
                &act("DECRET", "2-60-914"),
                2026,
                adala_published(published)
                    .into_iter()
                    .flat_map(|s| crate::adala_arabic_days(s, 2026).collect::<Vec<_>>()),
            )
            .as_deref(),
            Some("1960-12-09")
        );
        assert_eq!(
            adala_signature(
                "Article 2\nFait à Rabat, le 17 joumada I 1429\n(23 mai 2008).\nPour contreseing"
            ),
            Some("Fait à Rabat, le 17 joumada I 1429\n(23 mai 2008).")
        );
    }

    #[test]
    fn an_act_is_dated_by_the_first_day_its_number_allows() {
        let act = |code: &str, number: &str| AdalaIdentity {
            code: code.to_string(),
            nature: "DECRET",
            number: Some(number.to_string()),
        };
        let amended = "مرسوم ملكي رقم 514-65 بتاريخ 17 رجب 1386 بمثابة قانون يتعلق بالمساعدة القضائية\n\
            كما تم تعديله:\n- القانون رقم 58.11 المتعلق بمحكمة النقض، المغير بموجبه الظهير الشريف رقم\n\
            1.57.223 الصادر في 2 ربيع الأول 1377 (27 سبتمبر 1957) بشأن المجلس الأعلى\n\
            الصادر بتنفيذه الظهير الشريف رقم 1.11.170 بتاريخ 27 من ذي القعدة 1432 (25 أكتوبر2011)";
        let days = |s: &str| {
            crate::adala_arabic_days(s, 2026)
                .collect::<Vec<_>>()
                .into_iter()
        };
        assert_eq!(
            adala_dated(&act("DECRET", "514-65"), 2026, days(amended)),
            None
        );
        let visas = "مرسوم رقم 2.69.319 صادر في 2 ربيع الأول 1389\n\
            بناء على الظهير الشريف رقم 1.58.008 بتاريخ 4 شعبان 1377 (24 فبراير 1958)؛\n\
            وحرر بالرباط في 2 ربيع الأول 1389 (19 ماي 1969).";
        assert_eq!(
            adala_dated(&act("DECRET", "2-69-319"), 2026, days(visas)).as_deref(),
            Some("1969-05-19")
        );
        assert_eq!(
            adala_dated(
                &act("LOI", "9-88"),
                2026,
                ["1992-12-25".to_string()].into_iter()
            )
            .as_deref(),
            Some("1992-12-25")
        );
        assert_eq!(
            adala_dated(
                &act("DAHIR", "1-10-187"),
                2026,
                ["2606-12-04".to_string()].into_iter()
            ),
            None
        );
        let code = AdalaIdentity {
            code: "CODE-PENAL".to_string(),
            nature: "CODE",
            number: None,
        };
        assert_eq!(
            adala_dated(&code, 2026, days(amended)).as_deref(),
            Some("1957-09-27")
        );
    }
}
