//! The administrative courts' open-data search API: a court's decisions over a range of reading
//! dates, and one decision with its text, each mapped onto the tribunal administratif archive
//! member that would carry it.

use serde_json::{json, Map, Value};

use lj_core::decision::Decision;
use lj_core::normalizer::clean_texte;

use crate::{assemble_metadata_header_xml, classify_uid, extract_sections_xml};

/// What the API serves of a decision under `_source`.
#[derive(Debug, Clone, PartialEq)]
pub struct OpendataHit {
    /// The archive member's file, `DTA_2115027_20220630.xml`.
    pub file: String,
    /// The court's registry code, `TA75`.
    pub court: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `TA_202206.zip/TA75/DTA_2115027_20220630.xml`, the uid the monthly archive gives it.
    pub source_uid: String,
    court_name: Option<String>,
    docket: Option<String>,
    kind: Option<String>,
    publication: Option<String>,
    formation: Option<String>,
    ecli: Option<String>,
    /// The paragraphs joined by `$$$`, served for one decision and never in a listing.
    paragraphs: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpendataRefused {
    /// The answer is not the search envelope, or a hit lacks its file, court or date.
    Shape(String),
    /// The API counts more hits than it served.
    Truncated {
        total: u64,
        served: usize,
    },
    /// The file is no tribunal administratif's, whose archives alone file members by court.
    NotTa(String),
    NoText,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OpendataParsed {
    pub decision: Decision,
    /// The `Dossier` and `Audience` scalars an archive member would carry.
    pub source_fields: Value,
}

fn scalar(source: &Value, key: &str) -> Option<String> {
    source
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn hit(source: &Value) -> Result<OpendataHit, OpendataRefused> {
    let required = |key: &str| {
        scalar(source, key).ok_or_else(|| OpendataRefused::Shape(format!("a hit without {key}")))
    };
    let (file, court, date) = (
        required("Identification")?,
        required("Code_Juridiction")?,
        required("Date_Lecture")?,
    );
    if classify_uid(&file).as_deref() != Some("TA") {
        return Err(OpendataRefused::NotTa(file));
    }
    let day: jiff::civil::Date = date
        .parse()
        .map_err(|e| OpendataRefused::Shape(format!("Date_Lecture {date}: {e}")))?;
    let source_uid = format!("TA_{:04}{:02}.zip/{court}/{file}", day.year(), day.month());
    Ok(OpendataHit {
        court_name: scalar(source, "Nom_Juridiction"),
        docket: scalar(source, "Numero_Dossier"),
        kind: scalar(source, "Type_Decision"),
        publication: scalar(source, "Code_Publication"),
        formation: scalar(source, "Formation_Jugement"),
        ecli: scalar(source, "Numero_ECLI").filter(|e| e != "undefined"),
        paragraphs: source
            .get("paragraph")
            .and_then(Value::as_str)
            .map(str::to_string),
        file,
        court,
        date,
        source_uid,
    })
}

/// Every hit of a listing or of one decision's answer, refused whole when the API counts more than
/// it served.
pub fn opendata_hits(raw: &[u8]) -> Result<Vec<OpendataHit>, OpendataRefused> {
    let answer: Value =
        serde_json::from_slice(raw).map_err(|e| OpendataRefused::Shape(e.to_string()))?;
    let hits = &answer["decisions"]["body"]["hits"];
    let total = hits["total"]["value"]
        .as_u64()
        .ok_or_else(|| OpendataRefused::Shape("no hits.total.value".to_string()))?;
    let served = hits["hits"]
        .as_array()
        .ok_or_else(|| OpendataRefused::Shape("no hits.hits".to_string()))?;
    if total != served.len() as u64 {
        return Err(OpendataRefused::Truncated {
            total,
            served: served.len(),
        });
    }
    served.iter().map(|h| hit(&h["_source"])).collect()
}

/// The decision a served hit holds, as [`crate::parse_xml`] reads its archive member: each `$$$`
/// starts a line, as each paragraph does in the archive's text.
pub fn opendata_decision(hit: &OpendataHit) -> Result<OpendataParsed, OpendataRefused> {
    let raw = hit
        .paragraphs
        .as_deref()
        .ok_or(OpendataRefused::NoText)?
        .replace("$$$", "\n");
    let clean = clean_texte(&raw);
    if clean.is_empty() {
        return Err(OpendataRefused::NoText);
    }
    let mut dossier = Map::new();
    for (key, value) in [
        ("Code_Juridiction", Some(&hit.court)),
        ("Nom_Juridiction", hit.court_name.as_ref()),
        ("Numero_Dossier", hit.docket.as_ref()),
        ("Date_Lecture", Some(&hit.date)),
        ("Type_Decision", hit.kind.as_ref()),
        ("Code_Publication", hit.publication.as_ref()),
    ] {
        if let Some(value) = value {
            dossier.insert(key.to_string(), json!(value));
        }
    }
    let mut source_fields = json!({ "Dossier": dossier });
    if let Some(formation) = &hit.formation {
        source_fields["Audience"] = json!({ "Formation_Jugement": formation });
    }
    let decision = Decision {
        source_uid: hit.source_uid.clone(),
        member_name: format!("{}/{}", hit.court, hit.file),
        ecli: hit.ecli.clone(),
        jurisdiction_source_code: Some(hit.court.clone()),
        chamber: None,
        nac: None,
        jurisdiction_name: hit.court_name.clone(),
        jurisdiction_type: classify_uid(&hit.file),
        jurisdiction_location: None,
        numero_dossier: hit.docket.clone(),
        numero_dossiers: None,
        numero_role: None,
        date_lecture: Some(hit.date.clone()),
        date_audience: None,
        date_mise_jour: None,
        formation: hit.formation.clone(),
        type_decision: hit.kind.clone(),
        type_recours: None,
        solution: None,
        publication_codes: hit.publication.iter().cloned().collect(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        sections: extract_sections_xml(&clean),
        metadata_header: assemble_metadata_header_xml(
            hit.court_name.clone(),
            Some(hit.date.clone()),
            None,
            None,
            None,
            hit.formation.clone(),
        ),
        texte_integral_raw: raw,
        texte_integral_clean: clean,
        parse_warnings: Vec::new(),
    };
    Ok(OpendataParsed {
        decision,
        source_fields,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FromSourceFields;

    const SERVED: &str = r#"{"decisions":{"body":{"hits":{"total":{"value":1},"hits":[{"_source":{"Identification":"DTA_2100001_20220630.xml","Code_Juridiction":"TA75","Nom_Juridiction":"Tribunal Administratif de Paris","Numero_ECLI":"undefined","Code_Publication":"C","Formation_Jugement":"5e Section - 2e Chambre ","Numero_Dossier":"2100001","Type_Decision":"Décision","Date_Lecture":"2022-06-30","paragraph":"Vu la procédure suivante :$$$Par une requête enregistrée le 1er mars 2021, $$$M. B A demande au tribunal :$$$1°) d'annuler la décision ;$$$Vu les autres pièces du dossier.$$$Considérant ce qui suit :  $$$1. M. A n'est pas fondé.$$$D E C I D E :$$$Article 1er : La requête est rejetée.$$$  $$$Le rapporteur,$$$","lastModified":"2022-07-02"}}]}}}}"#;

    #[test]
    fn a_served_decision_maps_onto_its_archive_member() {
        let hits = opendata_hits(SERVED.as_bytes()).unwrap();
        let parsed = opendata_decision(&hits[0]).unwrap();
        let d = &parsed.decision;
        assert_eq!(d.source_uid, "TA_202206.zip/TA75/DTA_2100001_20220630.xml");
        assert_eq!(d.member_name, "TA75/DTA_2100001_20220630.xml");
        assert_eq!(d.ecli, None);
        assert_eq!(d.jurisdiction_type.as_deref(), Some("TA"));
        assert_eq!(d.formation.as_deref(), Some("5e Section - 2e Chambre"));
        assert_eq!(d.publication_codes, vec!["C".to_string()]);
        assert_eq!(
            d.texte_integral_clean,
            "Vu la procédure suivante :\nPar une requête enregistrée le 1er mars 2021,\nM. B A demande au tribunal :\n1°) d'annuler la décision ;\nVu les autres pièces du dossier.\nConsidérant ce qui suit :\n1. M. A n'est pas fondé.\nD E C I D E :\nArticle 1er : La requête est rejetée.\n\nLe rapporteur,"
        );
        assert_eq!(
            parsed.source_fields,
            json!({
                "Dossier": {
                    "Code_Juridiction": "TA75",
                    "Nom_Juridiction": "Tribunal Administratif de Paris",
                    "Numero_Dossier": "2100001",
                    "Date_Lecture": "2022-06-30",
                    "Type_Decision": "Décision",
                    "Code_Publication": "C",
                },
                "Audience": { "Formation_Jugement": "5e Section - 2e Chambre" },
            })
        );

        let stored = Decision::from_source_fields(
            &d.texte_integral_clean,
            &parsed.source_fields,
            &d.source_uid,
        );
        assert_eq!(stored.jurisdiction_source_code, d.jurisdiction_source_code);
        assert_eq!(stored.numero_dossier, d.numero_dossier);
        assert_eq!(stored.date_lecture, d.date_lecture);
        assert_eq!(stored.type_decision, d.type_decision);
        assert_eq!(stored.metadata_header, d.metadata_header);
        assert_eq!(stored.sections, d.sections);
        let kinds: Vec<&str> = d.sections.iter().map(|s| s.kind.as_str()).collect();
        assert_eq!(kinds, ["procedure", "visa", "motivations", "dispositif"]);

        let short = SERVED.replace(r#""total":{"value":1}"#, r#""total":{"value":2}"#);
        assert_eq!(
            opendata_hits(short.as_bytes()),
            Err(OpendataRefused::Truncated {
                total: 2,
                served: 1
            })
        );
    }
}
