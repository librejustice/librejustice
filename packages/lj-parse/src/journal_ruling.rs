//! The rulings a journal prints: whether an act settles a case, of which court and kind, read
//! off its issuer and the verb of its title, and the decision it makes.

use std::sync::LazyLock;

use jiff::civil::Date;
use jiff::ToSpan;
use lj_core::dates::parse_date_fr;
use lj_core::decision::Decision;
use regex::Regex;
use serde_json::{json, Value};

use crate::extract_sections_xml;

/// A court a journal prints the rulings of, one era of its name.
#[derive(Debug, PartialEq, Eq)]
pub struct JournalCourt {
    pub code: &'static str,
    pub jurisdiction_type: &'static str,
    pub label: &'static str,
    pattern: &'static str,
}

const fn court(
    code: &'static str,
    jurisdiction_type: &'static str,
    label: &'static str,
    pattern: &'static str,
) -> JournalCourt {
    JournalCourt {
        code,
        jurisdiction_type,
        label,
        pattern,
    }
}

/// First match wins: a name that holds another comes before it.
pub const COURTS: [JournalCourt; 15] = [
    court(
        "arcom",
        "ARCOM",
        "Autorité de régulation de la communication audiovisuelle et numérique",
        r"autorit[ée] de r[ée]gulation de la communication audiovisuelle et num[ée]rique|\barcom\b",
    ),
    court(
        "csa",
        "ARCOM",
        "Conseil supérieur de l'audiovisuel",
        r"conseil sup[ée]rieur de l.audiovisuel",
    ),
    court(
        "cre",
        "CRE",
        "Commission de régulation de l'énergie",
        r"comit[ée] de r[èe]glement des diff[ée]rends et des sanctions|commission de r[ée]gulation de l.(?:[ée]nergie|[ée]lectricit[ée])",
    ),
    court(
        "arcep",
        "ARCEP",
        "Autorité de régulation des communications électroniques, des postes et de la distribution de la presse",
        r"autorit[ée] de r[ée]gulation des communications [ée]lectroniques",
    ),
    court(
        "art_telecoms",
        "ARCEP",
        "Autorité de régulation des télécommunications",
        r"autorit[ée] de r[ée]gulation des t[ée]l[ée]communications",
    ),
    court(
        "art",
        "ART",
        "Autorité de régulation des transports",
        r"autorit[ée] de r[ée]gulation des transports",
    ),
    court(
        "arafer",
        "ART",
        "Autorité de régulation des activités ferroviaires et routières",
        r"autorit[ée] de r[ée]gulation des activit[ée]s ferroviaires et routi[eè]res",
    ),
    court(
        "araf",
        "ART",
        "Autorité de régulation des activités ferroviaires",
        r"autorit[ée] de r[ée]gulation des activit[ée]s ferroviaires",
    ),
    court(
        "acpr",
        "ACPR",
        "Autorité de contrôle prudentiel et de résolution",
        r"autorit[ée] de contr[ôo]le prudentiel et de r[ée]solution",
    ),
    court(
        "acp",
        "ACPR",
        "Autorité de contrôle prudentiel",
        r"autorit[ée] de contr[ôo]le prudentiel",
    ),
    court(
        "acam",
        "ACPR",
        "Autorité de contrôle des assurances et des mutuelles",
        r"autorit[ée] de contr[ôo]le des assurances et des mutuelles",
    ),
    court(
        "anj",
        "ANJ",
        "Autorité nationale des jeux",
        r"autorit[ée] nationale des jeux",
    ),
    court(
        "arjel",
        "ANJ",
        "Autorité de régulation des jeux en ligne",
        r"autorit[ée] de r[ée]gulation des jeux en ligne",
    ),
    court(
        "cneser",
        "CNESER",
        "Conseil national de l'enseignement supérieur et de la recherche",
        r"conseil national de l.enseignement sup[ée]rieur et de la recherche|\bcneser\b",
    ),
    court(
        "cse",
        "CSE",
        "Conseil supérieur de l'éducation",
        r"conseil sup[ée]rieur de l.[ée]ducation",
    ),
];

static COURT_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    COURTS
        .iter()
        .map(|c| re(&format!("(?i){}", c.pattern)))
        .collect()
});

/// The court a name designates.
pub fn court_named(name: &str) -> Option<&'static JournalCourt> {
    COURT_PATTERNS
        .iter()
        .position(|p| p.is_match(name))
        .map(|i| &COURTS[i])
}

pub fn court_of_code(code: &str) -> Option<&'static JournalCourt> {
    COURTS.iter().find(|c| c.code == code)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulingKind {
    FormalNotice,
    Sanction,
    Dispute,
}

impl RulingKind {
    pub fn code(self) -> &'static str {
        match self {
            RulingKind::FormalNotice => "formal_notice",
            RulingKind::Sanction => "sanction",
            RulingKind::Dispute => "dispute",
        }
    }

    fn of_code(code: &str) -> Option<RulingKind> {
        [
            RulingKind::FormalNotice,
            RulingKind::Sanction,
            RulingKind::Dispute,
        ]
        .into_iter()
        .find(|k| k.code() == code)
    }

    /// What a reader calls it.
    pub fn label(self) -> &'static str {
        match self {
            RulingKind::FormalNotice => "Mise en demeure",
            RulingKind::Sanction => "Sanction",
            RulingKind::Dispute => "Règlement de différend",
        }
    }
}

/// An act as its journal printed it.
#[derive(Debug, Default)]
pub struct JournalAct<'a> {
    pub journal: &'a str,
    pub title: &'a str,
    /// The authority the journal files the act under (`AUTORITE`).
    pub authority: Option<&'a str>,
    /// The heading of the act's section in its issue's table of contents.
    pub heading: Option<&'a str>,
    /// Its printed text, visas first, without its title.
    pub text: &'a str,
    pub date_texte: Option<Date>,
}

/// One ruling an act prints.
#[derive(Debug, PartialEq)]
pub struct JournalRuling {
    pub court: &'static JournalCourt,
    pub kind: RulingKind,
    pub docket: Option<String>,
    pub date: Date,
    pub text: String,
    /// The day the issuer stops naming the persons it sanctions in this version.
    pub named_until: Option<Date>,
}

/// The fewest non-blank characters a ruling's text holds.
const RULING_FLOOR: usize = 200;
/// A text under this length that sends to its issuer's site prints a summary.
const SUMMARY_CEILING: usize = 3000;
/// A CNESER publication under this length is a convocation or a table.
const CNESER_FLOOR: usize = 1500;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid regex")
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn holds_text(text: &str) -> bool {
    text.chars().filter(|c| !c.is_whitespace()).count() >= RULING_FLOOR
}

/// The natures of the JORF acts the sort reads, the empty one for an act the JO gives none.
pub const JORF_NATURES: [&str; 6] = [
    "DECISION",
    "DELIBERATION",
    "DECISION_EURO",
    "DELIBERATIONEURO",
    "ARRET",
    "",
];

/// The journals whose acts the sort reads.
pub const JOURNALS: [&str; 4] = ["JORF", "BO-ACPR", "BO-ESR", "BO-EDUCATION"];

/// Whether the sort reads an act, from its journal, nature and title alone.
pub fn reads_act(journal: &str, nature: &str, title: &str) -> bool {
    let title = squeeze(title);
    match journal {
        "JORF" => JORF_NATURES.contains(&nature.to_uppercase().as_str()),
        "BO-ACPR" => ACPR_TITLE.is_match(&title),
        "BO-ESR" => CNESER_TITLE.is_match(&title) || CSE_TITLE.is_match(&title),
        "BO-EDUCATION" => CSE_TITLE.is_match(&title),
        _ => false,
    }
}

/// The rulings an act prints: none, one, or one per ruling a bulletin gathers.
pub fn journal_rulings(act: &JournalAct) -> Vec<JournalRuling> {
    match act.journal {
        "JORF" => jorf_ruling(act).into_iter().collect(),
        "BO-ACPR" => acpr_ruling(act).into_iter().collect(),
        "BO-ESR" | "BO-EDUCATION" => education_rulings(act),
        _ => Vec::new(),
    }
}

static RECTIFICATIF: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\s*rectificatif|\(rectificatif\)"));
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:texte|int[ée]gralit[ée]) (?:int[ée]gral )?de (?:cette |la (?:pr[ée]sente )?)d[ée]cision (?:est|peut [êe]tre) (?:disponible|consult)|consultable sur le site",
    )
});
static ACT_WORD: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(?:d[ée]cisions?|d[ée]lib[ée]rations?)\b"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^\s*(?:europ[ée]enne\s*)?n[°o]s?\s*([0-9A-Z][\w./-]*(?-i:\s+[A-Z]{1,4}\b)?)")
});
static DAY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^\s*(?:du|en date du|des)\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})"));
static COURT_NAMES: LazyLock<String> = LazyLock::new(|| {
    COURTS
        .iter()
        .map(|c| c.pattern)
        .collect::<Vec<_>>()
        .join("|")
});
static COMMITTEE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)(?:du |de la )?(?:comit[ée] de r[èe]glement (?:des diff[ée]rends )?et des sanctions|commission des sanctions)(?: (?:de la |de l.|du )(?:{}))?",
        *COURT_NAMES
    ))
});
static AUTHORITY_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)^\s*(?:de la |de l.|du )(?:{})",
        *COURT_NAMES
    ))
});
static ADMIN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:portant |relati(?:f|ve)s? (?:à|au|aux) (?:la |l.|les )?)?(?:extension du d[ée]lai|r[èe]glement int[ée]rieur|adoption|composition|nomination|d[ée]signation|d[ée]l[ée]gation|r[ée]mun[ée]ration|indemnit|modalit|actualisant|fixant|modifiant|avis|cr[ée]ation|charte|plafond|abrog)",
    )
});
static KINDS: LazyLock<[(RulingKind, Regex); 3]> = LazyLock::new(|| {
    [
        (
            RulingKind::FormalNotice,
            re(
                r"(?i)mett(?:ant|re) en demeure|(?:portant|prononçant|une) mise en demeure|met en demeure",
            ),
        ),
        (
            RulingKind::Sanction,
            re(
                r"(?i)(?:portant|prononçant|infligeant|prononcée?s?|relati(?:f|ve)s? (?:à|aux)|publication d.) (?:une |la |les |des )?(?:procédures? de )?sanctions?\b|à titre de sanction|sanctions? (?:pécuniaires?|à l.encontre|à l.égard)|proc[ée]dures? (?:de sanction )?(?:administrative )?(?:engag[ée]es?|mise en mouvement)|refus de prononcer une sanction|suspension d.autorisation|retrait (?:de l.|d.)autorisation d.(?:exploiter|un service)",
            ),
        ),
        (
            RulingKind::Dispute,
            re(
                r"(?i)diff[ée]rends? (?:entre|opposant|qui (?:l.|les )?oppose|l.opposant|relatif)|r[èe]glement (?:du|d.un|de|des) diff[ée]rends?|d[ée]sistement|liquidation de l.astreinte|mesures conservatoires",
            ),
        ),
    ]
});
static ADDRESSEE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^(?:à l.[ée]gard|à l.encontre) d"));

/// A JORF act: a décision or délibération of a court of [`COURTS`] whose predicate formally
/// notifies, sanctions or settles a dispute.
fn jorf_ruling(act: &JournalAct) -> Option<JournalRuling> {
    let title = squeeze(act.title);
    if RECTIFICATIF.is_match(&title) || !holds_text(act.text) {
        return None;
    }
    if act.text.chars().count() < SUMMARY_CEILING && SUMMARY.is_match(&squeeze(act.text)) {
        return None;
    }
    let court = jorf_issuer(act)?;
    let head = ACT_WORD.find(&title)?;
    if title[..head.start()].chars().any(char::is_lowercase) {
        return None;
    }
    let named = COMMITTEE.is_match(&title[head.end()..]);
    let rest = COMMITTEE.replace_all(&title[head.end()..], "").into_owned();
    let mut rest = rest.as_str();
    let docket = NUMBER.captures(rest).map(|c| {
        rest = &rest[c.get(0).expect("whole match").end()..];
        c[1].trim_end_matches(['.', ',']).to_string()
    });
    rest = AUTHORITY_TAIL.find(rest).map_or(rest, |m| &rest[m.end()..]);
    let day = DAY.captures(rest).and_then(|c| {
        rest = &rest[c.get(0).expect("whole match").end()..];
        parse_date_fr(&c[1])
    });
    let predicate = rest.trim_matches(|c: char| c.is_whitespace() || ",.-".contains(c));
    let kind = kind_of(predicate, named)?;
    let date = day.or(act.date_texte.filter(|d| d.year() < 2900))?;
    Some(JournalRuling {
        court,
        kind,
        docket,
        date,
        text: act.text.trim().to_string(),
        named_until: None,
    })
}

fn kind_of(predicate: &str, named: bool) -> Option<RulingKind> {
    if ADMIN.is_match(predicate) {
        return None;
    }
    if let Some((kind, _)) = KINDS.iter().find(|(_, rx)| rx.is_match(predicate)) {
        return Some(*kind);
    }
    (named && (predicate.is_empty() || ADDRESSEE.is_match(predicate)))
        .then_some(RulingKind::Sanction)
}

/// The authority the journal files it under, else the one its visas open on, else its section's
/// heading, else its title.
fn jorf_issuer(act: &JournalAct) -> Option<&'static JournalCourt> {
    if let Some(authority) = act.authority.filter(|a| !a.trim().is_empty()) {
        return court_named(authority);
    }
    let first_line = act.text.trim_start().lines().next().unwrap_or_default();
    court_named(first_line)
        .or_else(|| act.heading.and_then(court_named))
        .or_else(|| court_named(act.title))
}

static ACPR_TITLE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^d[ée]cision de la commission (?:des sanctions|n[°o])"));
static PROCEDURE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)proc[ée]dure\s+n[°o]\s*(\d{4}-\d{1,2})|n[°o]\s*(\d{4}-\d{2})\b"));
static RENDERED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)d[ée]cision rendue le\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})"));
static TITLE_DAY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\bdu\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})"));
static NAMED_FOR: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)pendant\s+(\w+)\s+ans\s+sous\s+une\s+forme\s+nominative"));

/// A ruling of the ACPR's sanctions committee, its procedure number and the day it was rendered.
fn acpr_ruling(act: &JournalAct) -> Option<JournalRuling> {
    let title = squeeze(act.title);
    if !ACPR_TITLE.is_match(&title) || !holds_text(act.text) {
        return None;
    }
    let text = squeeze(act.text);
    let head: String = text.chars().take(SUMMARY_CEILING).collect();
    let court = court_named(&head)
        .filter(|c| c.jurisdiction_type == "ACPR")
        .unwrap_or(court_of_code("acpr").expect("the ACPR is a journal court"));
    let docket = PROCEDURE
        .captures(&title)
        .or_else(|| PROCEDURE.captures(&text))
        .and_then(|c| c.get(1).or(c.get(2)))
        .map(|m| m.as_str().to_string());
    let date = RENDERED
        .captures(&text)
        .or_else(|| TITLE_DAY.captures(&title))
        .and_then(|c| parse_date_fr(&c[1]))?;
    let named_until = NAMED_FOR
        .captures(&text)
        .and_then(|c| years(&c[1]))
        .and_then(|y| date.checked_add(y.years()).ok());
    Some(JournalRuling {
        court,
        kind: RulingKind::Sanction,
        docket,
        date,
        text: act.text.trim().to_string(),
        named_until,
    })
}

fn years(word: &str) -> Option<i16> {
    Some(match word.to_lowercase().as_str() {
        "un" => 1,
        "deux" => 2,
        "trois" => 3,
        "quatre" => 4,
        "cinq" => 5,
        "six" => 6,
        "sept" => 7,
        "huit" => 8,
        "neuf" => 9,
        "dix" => 10,
        n => n.parse().ok()?,
    })
}

static CNESER_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\bcneser\b.*\bsan?c?tions?\b|\bsanctions?\s+disciplinaires?\s*:\s*cneser")
});
/// How the CNESER writes the person a ruling is about.
const CNESER_PARTY: &str = "XXX";
static CNESER_NOT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)convocation|relev[ée] de"));
static CSE_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)conseil sup[ée]rieur de l.[ée]ducation statuant en (?:formation|mati[eè]re) contentieuse",
    )
});
static AFFAIRE: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*Affaire\s*:"));
static DOCKET_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*N°\s*(\d{2,5})\s*$"));
static FILED: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)dossier enregistr[ée] sous le n[°o]\s*(\d{2,5})"));
static RULING_DAY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?im)^\s*d[ée]cision du\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})|prononc[ée]e? en audience publique[^,\n]*?,?\s+le\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})",
    )
});
static DASH_DAY: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)d[ée]cisions?\s*(?::\s*)?du\s+(\d{1,2})-(\d{1,2})-(\d{4})"));
static CSE_SANCTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)sanction|interdiction d.enseigner|bl[âa]me"));

/// The CNESER's disciplinary rulings a higher-education bulletin gathers, one per ruling; a
/// ruling of the Conseil supérieur de l'éducation sitting on disputes and discipline.
fn education_rulings(act: &JournalAct) -> Vec<JournalRuling> {
    let title = squeeze(act.title);
    let fallback = dash_day(&title)
        .or_else(|| {
            TITLE_DAY
                .captures(&title)
                .and_then(|c| parse_date_fr(&c[1]))
        })
        .or(act.date_texte);
    if CSE_TITLE.is_match(&title) {
        let cse = court_of_code("cse").expect("the CSE is a journal court");
        let head: String = act.text.chars().take(SUMMARY_CEILING).collect();
        let kind = if CSE_SANCTION.is_match(&head) {
            RulingKind::Sanction
        } else {
            RulingKind::Dispute
        };
        return ruling_of(cse, kind, act.text, fallback)
            .into_iter()
            .collect();
    }
    if act.journal != "BO-ESR"
        || !CNESER_TITLE.is_match(&title)
        || CNESER_NOT.is_match(&title)
        || act.text.chars().count() < CNESER_FLOOR
    {
        return Vec::new();
    }
    let cneser = court_of_code("cneser").expect("the CNESER is a journal court");
    cneser_parts(act.text)
        .into_iter()
        .filter_map(|part| {
            let part = crate::pseudonym::complete(part, CNESER_PARTY);
            ruling_of(cneser, RulingKind::Sanction, &part, fallback)
        })
        .collect()
}

fn ruling_of(
    court: &'static JournalCourt,
    kind: RulingKind,
    text: &str,
    fallback: Option<Date>,
) -> Option<JournalRuling> {
    if !holds_text(text) {
        return None;
    }
    let docket = DOCKET_LINE
        .captures(text)
        .or_else(|| FILED.captures(text))
        .map(|c| c[1].to_string());
    let date = RULING_DAY
        .captures(text)
        .and_then(|c| c.get(1).or(c.get(2)))
        .and_then(|m| parse_date_fr(m.as_str()))
        .or(fallback)?;
    Some(JournalRuling {
        court,
        kind,
        docket,
        date,
        text: text.trim().to_string(),
        named_until: None,
    })
}

fn dash_day(title: &str) -> Option<Date> {
    let c = DASH_DAY.captures(title)?;
    Date::new(c[3].parse().ok()?, c[2].parse().ok()?, c[1].parse().ok()?).ok()
}

/// A CNESER publication cut where each ruling opens, at its « Affaire : » line until November
/// 2023, at its party's line before its « N° » line since; the heading before the first goes.
fn cneser_parts(text: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = AFFAIRE.find_iter(text).map(|m| m.start()).collect();
    if starts.is_empty() {
        starts = DOCKET_LINE
            .find_iter(text)
            .map(|m| party_line_start(text, m.start()))
            .collect();
    }
    if starts.is_empty() {
        return vec![text];
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, &s)| &text[s..starts.get(i + 1).copied().unwrap_or(text.len())])
        .collect()
}

/// The start of the last non-blank line before `at`.
fn party_line_start(text: &str, at: usize) -> usize {
    let before = text[..at].trim_end();
    before.rfind('\n').map_or(0, |i| i + 1)
}

/// The provenance of a ruling: the act's, and the ruling's rank when its act gathers several.
pub fn ruling_source_uid(source: &str, text_uid: &str, rank: Option<usize>) -> String {
    match rank {
        Some(n) => format!("{source}/{text_uid}/{n}"),
        None => format!("{source}/{text_uid}"),
    }
}

/// The act a ruling is printed in, as its provenance keeps it.
pub struct RulingPrint<'a> {
    pub journal: &'a str,
    pub text_uid: &'a str,
    pub title: &'a str,
    pub issue: Option<&'a str>,
    pub page: Option<i32>,
    pub nor: Option<&'a str>,
    pub eli: Option<&'a str>,
    pub url: Option<&'a str>,
}

pub fn ruling_source_fields(ruling: &JournalRuling, print: &RulingPrint) -> Value {
    let mut fields = json!({
        "journal": print.journal,
        "text_uid": print.text_uid,
        "title": print.title,
        "issuer": ruling.court.code,
        "kind": ruling.kind.code(),
        "docket": ruling.docket,
        "date": ruling.date.to_string(),
        "issue": print.issue,
        "page": print.page,
        "nor": print.nor,
        "eli": print.eli,
        "url_site": print.url,
        "lang": "fra",
    });
    if let Some(until) = ruling.named_until {
        fields["named_until"] = json!(until.to_string());
    }
    fields
}

pub(crate) fn source_uid_is_journal(source_uid: &str) -> bool {
    source_uid.starts_with("jorf/") || source_uid.starts_with("bulletin/")
}

/// Whether a provenance's source is a journal's.
pub fn source_is_journal(source: &str) -> bool {
    matches!(source, "jorf" | "bulletin")
}

/// The ruling's kind as its provenance keeps it.
pub fn ruling_kind(source_fields: &Value) -> Option<RulingKind> {
    source_fields
        .get("kind")
        .and_then(Value::as_str)
        .and_then(RulingKind::of_code)
}

pub(crate) fn from_source_fields_journal(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let field = |key: &str| source_fields.get(key).and_then(Value::as_str);
    let court = field("issuer")
        .and_then(court_of_code)
        .unwrap_or_else(|| panic!("{source_uid}: a journal ruling names its court"));
    let docket = field("docket").map(str::to_string);
    Decision {
        source_uid: source_uid.to_string(),
        member_name: field("text_uid").unwrap_or(source_uid).to_string(),
        ecli: None,
        jurisdiction_source_code: Some(court.code.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(court.label.to_string()),
        jurisdiction_type: Some(court.jurisdiction_type.to_string()),
        jurisdiction_location: None,
        numero_dossiers: docket.clone().map(|d| vec![d]),
        numero_dossier: docket,
        numero_role: None,
        date_lecture: field("date").map(str::to_string),
        date_audience: None,
        date_mise_jour: None,
        formation: None,
        type_decision: ruling_kind(source_fields).map(|k| k.label().to_string()),
        type_recours: None,
        solution: None,
        publication_codes: Vec::new(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: full_text.to_string(),
        texte_integral_clean: full_text.to_string(),
        sections: extract_sections_xml(full_text),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FromSourceFields;

    const BODY: &str = "Le collège,\nVu la loi n° 86-1067 du 30 septembre 1986 modifiée relative à la liberté de communication ;\nConsidérant que la société n'a pas respecté les obligations de sa convention, ce qui présente un caractère de gravité justifiant une sanction ;\nDécide :\nArticle 1\nIl est prononcé à l'encontre de la société une sanction pécuniaire.";

    type Read = (&'static str, RulingKind, Option<String>, String);

    fn jorf(authority: Option<&'static str>, title: &'static str) -> Option<Read> {
        let act = JournalAct {
            journal: "JORF",
            title,
            authority,
            text: BODY,
            ..Default::default()
        };
        jorf_ruling(&act).map(|r| (r.court.code, r.kind, r.docket, r.date.to_string()))
    }

    fn read(
        code: &'static str,
        kind: RulingKind,
        docket: Option<&str>,
        date: &str,
    ) -> Option<Read> {
        Some((code, kind, docket.map(str::to_string), date.to_string()))
    }

    #[test]
    fn a_regulator_s_ruling_reads_off_its_issuer_and_the_verb_of_its_title() {
        use RulingKind::*;
        let arcom = "Autorité de régulation de la communication audiovisuelle et numérique";
        let csa = "CONSEIL SUPERIEUR DE L'AUDIOVISUEL";
        let cre = "Commission de régulation de l'énergie";
        let cases: [(Option<&'static str>, &'static str, Option<Read>); 14] = [
            (Some(arcom), "Décision n° 2026-271 du 12 juin 2026 mettant en demeure la société d'exploitation d'un service d'information", read("arcom", FormalNotice, Some("2026-271"), "2026-06-12")),
            (Some(csa), "Décision n° 2006-103 du 21 février 2006 prononçant une sanction à l'encontre de la société Canal Jimmy", read("csa", Sanction, Some("2006-103"), "2006-02-21")),
            (None, "CONSEIL SUPERIEUR DE L'AUDIOVISUEL (CSA)        Décision  no 95-73 du 23 février 1995 infligeant une sanction    à la société Télé Toulouse (T.L.T.)", read("csa", Sanction, Some("95-73"), "1995-02-23")),
            (Some(cre), "Décision n° 01-40-20 du 19 mai 2022 du comité de règlement des différends et des sanctions de la Commission de régulation de l'énergie portant sanction à l'encontre de la société Engie", read("cre", Sanction, Some("01-40-20"), "2022-05-19")),
            (Some(cre), "Décision n° 01-40-16 du 30 novembre 2020 du comité de règlement des différends et des sanctions de la Commission de régulation de l'énergie à l'égard de la société Enedis", read("cre", Sanction, Some("01-40-16"), "2020-11-30")),
            (Some(cre), "Décision du 18 juillet 2012 sur le différend qui oppose la Société de travaux et d'investissements martiniquais à la société Electricité de France (EDF) relatif aux conditions de raccordement", read("cre", Dispute, None, "2012-07-18")),
            (Some("Autorité de régulation des télécommunications"), "Décision n° 2002-507 de l'Autorité de régulation des télécommunications en date du 27 juin 2002 prise au terme de la procédure engagée à l'encontre de la société Broadnet France SAS", read("art_telecoms", Sanction, Some("2002-507"), "2002-06-27")),
            (Some("AUTORITE DE REGULATION DES ACTIVITES FERROVIAIRES"), "Décision n° 2012-006 du 1er février 2012 portant sur la demande formée par la société FROIDCOMBI dans le cadre d'un différend l'opposant à RFF et SNCF relatif à l'allocation des sillons", read("araf", Dispute, Some("2012-006"), "2012-02-01")),
            (None, "Décision n° CS-2023-001 du 27 juin 2023 de la commission des sanctions de l'Autorité de régulation des transports portant sanction à l'encontre de la société SNCF Réseau", read("art", Sanction, Some("CS-2023-001"), "2023-06-27")),
            (Some("AUTORITE NATIONALE DES JEUX"), "Décision n° 2024-033 du 3 mars 2025 de la commission des sanctions de l'Autorité nationale des jeux", read("anj", Sanction, Some("2024-033"), "2025-03-03")),
            (Some(csa), "Décision n° 2003-572 du 21 octobre 2003 mettant en demeure la SARL Promoternois (rectificatif)", None),
            (Some("Autorité de régulation des transports"), "Décision n° 2017-119 du 8 novembre 2017 abrogeant les décisions n° 2014-016 et 2014-017 portant exécution de certains articles", None),
            (Some(arcom), "Décision n° 2023-12 du 11 janvier 2023 portant extension du délai d'instruction", None),
            (Some("Commission nationale de l'informatique et des libertés"), "Délibération n° 2022-118 du 8 décembre 2022 prononçant une sanction à l'encontre de la société X", None),
        ];
        for (authority, title, want) in cases {
            assert_eq!(jorf(authority, title), want, "{title}");
        }
    }

    #[test]
    fn a_ruling_s_issuer_falls_back_on_its_section_heading() {
        let act = JournalAct {
            journal: "JORF",
            title: "Décision n° 2024-065 du 15 octobre 2024 portant règlement du différend opposant Myzee Technology à SNCF Voyageurs",
            heading: Some("Autorité de régulation des transports"),
            text: BODY,
            ..Default::default()
        };
        let r = jorf_ruling(&act).expect("a ruling");
        assert_eq!((r.court.code, r.kind), ("art", RulingKind::Dispute));
    }

    #[test]
    fn a_summary_sending_to_the_issuer_s_site_is_no_ruling() {
        let act = JournalAct {
            journal: "JORF",
            title: "Décision du 23 décembre 1998 se prononçant sur un différend entre H3L et France Télécom",
            authority: Some("Autorité de régulation des télécommunications"),
            text: "L'Autorité de régulation des télécommunications a rendu le 23 décembre 1998 une décision se prononçant sur un différend entre H3L et France Télécom. Le texte intégral de cette décision est disponible sur le site internet de l'Autorité de régulation des télécommunications, ainsi qu'en son siège.",
            ..Default::default()
        };
        assert_eq!(jorf_ruling(&act), None);
    }

    #[test]
    fn an_acpr_ruling_names_its_procedure_and_the_term_it_is_named_for() {
        let text = "Commission des sanctions de l'Autorité de contrôle prudentiel et de résolution\nProcédure n° 2018-04\nDécision rendue le 13 juin 2019\n".to_string()
            + &"Considérant les griefs notifiés ; ".repeat(10)
            + "ARTICLE 2 - La présente décision sera publiée au registre de l'ACPR pendant 5 ans sous une forme nominative, puis sous une forme anonyme.";
        let act = JournalAct {
            journal: "BO-ACPR",
            title: "Décision de la Commission des sanctions n° 2018-04 du 13 juin 2019 à l'égard de l'établissement de paiement A",
            text: &text,
            ..Default::default()
        };
        let r = journal_rulings(&act).pop().expect("a ruling");
        assert_eq!(r.court.code, "acpr");
        assert_eq!(r.docket.as_deref(), Some("2018-04"));
        assert_eq!(r.date.to_string(), "2019-06-13");
        assert_eq!(
            r.named_until.map(|d| d.to_string()).as_deref(),
            Some("2024-06-13")
        );
    }

    #[test]
    fn a_cneser_publication_is_one_ruling_per_case_in_both_layouts() {
        let ruling = "Considérant que les faits reprochés sont établis ; ".repeat(20);
        let old = format!("Cneser\nSanctions disciplinaires\nNOR : MENS1600234S\ndécisions du 9-2-2016\n\nAffaire : Madame XXX, étudiante\nDossier enregistré sous le n° 915\n{ruling}\nFait et prononcé en audience publique à Paris, le 9 février 2016 à 17h30.\nAffaire : Monsieur XXX, étudiant\nDossier enregistré sous le n° 953\n{ruling}");
        let new = format!("Cneser\nSanctions disciplinaires\nNOR : ESRH2603844S\nDécisions du 28-1-2026\nMonsieur XXX\nN° 1773\nRapporteur\nDécision du 4 février 2026\n{ruling}\nLe greffier en chef,\n\nMonsieur XXX\nN° 1851\nRapporteure\nDécision du 4 février 2026\n{ruling}");
        let cases = [
            (
                "Décisions du 9 février 2016, Cneser : Sanctions disciplinaires",
                old,
                [("915", "2016-02-09"), ("953", "2016-02-09")],
            ),
            (
                "Décisions du 28 janvier 2026, CNESER : Sanctions disciplinaires",
                new,
                [("1773", "2026-02-04"), ("1851", "2026-02-04")],
            ),
        ];
        for (title, body, want) in cases {
            let act = JournalAct {
                journal: "BO-ESR",
                title,
                text: &body,
                ..Default::default()
            };
            let got: Vec<(String, String)> = journal_rulings(&act)
                .into_iter()
                .map(|r| (r.docket.unwrap_or_default(), r.date.to_string()))
                .collect();
            let want: Vec<(String, String)> = want
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();
            assert_eq!(got, want, "{title}");
        }
    }

    #[test]
    fn a_ruling_reads_back_from_its_provenance() {
        let ruling = JournalRuling {
            court: court_of_code("csa").unwrap(),
            kind: RulingKind::Sanction,
            docket: Some("2006-103".to_string()),
            date: "2006-02-21".parse().unwrap(),
            text: BODY.to_string(),
            named_until: None,
        };
        let fields = ruling_source_fields(
            &ruling,
            &RulingPrint {
                journal: "JORF",
                text_uid: "JORFTEXT000000268720",
                title: "Décision n° 2006-103",
                issue: None,
                page: None,
                nor: None,
                eli: None,
                url: None,
            },
        );
        let d = Decision::from_source_fields(BODY, &fields, "jorf/JORFTEXT000000268720");
        assert_eq!(d.jurisdiction_type.as_deref(), Some("ARCOM"));
        assert_eq!(
            d.jurisdiction_name.as_deref(),
            Some("Conseil supérieur de l'audiovisuel")
        );
        assert_eq!(d.numero_dossier.as_deref(), Some("2006-103"));
        assert_eq!(d.date_lecture.as_deref(), Some("2006-02-21"));
        assert_eq!(d.type_decision.as_deref(), Some("Sanction"));
    }
}
