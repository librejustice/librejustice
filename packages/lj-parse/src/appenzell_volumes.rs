//! Appenzell Innerrhoden's yearly volumes on entscheidsuche (`AI_XX`): the decisions of its courts
//! and of its government a year's report appends, each closed by the line naming it, « (Kantonsgericht,
//! Abteilung Verwaltungsgericht, Urteil V 39/00 vom 6. Februar 2001) », « Standeskommissionsbeschluss
//! Nr. 218 vom 17. Februar 2009 ».

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use lj_core::error::{CoreError, Result};

use crate::entscheidsuche::{
    below_floor, captured_date, clean_text, court, decision_of, language, swiss_court, text_field,
    EntscheidsucheParsed, SwissCourt,
};

/// The index's id of the yearly volumes.
pub const APPENZELL_VOLUMES: &str = "AI_XX";

/// Appenzell Innerrhoden's government, whose decisions the canton's yearly volumes carry.
pub static STANDESKOMMISSION: SwissCourt = court(
    "AI_SK",
    "AUTORITE_ADMINISTRATIVE",
    "ch_autorite_administrative_appenzell_rhodes_interieures",
    "Commission d'État (Appenzell Rhodes-Intérieures, Suisse)",
    "geo:CH-AI",
);

/// The line closing an entry: the body that decided, when named, the kind of decision, its docket
/// and its day, within brackets for a court's, `(Kantonsgerichtskommission: KSB 9/98 vom 14. April
/// 1999)`, bare for the government's or a court's of the later volumes, `Entscheid V 3-2012 vom 8.
/// Mai 2012`. A note on an appeal may run on, `(… vom 12. April 2005; eine dagegen …)`.
static CLOSING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^[ \t]*(?P<open>\()?[ \t]*(?:(?P<body>\p{Lu}[^:()\n]{2,90}?)[ \t]*[:,][ \t]*)?(?:(?P<kind>Standeskommissionsbeschluss|Urteil|Beschluss|Bescheid|Entscheid|Verfügung|Zwischenentscheid|Zwischenverfügung)[ \t]+)?(?P<docket>(?:Nr\.[ \t]*)?[A-Z]{0,4}[ \t]?\d{1,4}(?:[ \t]?[/-][ \t]?\d{2,4})?)[ \t]+vom[ \t]+(?P<day>\d{1,2})\.[ \t]*(?P<month>\p{L}+)[ \t]+(?P<year>\d{4})[ \t]*(?P<tail>[),;.]|$)",
    )
    .expect("CLOSING compiles")
});

/// A body a closing line names, which no citation of another court's ruling does.
static BODY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)kantonsgericht|bezirksgericht|verwaltungsgericht|standeskommission|aufsichtsbehörde|präsident|kommission|strafgericht|zivilgericht")
        .expect("BODY compiles")
});

/// A section's heading, which no entry runs across: the collection's, `Verwaltungs- und
/// Gerichtsentscheide`, or a body's, `2. Gerichte`. The government's entries of the volumes before
/// 2007 close on no line, so the text before the courts' heading is no court's.
static SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\d\.(?:\d\.)?\s*(?:Standeskommission|Gerichte|Kantonsgericht|Bezirksgericht|Verwaltungsgericht)|Verwaltungs- und Gerichtsentscheide|Gerichtsentscheide|Verwaltungsentscheide|Gerichte)$")
        .expect("SECTION compiles")
});

/// The note on an appeal against an entry's decision, which closes the entry.
static APPEAL_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:Die|Auf die) gegen diesen (?:Entscheid|Beschluss|Urteil)")
        .expect("APPEAL_NOTE compiles")
});

/// A heading's remains an entry does not open on: a section's number alone, `1.`, and its body.
static HEADING_REMAINS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\d\.(?:\d\.)?|Standeskommission|Anhang)$").expect("HEADING_REMAINS compiles")
});

/// The body that gave an entry's decision: the one its closing line names, else the one its
/// docket's letters stand for, `Nr.` the government's, `E` and `B` a district court's, the others
/// the cantonal court's.
fn body_of(body: &str, docket: &str) -> &'static SwissCourt {
    let district = swiss_court("AI_BZG").expect("AI_BZG is taken");
    let cantonal = swiss_court("AI_KG").expect("AI_KG is taken");
    if body.contains("Bezirksgericht") {
        district
    } else if body.contains("Standeskommission") || docket.starts_with("Nr.") {
        &STANDESKOMMISSION
    } else if !body.is_empty() {
        cantonal
    } else if docket.starts_with(['E', 'B']) {
        district
    } else {
        cantonal
    }
}

/// The entries of a yearly volume, each a decision of the body its closing line names, dated by
/// that line, its text from the line after the entry before to its own closing line. `original`
/// is the text of the volume's file, read when the index cut its text.
pub fn parse_appenzell_volume(
    raw: &str,
    original: Option<&str>,
) -> Result<Vec<EntscheidsucheParsed>> {
    let doc: Value =
        serde_json::from_str(raw).map_err(|e| CoreError::Xml(format!("entscheidsuche: {e}")))?;
    let id = text_field(&doc, &["id"]).unwrap_or_default().to_string();
    let content_type = text_field(&doc, &["attachment", "content_type"]);
    let content = original
        .or_else(|| text_field(&doc, &["attachment", "content"]))
        .unwrap_or_default()
        .replace('\0', "");
    let year: i16 = text_field(&doc, &["date"])
        .and_then(|d| d.get(..4)?.parse().ok())
        .ok_or_else(|| CoreError::Xml(format!("entscheidsuche {id}: no year")))?;
    let lines: Vec<&str> = content.lines().collect();
    let mut entries = Vec::new();
    let mut start = 0;
    let mut slugs: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        // A closing line the page broke before its day: `Kantonsgericht Appenzell I.Rh., Entscheid
        // K 7-2021`, then `vom 2. November 2021`.
        let joined;
        let (line, broken) = match lines.get(i + 1) {
            Some(next) if !CLOSING.is_match(lines[i]) && next.trim_start().starts_with("vom ") => {
                joined = format!("{} {}", lines[i].trim_end(), next.trim());
                (joined.as_str(), 1)
            }
            _ => (lines[i], 0),
        };
        let Some(c) = CLOSING.captures(line) else {
            i += 1;
            continue;
        };
        let body = c.name("body").map_or("", |b| b.as_str().trim());
        let kind = c.name("kind").map(|k| k.as_str());
        let open = c.name("open").is_some();
        let closes = (open && (kind.is_some() || !body.is_empty()))
            || matches!(kind, Some("Standeskommissionsbeschluss" | "Entscheid"));
        let day = captured_date(&c).filter(|d| (year - 3..=year + 1).contains(&d.year()));
        if !closes || (!body.is_empty() && !BODY.is_match(body)) || day.is_none() {
            i += 1;
            continue;
        }
        let mut end = i + broken;
        if open && &c["tail"] != ")" {
            while end + 1 < lines.len() && end < i + 3 && !lines[end].contains(')') {
                end += 1;
            }
        }
        // The Federal Court's word on an appeal, after the line: `Die gegen diesen Entscheid
        // erhobene Beschwerde wurde vom Bundesgericht mit Entscheid 1C_589/2022 … abgewiesen.`
        if lines.get(end + 1).is_some_and(|l| APPEAL_NOTE.is_match(l)) {
            end += 1;
            while end + 1 < lines.len() && end < i + 4 && !lines[end].trim_end().ends_with('.') {
                end += 1;
            }
        }
        let docket = c["docket"].split_whitespace().collect::<Vec<_>>().join(" ");
        let day = day.expect("checked above");
        if let Some(heading) = (start..i)
            .rev()
            .find(|&k| SECTION.is_match(lines[k].trim()))
        {
            start = heading + 1;
        }
        let own: Vec<&str> = lines[start..=end]
            .iter()
            .copied()
            .skip_while(|l| {
                let l = l.trim();
                l.is_empty() || SECTION.is_match(l) || HEADING_REMAINS.is_match(l)
            })
            .collect();
        start = end + 1;
        i = end + 1;
        let text = clean_text(&own.join("\n"), content_type);
        if below_floor(&text) {
            continue;
        }
        let mut slug = String::new();
        for ch in format!("{docket}_{day}").chars() {
            let ch = if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '-'
            };
            if !(ch == '-' && slug.ends_with('-')) {
                slug.push(ch);
            }
        }
        while slugs.contains(&slug) {
            slug.push('+');
        }
        slugs.push(slug.clone());
        let court = body_of(body, &docket);
        let line = c[0].trim().to_string();
        let source_fields = json!({
            "entscheidsuche_id": id,
            "entry": slug,
            "court": court.id,
            "chamber_id": doc.pointer("/hierarchy/2"),
            "chamber": None::<&str>,
            "date": day.to_string(),
            "date_line": line,
            "references": [docket],
            "title": text_field(&doc, &["title", "fr"]),
            "scrapedate": text_field(&doc, &["scrapedate"]),
            "content_type": content_type,
            "source_url": text_field(&doc, &["attachment", "content_url"]),
            "text_from_original": original.is_some(),
            "lang": language(&text),
        });
        let uid = format!("{id}/{slug}");
        let decision = decision_of(
            format!("entscheidsuche/{uid}"),
            &uid,
            court,
            None,
            day.to_string(),
            vec![docket],
            text,
        );
        entries.push(EntscheidsucheParsed {
            decision,
            source_fields,
            court,
        });
    }
    if entries.is_empty() {
        return Err(CoreError::Xml(format!(
            "entscheidsuche {id}: no entry closed"
        )));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY_TEXT: &str = "Der Rekurrent wünscht, dass die Schulgemeinde einen privaten \
        Fahrdienst von seinem Wohnhaus bis ins Schulhaus finanziert. Die Schulgemeinde hält einen \
        Schulweg mit der Appenzeller Bahn für zumutbar, und die Standeskommission teilt diese \
        Auffassung, da der Weg für Schüler der Primarstufe zumutbar ist und keine besonderen \
        Umstände vorliegen, die eine andere Beurteilung rechtfertigen würden.";

    /// A volume splits into its entries, each dated and placed by its closing line, a note on an
    /// appeal running on after it kept with the entry, a section heading left to none.
    #[test]
    fn a_yearly_volume_splits_into_the_decisions_its_closing_lines_name() {
        let content = format!(
            "Geschäftsbericht 2009\nAnhang\n1. Standeskommission\nArt. 19 und 62 BV; Schulweg\n{BODY_TEXT}\n\
             Standeskommissionsbeschluss Nr. 218 vom 17. Februar 2005\n2. Gerichte\n\
             Art. 22 RPG; Bauen ausserhalb der Bauzone\n{BODY_TEXT}\n\
             (Kantonsgericht Appenzell, Abteilung Verwaltungsgericht, Urteil V 21/04 vom 12. April 2005; ei-\n\
             ne dagegen erhobene Beschwerde wies das Bundesgericht ab)\n\
             Art. 82 SchKG; Rechtsöffnung\n{BODY_TEXT}\n(Bezirksgericht Appenzell, Urteil E 130/04 vom 26. September 2005)\n"
        );
        let raw = json!({"id": "AI_XX_001_Gerichtsentscheide-1_2005", "date": "2005-01-01",
            "hierarchy": ["AI", "AI_XX", "AI_XX_001"], "scrapedate": "2026-07-01",
            "attachment": {"content": content, "content_type": "application/pdf"}})
        .to_string();
        let entries = parse_appenzell_volume(&raw, None).unwrap();
        let got: Vec<_> = entries
            .iter()
            .map(|e| {
                (
                    e.court.id,
                    e.decision.date_lecture.clone().unwrap(),
                    e.decision.source_uid.clone(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "AI_SK",
                    "2005-02-17".to_string(),
                    "entscheidsuche/AI_XX_001_Gerichtsentscheide-1_2005/Nr-218_2005-02-17"
                        .to_string()
                ),
                (
                    "AI_KG",
                    "2005-04-12".to_string(),
                    "entscheidsuche/AI_XX_001_Gerichtsentscheide-1_2005/V-21-04_2005-04-12"
                        .to_string()
                ),
                (
                    "AI_BZG",
                    "2005-09-26".to_string(),
                    "entscheidsuche/AI_XX_001_Gerichtsentscheide-1_2005/E-130-04_2005-09-26"
                        .to_string()
                ),
            ]
        );
        assert!(entries[1]
            .decision
            .texte_integral_clean
            .starts_with("Art. 22 RPG"));
        assert!(entries[1]
            .decision
            .texte_integral_clean
            .contains("Bundesgericht ab)"));
        assert!(!entries[2]
            .decision
            .texte_integral_clean
            .contains("Bundesgericht"));
        assert_eq!(
            entries[0].decision.numero_dossiers,
            Some(vec!["Nr. 218".to_string()])
        );
    }
}
