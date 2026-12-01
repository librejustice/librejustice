//! The European Committee of Social Rights' decisions on collective complaints, as HUDOC ESC lists
//! them: one document per complaint and language, a separate opinion a document of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_core::error::{CoreError, Result};

use crate::build_source_fields;
use crate::european::extract_sections_europe;

pub const CEDS_CODE: &str = "ceds";
pub const CEDS_TYPE: &str = "CEDS";
pub const CEDS_LABEL: &str = "Comité européen des droits sociaux";

/// A body under this many characters is no decision.
const TEXT_FLOOR: usize = 1_000;

/// What a decision of the Committee rules on, from HUDOC's `escrawdctype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EscKind {
    Admissibility,
    Merits,
    AdmissibilityMerits,
    AdmissibilityImmediate,
    Immediate,
    StrikeOut,
}

impl EscKind {
    pub fn of(raw: &str) -> Option<EscKind> {
        Some(match raw {
            "ADMIS" => EscKind::Admissibility,
            "FOND" => EscKind::Merits,
            "ADMIS;FOND" => EscKind::AdmissibilityMerits,
            "ADMIS;IMMED" => EscKind::AdmissibilityImmediate,
            "IMMED" => EscKind::Immediate,
            "STROUT" => EscKind::StrikeOut,
            _ => return None,
        })
    }

    pub fn slug(self) -> &'static str {
        match self {
            EscKind::Admissibility => "admissibility",
            EscKind::Merits => "merits",
            EscKind::AdmissibilityMerits => "admissibility-merits",
            EscKind::AdmissibilityImmediate => "admissibility-immediate-measures",
            EscKind::Immediate => "immediate-measures",
            EscKind::StrikeOut => "strike-out",
        }
    }

    fn rules_on_merits(self) -> bool {
        matches!(self, EscKind::Merits | EscKind::AdmissibilityMerits)
    }

    fn rules_on_admissibility(self) -> bool {
        matches!(
            self,
            EscKind::Admissibility | EscKind::AdmissibilityImmediate
        )
    }
}

/// One language of a decision: the document read, and the separate opinions that follow it.
#[derive(Debug, Clone, PartialEq)]
pub struct EscText {
    /// `fra` or `eng`, the code `decision_sources.lang` carries.
    pub lang: &'static str,
    /// The document's HUDOC columns.
    pub document: Value,
    /// The separate opinions' HUDOC identifiers, in their order.
    pub opinions: Vec<String>,
}

impl EscText {
    pub fn id(&self) -> &str {
        self.document["escdcidentifier"]
            .as_str()
            .unwrap_or_default()
    }
}

/// A decision on a complaint, in the languages HUDOC holds it in.
#[derive(Debug, Clone, PartialEq)]
pub struct EscDecision {
    /// `160-2018/merits`: the first complaint it decides and what it rules on.
    pub key: String,
    pub kind: EscKind,
    /// `2022-03-23`, absent when HUDOC dates none of its documents.
    pub date: Option<String>,
    /// `160/2018`, then the complaints joined to it.
    pub dockets: Vec<String>,
    pub texts: Vec<EscText>,
}

/// The listing read into decisions, with what stays out of them.
#[derive(Debug, Default)]
pub struct EscListing {
    pub decisions: Vec<EscDecision>,
    /// Documents printing again a joined decision another complaint's document carries.
    pub copies: usize,
    /// Separate opinions no decision of their complaint and language takes.
    pub loose_opinions: usize,
    /// The other documents by HUDOC type: follow-up assessments (`CCASST`), the Committee of
    /// Ministers' resolutions (`CORES`) and recommendations (`COREC`).
    pub others: BTreeMap<String, usize>,
}

/// `cc-160-2018-dmerits-fr`: a document's complaint number and year, its hyphen once doubled.
static COMPLAINT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^cc-+0*(\d+)-(\d{4})-").expect("regex"));
/// `n° 160/2018`, `No. 198/2021` in a title.
static TITLE_COMPLAINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b0*(\d{1,3})\s*/\s*(\d{4})\b").expect("regex"));
/// The operative line of an admissibility decision, `DÉCLARE LA RÉCLAMATION RECEVABLE`.
static DECLARES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bd[ée]clare").expect("regex"));
static INADMISSIBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:irrecevable|inadmissible)\b").expect("regex"));
static ADMISSIBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:recevable|admissible)\b").expect("regex"));

fn text_of<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default().trim()
}

fn lang_of(row: &Value) -> Option<&'static str> {
    match text_of(row, "escdclanguage") {
        "FRE" | "FR" => Some("fra"),
        "ENG" | "EN" => Some("eng"),
        _ => None,
    }
}

/// `2022-03-23`, HUDOC writing `0001-01-01` for a document it does not date.
fn date_of(row: &Value) -> Option<String> {
    let day = text_of(row, "escdatedec").get(..10)?;
    (!day.starts_with("0001")).then(|| day.to_string())
}

fn complaint_of(id: &str) -> Option<(u32, u32)> {
    let c = COMPLAINT_ID.captures(id)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// The document's identifier without its language, which its other language shares.
fn stem(id: &str) -> &str {
    ["-en", "-fr"]
        .iter()
        .find_map(|suffix| id.strip_suffix(suffix))
        .unwrap_or(id)
}

/// The complaints a title names when it names several, a joined decision.
fn joined_complaints(title: &str) -> BTreeSet<(u32, u32)> {
    let named: BTreeSet<(u32, u32)> = TITLE_COMPLAINT
        .captures_iter(title)
        .filter_map(|c| Some((c[1].parse().ok()?, c[2].parse().ok()?)))
        .collect();
    if named.len() > 1 {
        named
    } else {
        BTreeSet::new()
    }
}

fn docket((number, year): (u32, u32)) -> String {
    format!("{number}/{year}")
}

struct Row<'a> {
    columns: &'a Value,
    id: &'a str,
    kind: EscKind,
    lang: &'static str,
    complaint: (u32, u32),
}

/// Reads HUDOC ESC's documents into decisions. A decision settles its document's complaint and
/// those its title names in either language; one language's documents of the same kind, day and
/// complaints print one decision, read from the first complaint's.
pub fn esc_listing(rows: &[Value]) -> EscListing {
    let mut listing = EscListing::default();
    let mut decided: Vec<Row> = Vec::new();
    let mut opinions: Vec<(&Value, &str, &'static str, (u32, u32))> = Vec::new();
    for columns in rows {
        let id = text_of(columns, "escdcidentifier");
        let raw = text_of(columns, "escrawdctype");
        let (Some(lang), Some(complaint)) = (lang_of(columns), complaint_of(id)) else {
            *listing.others.entry(raw.to_string()).or_default() += 1;
            continue;
        };
        match (EscKind::of(raw), raw) {
            (Some(kind), _) => decided.push(Row {
                columns,
                id,
                kind,
                lang,
                complaint,
            }),
            (None, "OPCC") => opinions.push((columns, id, lang, complaint)),
            (None, _) => *listing.others.entry(raw.to_string()).or_default() += 1,
        }
    }

    let mut joined: BTreeMap<&str, BTreeSet<(u32, u32)>> = BTreeMap::new();
    for row in &decided {
        let set = joined.entry(stem(row.id)).or_default();
        set.insert(row.complaint);
        set.extend(joined_complaints(text_of(row.columns, "esctitle")));
    }

    type Printed<'a> =
        BTreeMap<(EscKind, Option<String>, &'static str, Vec<(u32, u32)>), Vec<&'a Row<'a>>>;
    let mut printed: Printed = BTreeMap::new();
    for row in &decided {
        let complaints: Vec<(u32, u32)> = joined[stem(row.id)].iter().copied().collect();
        let complaints = if complaints.len() > 1 {
            complaints
        } else {
            vec![row.complaint]
        };
        printed
            .entry((row.kind, date_of(row.columns), row.lang, complaints))
            .or_default()
            .push(row);
    }

    let mut decisions: BTreeMap<String, EscDecision> = BTreeMap::new();
    for ((kind, _, _, complaints), mut rows) in printed {
        rows.sort_by_key(|r| ((r.complaint.1, r.complaint.0), r.id));
        listing.copies += rows.len() - 1;
        let first = rows[0];
        let (number, year) = first.complaint;
        let key = format!("{number}-{year}/{}", kind.slug());
        let mut dockets = vec![docket(first.complaint)];
        dockets.extend(
            complaints
                .iter()
                .filter(|c| **c != first.complaint)
                .map(|c| docket(*c)),
        );
        let decision = decisions.entry(key.clone()).or_insert_with(|| EscDecision {
            key,
            kind,
            date: None,
            dockets: dockets.clone(),
            texts: Vec::new(),
        });
        if decision.texts.iter().any(|t| t.lang == first.lang) {
            listing.copies += 1;
            continue;
        }
        if dockets.len() > decision.dockets.len() {
            decision.dockets = dockets;
        }
        decision.texts.push(EscText {
            lang: first.lang,
            document: first.columns.clone(),
            opinions: Vec::new(),
        });
    }
    for decision in decisions.values_mut() {
        decision.texts.sort_by_key(|t| t.lang != "fra");
        decision.date = decision.texts.iter().find_map(|t| date_of(&t.document));
    }

    // A separate opinion follows the decision of its complaint given the same day, else the one
    // decision on the merits of its complaint: HUDOC misdates 8 of the 170.
    opinions.sort_by_key(|(_, id, _, _)| *id);
    for (columns, id, lang, complaint) in opinions {
        let own = docket(complaint);
        let day = date_of(columns);
        let ours = |d: &EscDecision| d.dockets.contains(&own);
        let same_day: Vec<&str> = decisions
            .values()
            .filter(|d| ours(d) && day.is_some() && d.date == day)
            .map(|d| d.key.as_str())
            .collect();
        let merits: Vec<&str> = decisions
            .values()
            .filter(|d| ours(d) && d.kind.rules_on_merits())
            .map(|d| d.key.as_str())
            .collect();
        let key = match (same_day.as_slice(), merits.as_slice()) {
            ([key], _) | ([], [key]) => key.to_string(),
            _ => {
                listing.loose_opinions += 1;
                continue;
            }
        };
        let decision = decisions.get_mut(&key).expect("a key just read");
        match decision.texts.iter_mut().find(|t| t.lang == lang) {
            Some(text) => text.opinions.push(id.to_string()),
            None => listing.loose_opinions += 1,
        }
    }
    listing.decisions = decisions.into_values().collect();
    listing
}

/// The provenance of a decision's text in `lang`, `hudoc-esc/160-2018/merits/fr`.
pub fn esc_source_uid(key: &str, lang: &str) -> String {
    let short = if lang == "fra" { "fr" } else { "en" };
    format!("hudoc-esc/{key}/{short}")
}

/// Violation or not of the Charter on the merits, from the articles HUDOC lists; the complaint
/// admissible or not, from the decision's operative line.
fn outcome(kind: EscKind, document: &Value, text: &str) -> Option<String> {
    if kind.rules_on_merits() {
        let listed = |key: &str| !text_of(document, key).is_empty();
        if listed("escarticleviolated") {
            return Some("Violation".to_string());
        }
        if listed("escarticlenotviolated") {
            return Some("Non-violation".to_string());
        }
        return None;
    }
    if kind == EscKind::StrikeOut {
        return Some("Radiation".to_string());
    }
    if !kind.rules_on_admissibility() {
        return None;
    }
    let at = DECLARES.find_iter(text).last()?.start();
    let line = text[at..].lines().next().unwrap_or_default();
    match (ADMISSIBLE.is_match(line), INADMISSIBLE.is_match(line)) {
        (true, true) => Some("Partiellement recevable".to_string()),
        (true, false) => Some("Recevable".to_string()),
        (false, true) => Some("Irrecevable".to_string()),
        (false, false) => None,
    }
}

pub struct EscParsed {
    pub decision: Decision,
    pub source_fields: Value,
}

/// A decision's text in one language: its document's body, then each separate opinion's.
pub fn parse_esc_decision(
    decision: &EscDecision,
    text: &EscText,
    body: &str,
    opinions: &[String],
) -> Result<EscParsed> {
    let id = text.id();
    if body.trim().chars().count() < TEXT_FLOOR {
        return Err(CoreError::Xml(format!("hudoc-esc {id}: no decision text")));
    }
    let full_text = std::iter::once(body.trim())
        .chain(opinions.iter().map(|o| o.trim()))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let document = &text.document;
    let site = if text.lang == "fra" { "fre" } else { "eng" };
    let documents: Vec<&str> = std::iter::once(id)
        .chain(text.opinions.iter().map(String::as_str))
        .collect();
    let mut fields = json!({
        "hudoc_id": id,
        "documents": documents,
        "kind": decision.kind.slug(),
        "date": decision.date,
        "dockets": decision.dockets,
        "title": text_of(document, "esctitle"),
        "state": text_of(document, "escrawstateparty"),
        "complainant": text_of(document, "esccomplorg"),
        "articles": text_of(document, "escarticle"),
        "violated": text_of(document, "escarticleviolated"),
        "not_violated": text_of(document, "escarticlenotviolated"),
        "charter": text_of(document, "esccharterid"),
        "importance": text_of(document, "escimportance"),
        "session": text_of(document, "escsession"),
        "outcome": outcome(decision.kind, document, body),
        "lang": text.lang,
        "url_site": format!("https://hudoc.esc.coe.int/{site}?i={id}"),
    });
    let parsed = decision_of(
        &esc_source_uid(&decision.key, text.lang),
        &fields,
        &full_text,
    );
    if let Some(sections) = build_source_fields(&json!({}), &parsed.sections).get("sections") {
        fields["sections"] = sections.clone();
    }
    Ok(EscParsed {
        decision: parsed,
        source_fields: fields,
    })
}

fn decision_of(source_uid: &str, fields: &Value, full_text: &str) -> Decision {
    let dockets: Vec<String> = fields["dockets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let key = source_uid
        .strip_prefix("hudoc-esc/")
        .and_then(|rest| rest.rsplit_once('/'))
        .map_or(source_uid, |(key, _)| key);
    Decision {
        source_uid: source_uid.to_string(),
        member_name: key.to_string(),
        ecli: None,
        jurisdiction_source_code: Some(CEDS_CODE.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(CEDS_LABEL.to_string()),
        jurisdiction_type: Some(CEDS_TYPE.to_string()),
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

pub(crate) fn source_uid_is_hudoc_esc(source_uid: &str) -> bool {
    source_uid.starts_with("hudoc-esc/")
}

/// Branch of [`crate::FromSourceFields`] for `hudoc-esc/`, on what the parse stored.
pub(crate) fn from_source_fields_hudoc_esc(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    decision_of(source_uid, source_fields, full_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FromSourceFields;

    fn row(id: &str, raw: &str, lang: &str, day: &str, title: &str) -> Value {
        json!({
            "escdcidentifier": id,
            "escrawdctype": raw,
            "escdclanguage": lang,
            "escdatedec": format!("{day}T00:00:00"),
            "esctitle": title,
            "escarticleviolated": "",
            "escarticlenotviolated": "",
        })
    }

    #[test]
    fn a_joined_decision_printed_once_per_complaint_is_one_decision_in_each_language() {
        let joined = "Decision on the merits: CGT-FO v. France, Complaint No. 160/2018 and CGT v. France, Complaint No. 171/2018";
        let rows = vec![
            row("cc-160-2018-dmerits-en", "FOND", "ENG", "2022-03-23", joined),
            row("cc-171-2018-dmerits-en", "FOND", "ENG", "2022-03-23", joined),
            row(
                "cc-160-2018-dmerits-fr",
                "FOND",
                "FRE",
                "2022-03-23",
                "Décision sur le bien-fondé : CGT-FO c. France, Réclamation n° 160/2018 et CGT c. France, Réclamation n° 171/2018",
            ),
            row(
                "cc-160-2018-dadmiss-fr",
                "ADMIS",
                "FRE",
                "2018-09-11",
                "Décision sur la recevabilité : CGT-FO c. France, Réclamation n° 160/2018",
            ),
        ];
        let listing = esc_listing(&rows);
        assert_eq!(listing.copies, 1);
        let keys: Vec<&str> = listing.decisions.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(keys, ["160-2018/admissibility", "160-2018/merits"]);
        let merits = &listing.decisions[1];
        assert_eq!(merits.dockets, ["160/2018", "171/2018"]);
        assert_eq!(merits.date.as_deref(), Some("2022-03-23"));
        let langs: Vec<&str> = merits.texts.iter().map(|t| t.lang).collect();
        assert_eq!(langs, ["fra", "eng"]);
        assert_eq!(merits.texts[1].id(), "cc-160-2018-dmerits-en");
    }

    #[test]
    fn decisions_of_one_session_on_separate_complaints_stay_apart() {
        let rows = vec![
            row(
                "cc-02-1999-dadmiss-fr",
                "ADMIS",
                "FRE",
                "1999-12-10",
                "EUROFEDOP c. France, Réclamation collective n° 2/1999",
            ),
            row(
                "cc-04-1999-dadmiss-fr",
                "ADMIS",
                "FRE",
                "1999-12-10",
                "EUROFEDOP c. Italie, Réclamation collective n° 4/1999",
            ),
        ];
        let listing = esc_listing(&rows);
        assert_eq!(listing.copies, 0);
        let keys: Vec<&str> = listing.decisions.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(keys, ["2-1999/admissibility", "4-1999/admissibility"]);
    }

    #[test]
    fn a_separate_opinion_follows_its_decision_and_the_rest_stays_out() {
        let rows = vec![
            row(
                "cc-01-1998-dmerits-fr",
                "FOND",
                "FRE",
                "1999-09-09",
                "Décision sur le bien-fondé, réclamation n° 1/1998",
            ),
            row(
                "cc-01-1998-dsepop1-fr",
                "OPCC",
                "FRE",
                "1999-09-09",
                "Opinion dissidente",
            ),
            row(
                "cc-01-1998-dsepop2-fr",
                "OPCC",
                "FRE",
                "2002-10-16",
                "Opinion dissidente",
            ),
            row(
                "cc-01-1998-dsepop1-en",
                "OPCC",
                "ENG",
                "1999-09-09",
                "Dissenting opinion",
            ),
            row(
                "CCASST/013/2002/FR",
                "CCASST",
                "FR",
                "2003-11-04",
                "3e évaluation du suivi",
            ),
            row(
                "res-71-30-fr",
                "CORES",
                "FRE",
                "1971-11-12",
                "Résolution (71) 30",
            ),
        ];
        let listing = esc_listing(&rows);
        let text = &listing.decisions[0].texts[0];
        assert_eq!(
            text.opinions,
            ["cc-01-1998-dsepop1-fr", "cc-01-1998-dsepop2-fr"]
        );
        assert_eq!(listing.loose_opinions, 1);
        assert_eq!(listing.others["CCASST"], 1);
        assert_eq!(listing.others["CORES"], 1);
    }

    #[test]
    fn admissibility_is_read_from_the_operative_line() {
        let decided = |line: &str| {
            let text =
                format!("Le Comité déclare la procédure close.\n{line}\nInvite le Gouvernement.");
            outcome(EscKind::Admissibility, &json!({}), &text)
        };
        assert_eq!(
            decided("À L'UNANIMITÉ DÉCLARE LA RÉCLAMATION RECEVABLE").as_deref(),
            Some("Recevable")
        );
        assert_eq!(
            decided("UNANIMOUSLY DECLARES THE COMPLAINT INADMISSIBLE").as_deref(),
            Some("Irrecevable")
        );
        assert_eq!(
            decided("DECLARE, PAR 10 VOIX CONTRE 3, LA RECLAMATION RECEVABLE EN CE QUI CONCERNE L'ARTICLE 12, ET IRRECEVABLE POUR LE SURPLUS").as_deref(),
            Some("Partiellement recevable")
        );
        let merits = json!({"escarticleviolated": "24-00-000", "escarticlenotviolated": ""});
        assert_eq!(
            outcome(EscKind::Merits, &merits, "").as_deref(),
            Some("Violation")
        );
    }

    #[test]
    fn a_stored_text_reads_back_as_the_decision_parsed() {
        let rows = vec![row(
            "cc-160-2018-dmerits-fr",
            "FOND",
            "FRE",
            "2022-03-23",
            "Réclamation n° 160/2018",
        )];
        let listing = esc_listing(&rows);
        let decision = &listing.decisions[0];
        let body = "Comité européen des Droits sociaux\nDÉCISION SUR LE BIEN-FONDÉ\n".to_string()
            + &"Le Comité considère. ".repeat(80);
        let opinions = ["Opinion dissidente.".to_string()];
        let parsed = parse_esc_decision(decision, &decision.texts[0], &body, &opinions).unwrap();
        assert_eq!(parsed.decision.source_uid, "hudoc-esc/160-2018/merits/fr");
        assert!(parsed
            .decision
            .texte_integral_clean
            .ends_with("\n\nOpinion dissidente."));
        let back = Decision::from_source_fields(
            &parsed.decision.texte_integral_clean,
            &parsed.source_fields,
            &parsed.decision.source_uid,
        );
        assert_eq!(back.numero_dossiers, parsed.decision.numero_dossiers);
        assert_eq!(back.date_lecture.as_deref(), Some("2022-03-23"));
        assert_eq!(back.jurisdiction_type.as_deref(), Some("CEDS"));
    }
}
