//! The United Nations treaty bodies' views and decisions on communications, and the Working Group
//! on Arbitrary Detention's opinions, from the UN Digital Library's records and their files.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use regex::Regex;
use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_core::error::{CoreError, Result};

use crate::build_source_fields;
use crate::european::extract_sections_europe;
use crate::reflow::reflow_page_text;

pub const ONU_TYPE: &str = "ONU";
const WGAD: &str = "onu_wgad";
const TEXT_FLOOR: usize = 400;

/// A body the library files documents of: its court, its names, the symbol its documents start
/// with, and the year the library's first one bears.
#[derive(Debug, PartialEq, Eq)]
pub struct UnBody {
    pub code: &'static str,
    pub label: &'static str,
    pub nl: &'static str,
    pub de: &'static str,
    pub symbol: &'static str,
    pub since: i16,
}

impl UnBody {
    /// The library's query for the documents of `year`: the year a committee's document was
    /// issued, the year a WGAD opinion's symbol carries.
    pub fn query(&self, year: i16) -> String {
        if self.code == WGAD {
            format!("191__a:{}{year}/*", self.symbol)
        } else {
            format!("191__a:{}*/D/* and 269__a:{year}*", self.symbol)
        }
    }
}

pub const UN_BODIES: [UnBody; 9] = [
    UnBody {
        code: "onu_ccpr",
        label: "Comité des droits de l'homme",
        nl: "VN-Mensenrechtencomité",
        de: "UN-Menschenrechtsausschuss",
        symbol: "CCPR/C/",
        since: 1992,
    },
    UnBody {
        code: "onu_cat",
        label: "Comité contre la torture",
        nl: "VN-Comité tegen Foltering",
        de: "UN-Ausschuss gegen Folter",
        symbol: "CAT/C/",
        since: 1997,
    },
    UnBody {
        code: "onu_cerd",
        label: "Comité pour l'élimination de la discrimination raciale",
        nl: "VN-Comité voor de uitbanning van rassendiscriminatie",
        de: "UN-Ausschuss für die Beseitigung der Rassendiskriminierung",
        symbol: "CERD/C/",
        since: 1998,
    },
    UnBody {
        code: "onu_cedaw",
        label: "Comité pour l'élimination de la discrimination à l'égard des femmes",
        nl: "VN-Comité voor de uitbanning van discriminatie van vrouwen",
        de: "UN-Ausschuss für die Beseitigung der Diskriminierung der Frau",
        symbol: "CEDAW/C/",
        since: 2007,
    },
    UnBody {
        code: "onu_crpd",
        label: "Comité des droits des personnes handicapées",
        nl: "VN-Comité voor de rechten van personen met een handicap",
        de: "UN-Ausschuss für die Rechte von Menschen mit Behinderungen",
        symbol: "CRPD/C/",
        since: 2012,
    },
    UnBody {
        code: "onu_ced",
        label: "Comité des disparitions forcées",
        nl: "VN-Comité inzake gedwongen verdwijningen",
        de: "UN-Ausschuss gegen das Verschwindenlassen",
        symbol: "CED/C/",
        since: 2015,
    },
    UnBody {
        code: "onu_cescr",
        label: "Comité des droits économiques, sociaux et culturels",
        nl: "VN-Comité voor economische, sociale en culturele rechten",
        de: "UN-Ausschuss für wirtschaftliche, soziale und kulturelle Rechte",
        symbol: "E/C.12/",
        since: 2014,
    },
    UnBody {
        code: "onu_crc",
        label: "Comité des droits de l'enfant",
        nl: "VN-Kinderrechtencomité",
        de: "UN-Ausschuss für die Rechte des Kindes",
        symbol: "CRC/C/",
        since: 2015,
    },
    UnBody {
        code: WGAD,
        label: "Groupe de travail sur la détention arbitraire",
        nl: "VN-Werkgroep inzake willekeurige detentie",
        de: "UN-Arbeitsgruppe für willkürliche Inhaftierungen",
        symbol: "A/HRC/WGAD/",
        since: 2010,
    },
];

/// The court code of the body named `label`.
pub fn un_body_code(label: &str) -> Option<&'static str> {
    UN_BODIES.iter().find(|b| b.label == label).map(|b| b.code)
}

/// The Dutch and German names of the bodies.
pub fn un_names() -> Vec<(&'static str, Value)> {
    UN_BODIES
        .iter()
        .map(|b| {
            (
                b.code,
                json!({ "nl": { "name": b.nl }, "de": { "name": b.de } }),
            )
        })
        .collect()
}

/// One record of the library: its number, then each data field's tag and subfields in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MarcRecord {
    pub id: String,
    pub fields: Vec<(String, Vec<(String, String)>)>,
}

impl MarcRecord {
    fn values<'a>(
        &'a self,
        tag: &'static str,
        code: &'static str,
    ) -> impl Iterator<Item = &'a str> + 'a {
        self.fields
            .iter()
            .filter(move |(t, _)| t == tag)
            .flat_map(move |(_, subfields)| {
                subfields
                    .iter()
                    .filter(move |(c, _)| c == code)
                    .map(|(_, v)| v.as_str())
            })
    }

    fn value(&self, tag: &'static str, code: &'static str) -> Option<&str> {
        self.values(tag, code).next()
    }
}

fn attr(e: &BytesStart<'_>, name: &str) -> std::result::Result<String, String> {
    let a = e
        .try_get_attribute(name)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("MARC XML: a field without its {name}"))?;
    Ok(a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
        .map_err(|e| e.to_string())?
        .into_owned())
}

/// The records of one MARCXML search page.
pub fn undl_records(xml: &str) -> std::result::Result<Vec<MarcRecord>, String> {
    let mut reader = Reader::from_str(xml);
    let mut records = Vec::new();
    let mut record: Option<MarcRecord> = None;
    let mut code = String::new();
    let mut control = false;
    let mut text = String::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("MARC XML at byte {}: {e}", reader.buffer_position()))?;
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                b"record" => record = Some(MarcRecord::default()),
                b"controlfield" => {
                    control = attr(&e, "tag")? == "001";
                    text.clear();
                }
                b"datafield" => {
                    if let Some(r) = record.as_mut() {
                        r.fields.push((attr(&e, "tag")?, Vec::new()));
                    }
                }
                b"subfield" => {
                    code = attr(&e, "code")?;
                    text.clear();
                }
                _ => {}
            },
            Event::Text(t) => text.push_str(&t.xml10_content().map_err(|e| e.to_string())?),
            Event::GeneralRef(r) => match r.resolve_char_ref().map_err(|e| e.to_string())? {
                Some(c) => text.push(c),
                None => {
                    let name = r.decode().map_err(|e| e.to_string())?;
                    text.push(match name.as_ref() {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        other => return Err(format!("MARC XML: undeclared entity &{other};")),
                    });
                }
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"record" => records.extend(record.take()),
                b"controlfield" if control => {
                    if let Some(r) = record.as_mut() {
                        r.id = text.trim().to_string();
                    }
                }
                b"subfield" => {
                    if let Some((_, subfields)) = record.as_mut().and_then(|r| r.fields.last_mut())
                    {
                        subfields.push((std::mem::take(&mut code), text.trim().to_string()));
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(records)
}

/// A document the library holds in French or in English.
#[derive(Debug, Clone, PartialEq)]
pub struct UnDocument {
    pub body: &'static UnBody,
    pub record: String,
    /// The symbol without its revision, the document's key.
    pub key: String,
    pub revision: u32,
    pub symbols: Vec<String>,
    pub title: String,
    pub issued: Option<String>,
    /// The day the record's note says the body adopted it.
    pub adopted: Option<String>,
    /// The PDF of each language, French first.
    pub files: Vec<(&'static str, String)>,
}

/// Why a record gives no document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UnSkip {
    /// A corrigendum or an addendum.
    Correction,
    /// A symbol of no body's communications.
    Unplaced,
    /// No French nor English PDF.
    NoFile,
    /// An older revision of a document the listing holds.
    Revised,
}

static REVISION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/Rev\.(\d+)$").unwrap());
static NOTE_ADOPTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Adopted (?:on )?(\d{1,2} [A-Za-z]+\.? \d{4})").unwrap());

fn body_of(symbol: &str) -> Option<&'static UnBody> {
    UN_BODIES.iter().find(|b| {
        symbol.starts_with(b.symbol) && (b.code == WGAD || symbol[b.symbol.len()..].contains("/D/"))
    })
}

/// The document a record files, or why it files none.
pub fn un_document(record: &MarcRecord) -> std::result::Result<UnDocument, UnSkip> {
    let symbols: Vec<String> = record.values("191", "a").map(str::to_string).collect();
    let first = symbols.first().ok_or(UnSkip::Unplaced)?;
    if first.contains("/Corr.") || first.contains("/Add.") {
        return Err(UnSkip::Correction);
    }
    let body = body_of(first).ok_or(UnSkip::Unplaced)?;
    let (key, revision) = match REVISION.captures(first) {
        Some(c) => (
            first[..c.get(0).expect("the whole match").start()].to_string(),
            c[1].parse().unwrap_or(0),
        ),
        None => (first.clone(), 0),
    };
    let mut files: Vec<(&'static str, String)> = Vec::new();
    for (lang, label) in [("fr", "Français"), ("en", "English")] {
        let pdf = record
            .fields
            .iter()
            .filter(|(tag, subfields)| {
                tag == "856" && subfields.iter().any(|(c, v)| c == "y" && v == label)
            })
            .find_map(|(_, subfields)| {
                subfields
                    .iter()
                    .find(|(c, v)| c == "u" && v.to_ascii_lowercase().ends_with(".pdf"))
                    .map(|(_, v)| v.clone())
            });
        files.extend(pdf.map(|url| (lang, url)));
    }
    if files.is_empty() {
        return Err(UnSkip::NoFile);
    }
    let title = [record.value("245", "a"), record.value("245", "b")]
        .into_iter()
        .flatten()
        .map(|t| t.trim().trim_end_matches([':', '/']).trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" : ");
    Ok(UnDocument {
        body,
        record: record.id.clone(),
        key,
        revision,
        symbols,
        title,
        issued: record
            .value("269", "a")
            .filter(|d| d.len() >= 10)
            .map(|d| d[..10].to_string()),
        adopted: record
            .values("500", "a")
            .find_map(|n| NOTE_ADOPTED.captures(n.trim()))
            .and_then(|c| day_of(&c[1])),
        files,
    })
}

/// The documents of a listing, each key once at its latest revision, and the records left out.
pub fn un_documents(records: &[MarcRecord]) -> (Vec<UnDocument>, BTreeMap<UnSkip, usize>) {
    let rank = |d: &UnDocument| (d.revision, d.record.parse::<u64>().unwrap_or(0));
    let mut kept: BTreeMap<String, UnDocument> = BTreeMap::new();
    let mut skipped: BTreeMap<UnSkip, usize> = BTreeMap::new();
    for record in records {
        match un_document(record) {
            Ok(document) => {
                let held = kept.get(&document.key).map(rank);
                if held.is_some() {
                    *skipped.entry(UnSkip::Revised).or_default() += 1;
                }
                if held.is_none_or(|held| held < rank(&document)) {
                    kept.insert(document.key.clone(), document);
                }
            }
            Err(skip) => *skipped.entry(skip).or_default() += 1,
        }
    }
    (kept.into_values().collect(), skipped)
}

/// The provenance of a document's text in `lang`, `undl/CCPR/C/139/D/3244/2018/fr`.
pub fn un_source_uid(key: &str, lang: &str) -> String {
    format!("undl/{key}/{lang}")
}

static SPAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)/(\d{4})\s*-\s*(\d+)/(\d{4})$").unwrap());
static RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)\s*-\s*(\d+)$").unwrap());
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{1,5}/\d{4})\b").unwrap());

/// The communications a symbol's tail numbers, a bare number taking the year that follows it:
/// `1209,1231/2003&1241/2004`, `825-828/1998`, `2538/2015-2539/2015`.
fn communications(tail: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut year: Option<String> = None;
    for group in tail.split(['&', ',']).map(str::trim).rev() {
        let mut parts: Vec<(String, Option<String>)> = Vec::new();
        match SPAN.captures(group) {
            Some(c) if c[2] == c[4] => {
                parts.push((format!("{}-{}", &c[1], &c[3]), Some(c[2].into())))
            }
            Some(c) => {
                parts.push((c[3].to_string(), Some(c[4].into())));
                parts.push((c[1].to_string(), Some(c[2].into())));
            }
            None => match group.split_once('/') {
                Some((numbers, y)) => parts.push((numbers.trim().into(), Some(y.trim().into()))),
                None if !group.is_empty() => parts.push((group.into(), None)),
                None => {}
            },
        }
        for (numbers, own) in parts {
            if own.is_some() {
                year = own;
            }
            let Some(year) = &year else {
                continue;
            };
            let spread: Vec<String> = match RANGE.captures(&numbers) {
                Some(c) => {
                    let (from, to): (u32, u32) =
                        (c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0));
                    if to >= from && to - from < 50 {
                        (from..=to).map(|n| n.to_string()).collect()
                    } else {
                        vec![numbers.clone()]
                    }
                }
                None => vec![numbers.clone()],
            };
            out.extend(spread.into_iter().rev().map(|n| format!("{n}/{year}")));
        }
    }
    out.reverse();
    out
}

/// The numbers a document rules on: the communications its symbols name (`3244/2018`) or the
/// opinion's number (`33/2023`).
fn document_dockets(document: &UnDocument) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for symbol in &document.symbols {
        let symbol = REVISION.replace(symbol, "");
        let Some(tail) = symbol.strip_prefix(document.body.symbol) else {
            continue;
        };
        if document.body.code == WGAD {
            if let Some((year, number)) = tail.split_once('/') {
                out.push(format!("{number}/{year}"));
            }
            continue;
        }
        let Some((_, tail)) = tail.split_once("/D/") else {
            continue;
        };
        let tail = tail.split(" (").next().unwrap_or(tail);
        if tail.starts_with("J/") {
            out.extend(
                NUMBERED
                    .captures_iter(&document.title)
                    .map(|c| c[1].to_string()),
            );
        } else {
            out.extend(communications(tail.trim_start_matches("R.")));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|d| seen.insert(d.clone()));
    out
}

static JOB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:GE\.\d{2}-\d{4,6}\s*(?:\([A-Z]\))?(?:\s+\d{6})*|\d{6}(?:\s+\d{6})*|\*\d{6,}\*)$",
    )
    .unwrap()
});

/// A file's text as `pdftotext` reads it, without the job numbers its pages carry, in paragraphs.
fn un_text(raw: &str) -> String {
    let kept: Vec<&str> = raw
        .split('\n')
        .filter(|line| !JOB.is_match(line.trim()))
        .collect();
    reflow_page_text(&kept.join("\n"))
}

const MONTHS: [&str; 24] = [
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
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
static DAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(\d{1,2})(?:er)?\s+([a-zéû]+)\.?\s+(\d{4})\b").unwrap());

/// The first day `text` writes in French or in English, ISO.
fn day_of(text: &str) -> Option<String> {
    DAY.captures_iter(text).find_map(|c| {
        let name = c[2].to_lowercase();
        let month = MONTHS
            .iter()
            .position(|m| *m == name || (name.len() >= 3 && m.starts_with(&name)))
            .map(|i| i % 12 + 1)?;
        let date =
            jiff::civil::Date::new(c[3].parse().ok()?, month as i8, c[1].parse().ok()?).ok()?;
        Some(date.to_string())
    })
}

/// What a document's heading says: who brought the communication, against which state, the day
/// the body adopted it, the language it was written in.
#[derive(Debug, Default, PartialEq)]
struct Heading {
    author: Option<String>,
    state: Option<String>,
    adopted: Option<String>,
    original: Option<&'static str>,
}

static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(communication (?:soumise|présentée) par|communication submitted by|(?:requête|plainte|complaint|petition) (?:soumise |présentée |submitted )?(?:par|by)|présentée par|submitted by|au nom de|on behalf of|victimes?(?:\(s\))? présumées?(?:\(s\))?|alleged victims?(?:\(s\))?|état partie|etat partie|state party|date [^:]{2,60}?|références|document references|objet|subject matter|questions? (?:de procédure|de fond)|question\(s\) (?:de procédure|de fond)|procedural issues?|substantive issues?|articles? (?:du|de la|of the)[^:]{0,40}?)\s*(?::\s*(.*))?$",
    )
    .unwrap()
});
static ADOPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^date (?:des constatations|de l['’]adoption|d['’]adoption|de la (?:présente )?décision$|of adoption|of (?:the )?(?:present )?decision$|of views)").unwrap()
});
static ORIGINAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^original\s*:\s*(\w+)").unwrap());
static BODY_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^1\.(?:\s|$)").unwrap());
static ADOPTED_BRACKET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:Adopté|Adoptée|Adopted)(?: le| on)? ([^\]]{6,30})\]").unwrap()
});

fn read_heading(raw: &str) -> Heading {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut open: Option<(String, String)> = None;
    for line in raw.lines().map(str::trim).take(400) {
        if BODY_START.is_match(line) {
            break;
        }
        if let Some(c) = LABEL.captures(line) {
            found.extend(open.take());
            open = Some((
                c[1].to_lowercase(),
                c.get(2).map_or("", |m| m.as_str()).to_string(),
            ));
            continue;
        }
        if line.is_empty() || line.starts_with('*') {
            if open.as_ref().is_some_and(|(_, v)| !v.is_empty()) {
                found.extend(open.take());
            }
            continue;
        }
        if let Some((_, value)) = open.as_mut() {
            if !value.is_empty() {
                value.push(' ');
            }
            value.push_str(line);
        }
    }
    found.extend(open);
    let value = |test: &dyn Fn(&str) -> bool| {
        found
            .iter()
            .find(|(label, value)| test(label) && !value.trim().is_empty())
            .map(|(_, value)| value.trim().to_string())
    };
    let author = value(&|l: &str| l.ends_with(" par") || l.ends_with(" by"))
        .map(|a| a.split(" (").next().unwrap_or(&a).trim().to_string());
    let state = value(&|l: &str| l.contains("partie") || l.contains("party"));
    let adopted = value(&|l: &str| ADOPTION.is_match(l))
        .and_then(|v| day_of(&v))
        .or_else(|| {
            ADOPTED_BRACKET
                .captures_iter(raw)
                .last()
                .and_then(|c| day_of(&c[1]))
        });
    let original = ORIGINAL
        .captures(raw)
        .and_then(|c| match c[1].to_lowercase().as_str() {
            "français" | "francais" | "french" => Some("fr"),
            "anglais" | "english" => Some("en"),
            "espagnol" | "spanish" => Some("es"),
            "russe" | "russian" => Some("ru"),
            "arabe" | "arabic" => Some("ar"),
            "chinois" | "chinese" => Some("zh"),
            _ => None,
        });
    Heading {
        author,
        state,
        adopted,
        original,
    }
}

static WGAD_CASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)(?:avis|opinion)\s+n[o°]\.?\s*\d+/\d{4},?\s+(?:concernant|concerning)\s+(.{3,240}?)\s*\(([^()]{3,80})\)")
        .unwrap()
});
static WGAD_OLD_STATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^No\.?\s*\d+/\d{4}\s*\(([^()]{3,80})\)").unwrap());
static WGAD_OLD_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^(?:concernant|concerning)\s*:?\s*(.{3,240})$").unwrap());

/// The parties a document names: the author against the state party, or the people an opinion
/// concerns and their state.
fn case_name(body: &UnBody, raw: &str, heading: &Heading, lang: &str) -> Option<String> {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    if body.code == WGAD {
        let head: String = raw.chars().take(3_000).collect();
        let (name, state) = match WGAD_CASE.captures(&head) {
            Some(c) => (squeeze(&c[1]), squeeze(&c[2])),
            None => (
                squeeze(&WGAD_OLD_NAME.captures(&head)?[1]),
                squeeze(&WGAD_OLD_STATE.captures(&head)?[1]),
            ),
        };
        return Some(format!("{name} ({state})"));
    }
    let author = squeeze(heading.author.as_deref()?);
    let state = squeeze(heading.state.as_deref()?);
    let against = if lang == "fr" { "c." } else { "v." };
    Some(format!("{author} {against} {state}"))
}

/// What a document is, from the words heading it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Views,
    Decision,
    Opinion,
}

static KIND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(constatations|views|opinion adopt\w*|décisions?|decisions?)\b").unwrap()
});

fn document_kind(body: &UnBody, text: &str) -> Kind {
    if body.code == WGAD {
        return Kind::Opinion;
    }
    let head: String = text.chars().take(1_500).collect();
    match KIND.captures(&head).map(|c| c[1].to_lowercase()) {
        Some(word) if word.starts_with('d') => Kind::Decision,
        _ => Kind::Views,
    }
}

static SEPARATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^(?:annexe?\s+)?(?:[IVX]+\s+)?(?:(?:individual|joint|separate|dissenting|concurring|partly dissenting|partially dissenting) opinion|opinion (?:individuelle|conjointe|séparée|dissidente|concordante|commune))")
        .unwrap()
});
static OPERATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)(agissant (?:en vertu|au titre)|est d['’]avis que|estime que les faits|constate que les faits|conclut que les faits|décide\s*:|décide donc|décide que|décide de (?:cesser|mettre fin|classer)|a décidé de (?:cesser|mettre fin)|rend l['’]avis suivant|avis et recommandations|^dispositif\s*$|acting under|is of the view|is of the opinion|finds that the facts|considers that the facts|concludes that the facts|decides\s*:|therefore decides|decides that|decided to discontinue|decides to discontinue|decides to file|renders the following opinion|^disposition\s*$)")
        .unwrap()
});
static DISCONTINUED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(cesser l['’]examen|mettre fin à l['’]examen|classer l['’]affaire|discontinue|to file the case|decided to file)").unwrap()
});
static INADMISSIBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(irrecevable|inadmissible)").unwrap());
static ADMISSIBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\brecevable|\badmissible)").unwrap());
static NO_VIOLATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(ne (?:font|fait|permettent|permet|révèlent|révèle) pas apparaître(?: de| une| d['’]une)? violations?|ne (?:font|fait|révèlent|révèle) apparaître aucune violation|ne permet(?:tent)? pas de conclure (?:à|qu['’]il y a eu) (?:une )?violation|ne constitu\w* pas (?:une |de )?(?:violation|manquement)|n['’](?:est|était) pas arbitraire|(?:do|does|did|would|will) not (?:disclose|reveal|show|constitute)(?: a| any)? (?:violations?|breach)|no violation|not (?:disclose|reveal) any violation|(?:is|was) not arbitrary)")
        .unwrap()
});
static VIOLATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(apparaître (?:une |des )?violations?|constitu\w* (?:une |des |a |an )?(?:violations?|breach|manquement)|a violé|ont été violés|a manqué (?:aux|à ses) obligations|(?:disclose|reveal|show)s? (?:a |an )?(?:\w+ )?violations?|(?:has|have) (?:been )?violated|failed to (?:fulfil|comply with|meet) its obligations|(?:est|était) arbitraire|(?:is|was) arbitrary)")
        .unwrap()
});

fn on_merits(window: &str) -> Option<&'static str> {
    let positive = NO_VIOLATION.replace_all(window, "");
    if VIOLATION.is_match(&positive) {
        Some("Violation")
    } else if NO_VIOLATION.is_match(window) {
        Some("Non-violation")
    } else {
        None
    }
}

fn outcome_of(kind: Kind, window: &str) -> Option<&'static str> {
    if DISCONTINUED.is_match(window) {
        return Some("Radiation");
    }
    let inadmissible = || INADMISSIBLE.is_match(window).then_some("Irrecevable");
    match kind {
        Kind::Decision => inadmissible()
            .or_else(|| on_merits(window))
            .or_else(|| ADMISSIBLE.is_match(window).then_some("Recevable")),
        Kind::Views => on_merits(window).or_else(inadmissible),
        Kind::Opinion => on_merits(window),
    }
}

/// The outcome a text states, read after the body's operative words from the last back, ahead
/// of any separate opinion.
fn stated_outcome(kind: Kind, text: &str) -> Option<&'static str> {
    let end = SEPARATE
        .find_iter(text)
        .map(|m| m.start())
        .find(|at| OPERATIVE.is_match(&text[..*at]))
        .unwrap_or(text.len());
    let anchors: Vec<usize> = OPERATIVE
        .find_iter(&text[..end])
        .map(|m| m.start())
        .collect();
    anchors.iter().rev().find_map(|at| {
        let window: String = text[*at..end].chars().take(900).collect();
        outcome_of(kind, &window)
    })
}

pub struct UnParsed {
    pub decision: Decision,
    pub source_fields: Value,
}

/// A document's texts, `(lang, pdftotext output)` French first, each a decision text when it
/// holds one; all share the day, the numbers and the outcome the original's text states.
pub fn parse_un_document(
    document: &UnDocument,
    texts: &[(&'static str, String)],
) -> Result<Vec<UnParsed>> {
    let read: Vec<(&'static str, String, Heading, &str)> = texts
        .iter()
        .map(|(lang, raw)| (*lang, un_text(raw), read_heading(raw), raw.as_str()))
        .filter(|(_, text, _, _)| text.chars().count() >= TEXT_FLOOR)
        .collect();
    let original = read.iter().find_map(|(_, _, h, _)| h.original);
    let Some(leading) = read
        .iter()
        .find(|(lang, ..)| Some(*lang) == original)
        .or_else(|| read.iter().find(|(lang, ..)| *lang == "en"))
        .or(read.first())
    else {
        return Err(CoreError::Xml(format!(
            "undl {}: no decision text",
            document.key
        )));
    };
    let kind = document_kind(document.body, &leading.1);
    let outcome = stated_outcome(kind, &leading.1);
    let (date, date_from) = match leading
        .2
        .adopted
        .clone()
        .or_else(|| read.iter().find_map(|(_, _, h, _)| h.adopted.clone()))
    {
        Some(day) => (Some(day), "text"),
        None => match &document.adopted {
            Some(day) => (Some(day.clone()), "note"),
            None => (document.issued.clone(), "issued"),
        },
    };
    let dockets = document_dockets(document);
    let mut out = Vec::with_capacity(read.len());
    for (lang, text, heading, raw) in &read {
        let file = document
            .files
            .iter()
            .find(|(l, _)| l == lang)
            .map(|(_, url)| url.as_str());
        let mut fields = json!({
            "record": document.record,
            "symbol": document.key,
            "symbols": document.symbols,
            "revision": document.revision,
            "body": document.body.code,
            "kind": match kind {
                Kind::Views => "views",
                Kind::Decision => "decision",
                Kind::Opinion => "opinion",
            },
            "title": document.title,
            "date": date,
            "date_from": date_from,
            "issued": document.issued,
            "dockets": dockets,
            "author": heading.author,
            "state": heading.state,
            "case_name": case_name(document.body, raw, heading, lang),
            "outcome": outcome,
            "original": original,
            "lang": if *lang == "fr" { "fra" } else { "eng" },
            "file": file,
            "url_site": format!("https://digitallibrary.un.org/record/{}?ln={lang}", document.record),
        });
        let uid = un_source_uid(&document.key, lang);
        let parsed = decision_of(&uid, &fields, text);
        if let Some(sections) = build_source_fields(&json!({}), &parsed.sections).get("sections") {
            fields["sections"] = sections.clone();
        }
        out.push(UnParsed {
            decision: parsed,
            source_fields: fields,
        });
    }
    Ok(out)
}

fn decision_of(source_uid: &str, fields: &Value, full_text: &str) -> Decision {
    let dockets: Vec<String> = fields["dockets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let body = UN_BODIES
        .iter()
        .find(|b| fields["body"].as_str() == Some(b.code))
        .unwrap_or_else(|| panic!("{source_uid}: no United Nations body {}", fields["body"]));
    Decision {
        source_uid: source_uid.to_string(),
        member_name: fields["symbol"].as_str().unwrap_or_default().to_string(),
        ecli: None,
        jurisdiction_source_code: Some(body.code.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(body.label.to_string()),
        jurisdiction_type: Some(ONU_TYPE.to_string()),
        jurisdiction_location: None,
        numero_dossier: dockets.first().cloned(),
        numero_dossiers: (!dockets.is_empty()).then_some(dockets),
        numero_role: None,
        date_lecture: fields["date"].as_str().map(str::to_string),
        date_audience: None,
        date_mise_jour: None,
        formation: None,
        type_decision: None,
        type_recours: None,
        solution: fields["outcome"].as_str().map(str::to_string),
        publication_codes: Vec::new(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: full_text.to_string(),
        texte_integral_clean: full_text.to_string(),
        sections: extract_sections_europe(full_text),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

pub(crate) fn source_uid_is_undl(source_uid: &str) -> bool {
    source_uid.starts_with("undl/")
}

/// Branch of [`crate::FromSourceFields`] for `undl/`, on what the parse stored.
pub(crate) fn from_source_fields_undl(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    decision_of(source_uid, source_fields, full_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<collection xmlns="http://www.loc.gov/MARC21/slim">
<record>
  <controlfield tag="001">100</controlfield>
  <datafield tag="191" ind1=" " ind2=" "><subfield code="a">CCPR/C/80/D/1209,1231/2003&amp;1241/2004</subfield></datafield>
  <datafield tag="245" ind1=" " ind2=" "><subfield code="a">Views :</subfield><subfield code="b">communications nos. 1209/2003, 1231/2003 and 1241/2004 /</subfield></datafield>
  <datafield tag="269" ind1=" " ind2=" "><subfield code="a">2004-04-20</subfield></datafield>
  <datafield tag="856" ind1="4" ind2=" "><subfield code="u">https://digitallibrary.un.org/record/100/files/CCPR_C_80_D_1209-EN.pdf</subfield><subfield code="y">English</subfield></datafield>
</record>
<record>
  <controlfield tag="001">300</controlfield>
  <datafield tag="191" ind1=" " ind2=" "><subfield code="a">CCPR/C/80/D/1209,1231/2003&amp;1241/2004/Rev.1</subfield></datafield>
  <datafield tag="245" ind1=" " ind2=" "><subfield code="a">Views</subfield></datafield>
  <datafield tag="269" ind1=" " ind2=" "><subfield code="a">2004-06-02</subfield></datafield>
  <datafield tag="500" ind1=" " ind2=" "><subfield code="a">Adopted on 2 Apr. 2004.</subfield></datafield>
  <datafield tag="856" ind1="4" ind2=" "><subfield code="u">https://digitallibrary.un.org/record/300/files/CCPR_C_80_D_1209_Rev.1-EN.pdf</subfield><subfield code="y">English</subfield></datafield>
  <datafield tag="856" ind1="4" ind2=" "><subfield code="u">https://digitallibrary.un.org/record/300/files/CCPR_C_80_D_1209_Rev.1-FR.pdf</subfield><subfield code="y">Français</subfield></datafield>
</record>
<record>
  <controlfield tag="001">400</controlfield>
  <datafield tag="191" ind1=" " ind2=" "><subfield code="a">CCPR/C/80/D/1209,1231/2003&amp;1241/2004/Corr.1</subfield></datafield>
  <datafield tag="856" ind1="4" ind2=" "><subfield code="u">https://digitallibrary.un.org/record/400/files/CORR-EN.pdf</subfield><subfield code="y">English</subfield></datafield>
</record>
<record>
  <controlfield tag="001">500</controlfield>
  <datafield tag="191" ind1=" " ind2=" "><subfield code="a">A/HRC/WGAD/2023/33</subfield></datafield>
  <datafield tag="856" ind1="4" ind2=" "><subfield code="u">https://digitallibrary.un.org/record/500/files/A_HRC_WGAD_2023_33-AR.pdf</subfield><subfield code="y">Arabic</subfield></datafield>
</record>
</collection>"#;

    #[test]
    fn a_listing_keeps_each_document_once_at_its_latest_revision() {
        let records = undl_records(LISTING).unwrap();
        let (documents, skipped) = un_documents(&records);
        assert_eq!(documents.len(), 1);
        let d = &documents[0];
        assert_eq!(d.key, "CCPR/C/80/D/1209,1231/2003&1241/2004");
        assert_eq!((d.record.as_str(), d.revision), ("300", 1));
        assert_eq!(d.adopted.as_deref(), Some("2004-04-02"));
        assert_eq!(
            d.files.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
            ["fr", "en"]
        );
        assert_eq!(document_dockets(d), ["1209/2003", "1231/2003", "1241/2004"]);
        assert_eq!(
            skipped,
            BTreeMap::from([
                (UnSkip::Correction, 1),
                (UnSkip::NoFile, 1),
                (UnSkip::Revised, 1)
            ])
        );
    }

    #[test]
    fn a_symbol_tail_numbers_its_communications() {
        assert_eq!(communications("3244/2018"), ["3244/2018"]);
        assert_eq!(
            communications("825-828/1998"),
            ["825/1998", "826/1998", "827/1998", "828/1998"]
        );
        assert_eq!(
            communications("2538/2015-2539/2015"),
            ["2538/2015", "2539/2015"]
        );
        assert_eq!(
            communications("2999/2017-12/2018"),
            ["2999/2017", "12/2018"]
        );
        assert_eq!(
            communications("1209,1231/2003&1241/2004"),
            ["1209/2003", "1231/2003", "1241/2004"]
        );
    }

    #[test]
    fn an_opinion_is_numbered_by_its_symbol() {
        let record = MarcRecord {
            id: "500".into(),
            fields: vec![
                (
                    "191".into(),
                    vec![("a".into(), "A/HRC/WGAD/2023/33".into())],
                ),
                (
                    "856".into(),
                    vec![
                        (
                            "u".into(),
                            "https://x/files/A_HRC_WGAD_2023_33-FR.pdf".into(),
                        ),
                        ("y".into(), "Français".into()),
                    ],
                ),
            ],
        };
        let document = un_document(&record).unwrap();
        assert_eq!(document.body.code, WGAD);
        assert_eq!(document_dockets(&document), ["33/2023"]);
    }

    #[test]
    fn a_heading_names_the_parties_the_day_and_the_original() {
        let raw = "Nations Unies\nCCPR/C/139/D/3244/2018\nDistr. générale\n12 janvier 2024\nFrançais\nOriginal : anglais\n\nComité des droits de l'homme\nConstatations adoptées par le Comité au titre de l'article 5 (par. 4) du Protocole facultatif, concernant la communication no 3244/2018*, **\n\nCommunication soumise par :\nA. B. (représenté par un conseil,\nC. D.)\n\nVictime(s) présumée(s) :\nL'auteur\n\nÉtat partie :\nFédération de Russie\n\nDate de la communication :\n4 juin 2018 (date de la lettre initiale)\n\nDate des constatations :\n17 octobre 2023\n\n1. L'auteur de la communication est A. B.\n";
        let heading = read_heading(raw);
        assert_eq!(
            heading,
            Heading {
                author: Some("A. B.".into()),
                state: Some("Fédération de Russie".into()),
                adopted: Some("2023-10-17".into()),
                original: Some("en"),
            }
        );
        assert_eq!(
            case_name(&UN_BODIES[0], raw, &heading, "fr").as_deref(),
            Some("A. B. c. Fédération de Russie")
        );
        let late = "Decision adopted by the Committee\n\nSubmitted by: E. F.\nState party: Canada\n\n1. The author.\n[Adopted on 1 March 2022]";
        assert_eq!(read_heading(late).adopted.as_deref(), Some("2022-03-01"));
    }

    #[test]
    fn the_outcome_is_the_body_s_not_a_dissent_s() {
        let views = "Constatations adoptées par le Comité\n9. Le Comité, agissant en vertu du paragraphe 4 de l'article 5 du Protocole facultatif, constate que les faits dont il est saisi ne font pas apparaître de violation de l'article 14 du Pacte.\nAnnexe\nOpinion individuelle (dissidente) de M. X\n1. Contrairement à la majorité, j'estime que les faits font apparaître une violation de l'article 14.";
        assert_eq!(stated_outcome(Kind::Views, views), Some("Non-violation"));
        let found = "Views adopted by the Committee\n10. The Committee, acting under article 5 (4) of the Optional Protocol, is of the view that the facts before it disclose a violation by the State party of article 7 of the Covenant.";
        assert_eq!(stated_outcome(Kind::Views, found), Some("Violation"));
        let refused = "Décision concernant la recevabilité\n7. En conséquence, le Comité décide :\na) Que la communication est irrecevable en vertu de l'article 2 du Protocole facultatif;";
        assert_eq!(stated_outcome(Kind::Decision, refused), Some("Irrecevable"));
        let dropped =
            "Décision\n3. Le Comité décide de cesser l'examen de la communication no 2800/2016.";
        assert_eq!(stated_outcome(Kind::Decision, dropped), Some("Radiation"));
        let opinion = "Avis adopté par le Groupe de travail\n90. Compte tenu de ce qui précède, le Groupe de travail rend l'avis suivant :\nLa privation de liberté de M. X, en ce qu'elle est contraire aux articles 9 et 10, est arbitraire.";
        assert_eq!(stated_outcome(Kind::Opinion, opinion), Some("Violation"));
    }
}
