//! The company agreements the DILA publishes (base ACCO): the metadata file of each one, whose
//! text is the Word or OpenDocument file it names.

use jiff::civil::Date;
use quick_xml::events::Event;
use quick_xml::Reader;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccoMeta {
    /// `ACCOTEXT…`.
    pub id: String,
    /// `ACCORD` or `AVENANT`.
    pub nature: String,
    pub title: String,
    /// The text's file under the stock's `bureautique/` folder, `/2024/12/19/T….docx`.
    pub document: String,
    /// The deposit number, `T05425061521`.
    pub number: String,
    pub siret: String,
    pub company: String,
    pub ape: Option<String>,
    pub sector: Option<String>,
    pub idcc: Option<String>,
    /// False when the parties had parts of the text left out of its publication.
    pub whole: bool,
    /// Code and label.
    pub themes: Vec<(String, String)>,
    pub unions: Vec<String>,
    pub updated: Date,
    pub deposited: Date,
    pub signed: Date,
    pub effective: Option<Date>,
    /// `None` for an agreement of no fixed term, which the file dates 2999-01-01.
    pub ends: Option<Date>,
    pub published: Date,
}

const NO_TERM: Date = jiff::civil::date(2999, 1, 1);

pub fn parse_acco_meta(xml: &str) -> Result<AccoMeta, String> {
    let mut reader = Reader::from_str(xml);
    let mut path: Vec<Vec<u8>> = Vec::new();
    let mut text = String::new();
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut themes = Vec::new();
    let mut unions = Vec::new();
    let mut code = String::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|e| format!("ACCO XML at byte {}: {e}", reader.buffer_position()))?;
        match event {
            Event::Start(e) => {
                path.push(e.local_name().as_ref().to_vec());
                text.clear();
            }
            Event::Text(t) => text.push_str(&t.xml10_content().map_err(|e| e.to_string())?),
            Event::GeneralRef(r) => match r.resolve_char_ref().map_err(|e| e.to_string())? {
                Some(c) => text.push(c),
                None => text.push(match r.decode().map_err(|e| e.to_string())?.as_ref() {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    other => return Err(format!("ACCO XML: undeclared entity &{other};")),
                }),
            },
            Event::End(_) => {
                let tag = path.pop().unwrap_or_default();
                let parent = path.last().map(Vec::as_slice);
                let value = text.trim().to_string();
                match (parent, tag.as_slice()) {
                    (Some(b"THEME" | b"SYNDICAT"), b"CODE") => code = value,
                    (Some(b"THEME"), b"LIBELLE") => themes.push((std::mem::take(&mut code), value)),
                    (Some(b"SYNDICAT"), b"LIBELLE") => unions.push(value),
                    (Some(b"META_COMMUN" | b"META_ACCO"), _) if !value.is_empty() => {
                        fields.push((String::from_utf8_lossy(&tag).into_owned(), value));
                    }
                    _ => {}
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    let required = |name: &str| field(name).ok_or_else(|| format!("no {name}"));
    let date = |name: &str| -> Result<Option<Date>, String> {
        field(name)
            .map(|d| d.parse::<Date>().map_err(|e| format!("{name} {d}: {e}")))
            .transpose()
    };
    let required_date = |name: &str| date(name)?.ok_or_else(|| format!("no {name}"));
    Ok(AccoMeta {
        id: required("ID")?,
        nature: required("NATURE")?,
        title: required("TITRE_TXT")?,
        document: required("DOCUMENT_BUREAUTIQUE")?,
        number: required("NUMERO")?,
        siret: required("SIRET")?,
        company: required("RAISON_SOCIALE")?,
        ape: field("CODE_APE"),
        sector: field("SECTEUR"),
        idcc: field("CODE_IDCC"),
        whole: field("CONFORME_VERSION_INTEGRALE").as_deref() != Some("false"),
        themes,
        unions,
        updated: required_date("DATE_MAJ")?,
        deposited: required_date("DATE_DEPOT")?,
        signed: required_date("DATE_TEXTE")?,
        effective: date("DATE_EFFET")?,
        ends: date("DATE_FIN")?.filter(|d| *d != NO_TERM),
        published: required_date("DATE_DIFFUSION")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGREEMENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<TEXTE_ACCO>
<META>
<META_COMMUN>
<ID>ACCOTEXT000055162808</ID>
<ANCIEN_ID/>
<ORIGINE>ACCO</ORIGINE>
<URL>texte/acco/ACCO/TEXT/00/00/55/16/28/ACCOTEXT000055162808.xml</URL>
<NATURE>ACCORD</NATURE>
</META_COMMUN>
<META_SPEC>
<META_ACCO>
<TITRE_TXT>Un accord relatif aux astreintes</TITRE_TXT>
<DOCUMENT_BUREAUTIQUE>/2024/12/19/T05425061521-77561551100018.docx</DOCUMENT_BUREAUTIQUE>
<NUMERO>T05425061521</NUMERO>
<SIRET>77561551100018</SIRET>
<CODE_UNITE_SIGNATAIRE>05</CODE_UNITE_SIGNATAIRE>
<DATE_MAJ>2026-11-23</DATE_MAJ>
<DATE_DEPOT>2025-03-17</DATE_DEPOT>
<DATE_TEXTE>2024-12-19</DATE_TEXTE>
<DATE_EFFET>2025-03-13</DATE_EFFET>
<DATE_FIN>2029-03-12</DATE_FIN>
<DATE_DIFFUSION>2026-11-30</DATE_DIFFUSION>
<CODE_APE>8430A</CODE_APE>
<CODE_IDCC>218</CODE_IDCC>
<RAISON_SOCIALE>CAISSE D'ASSURANCE RETRAITE ET DE LA SANTE AU TRAVAIL</RAISON_SOCIALE>
<CONFORME_VERSION_INTEGRALE>true</CONFORME_VERSION_INTEGRALE>
<SECTEUR>Activités générales de sécurité sociale</SECTEUR>
<THEMES>
<THEME>
<CODE>060</CODE>
<LIBELLE>Autres dispositions durée et aménagement du temps de travail </LIBELLE>
<GROUPE>03</GROUPE>
</THEME>
</THEMES>
<SYNDICATS>
<SYNDICAT>
<CODE>1</CODE>
<LIBELLE>CGT</LIBELLE>
</SYNDICAT>
<SYNDICAT>
<CODE>3</CODE>
<LIBELLE>CFDT</LIBELLE>
</SYNDICAT>
</SYNDICATS>
<SIGNATAIRES>
<SIGNATAIRE>91</SIGNATAIRE>
</SIGNATAIRES>
<ADRESSES_POSTALES/>
</META_ACCO>
</META_SPEC>
</META>
</TEXTE_ACCO>"#;

    #[test]
    fn an_agreement_s_metadata_are_read_with_its_themes_unions_and_term() {
        let meta = parse_acco_meta(AGREEMENT).unwrap();
        assert_eq!(meta.id, "ACCOTEXT000055162808");
        assert_eq!(meta.nature, "ACCORD");
        assert_eq!(
            meta.document,
            "/2024/12/19/T05425061521-77561551100018.docx"
        );
        assert_eq!(meta.idcc.as_deref(), Some("218"));
        assert_eq!(
            meta.themes,
            vec![(
                "060".to_string(),
                "Autres dispositions durée et aménagement du temps de travail".to_string()
            )]
        );
        assert_eq!(meta.unions, vec!["CGT", "CFDT"]);
        assert_eq!(meta.signed, jiff::civil::date(2024, 12, 19));
        assert_eq!(meta.ends, Some(jiff::civil::date(2029, 3, 12)));
        assert!(meta.whole);
    }

    #[test]
    fn an_agreement_of_no_fixed_term_has_no_end() {
        let xml = AGREEMENT
            .replace(
                "<DATE_FIN>2029-03-12</DATE_FIN>",
                "<DATE_FIN>2999-01-01</DATE_FIN>",
            )
            .replace("<CODE_IDCC>218</CODE_IDCC>", "")
            .replace(">true</CONFORME", ">false</CONFORME");
        let meta = parse_acco_meta(&xml).unwrap();
        assert_eq!(meta.ends, None);
        assert_eq!(meta.idcc, None);
        assert!(!meta.whole);
    }
}
