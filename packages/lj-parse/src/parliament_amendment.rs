//! An amendment of either chamber, one passage each: the Assemblée's JSON record, a row of the
//! Sénat's Ameli base read from its dump.

use std::collections::HashMap;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde_json::Value;

use crate::parliament::DocAuthor;
use crate::parliament_text::{article_key, pieces, text_of, Passage, Speaker, ARTICLE};
use crate::questions::{day, one_or_many, str_at, CopyRow};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amendment {
    pub uid: String,
    pub legislature: Option<u16>,
    /// The Sénat's session, `2025-2026`.
    pub session: Option<String>,
    /// The number as the chamber prints it, rectification aside: `CF207`, `I-1770`, `COM-157`.
    pub number: String,
    /// `Amendement n° 278 rect. bis au texte n° 758`, `Amendement n° CF207 au texte n° 2247`.
    pub title: String,
    pub authors: Vec<DocAuthor>,
    pub dated: Option<Date>,
    pub fate: Option<String>,
    pub url: String,
    /// Its dossier as its source names it: the Assemblée's uid, the Sénat's signet.
    pub dossier: Option<String>,
    /// The dispositif then the exposé, cut as a long report section is; none when the record has no text.
    pub passages: Vec<Passage>,
}

static BLOCK_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</(?:p|div|li|tr|h[1-6])>|<br\s*/?>").expect("regex"));

fn lines(html: &str) -> Vec<String> {
    BLOCK_END
        .split(html)
        .map(text_of)
        .filter(|l| !l.is_empty())
        .collect()
}

/// Where the amendment sits: on a subdivision, or before or after it, as an additional article.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    On,
    Before,
    After,
}

/// The heading printed for the subdivision and the bill article it amends, none for an additional one.
fn division(printed: &str, position: Position) -> (String, Option<String>) {
    let printed = printed.split_whitespace().collect::<Vec<_>>().join(" ");
    let article = ARTICLE.captures(&printed).map(|c| article_key(&c[1]));
    let target = |word: &str| match &article {
        Some(key) => format!("{word} l'article {key}"),
        None => format!("{word} {printed}"),
    };
    match position {
        Position::On => (printed.clone(), article),
        Position::Before => (target("Avant"), None),
        Position::After => (target("Après"), None),
    }
}

fn passages(
    number: &str,
    heading: String,
    bill_article: Option<String>,
    body: &str,
    exposé_label: &str,
    exposé: &str,
    speakers: Vec<Speaker>,
) -> Vec<Passage> {
    let mut text = lines(body);
    let exposé = lines(exposé);
    if !exposé.is_empty() {
        text.push(exposé_label.to_string());
        text.extend(exposé);
    }
    if text.is_empty() {
        return Vec::new();
    }
    pieces(text)
        .into_iter()
        .map(|text| Passage {
            zone: "amendment",
            label: Some(number.to_string()),
            bill_article: bill_article.clone(),
            heading: heading.clone(),
            text,
            amendments: vec![number.to_string()],
            speakers: speakers.clone(),
        })
        .collect()
}

fn speakers(authors: &[DocAuthor]) -> Vec<Speaker> {
    authors
        .iter()
        .filter_map(|a| {
            Some(Speaker {
                actor: a.actor.clone()?,
                name: a.name.clone()?,
                quality: a.quality.clone(),
            })
        })
        .collect()
}

static TEXT_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"B(?:TC)?0*(\d+)$").expect("regex"));

/// The number of the text an Assemblée amendment amends, `2247` of `PRJLANR5L17B2247`.
fn text_number(uid: &str) -> Option<&str> {
    TEXT_NUMBER
        .captures(uid)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
}

/// The object under `amendement`, read under `json/<dossier>/<text>/` in the archive.
pub fn an_amendment(record: &Value, dossier: &str) -> Result<Amendment, String> {
    let uid = str_at(record, &["uid"]).ok_or("amendment without uid")?;
    let number = str_at(record, &["identification", "numeroLong"])
        .ok_or_else(|| format!("{uid}: no number"))?;
    let legislature = str_at(record, &["legislature"]).and_then(|l| l.parse().ok());
    let signed = record.get("signataires");
    let author = signed.and_then(|s| s.get("auteur"));
    let cosigned = one_or_many(
        signed
            .and_then(|s| s.get("cosignataires"))
            .and_then(|c| c.get("acteurRef")),
    );
    // `M. Rancoule,  M. Allisio et Mme Auzanot`: one name per signatory when the counts agree, else the first alone.
    let names: Vec<String> = signed
        .and_then(|s| str_at(s, &["libelle"]))
        .map(|l| {
            text_of(l)
                .split(", ")
                .flat_map(|p| p.split(" et "))
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let zipped = names.len() == 1 + cosigned.len();
    let mut authors = vec![DocAuthor {
        name: names.first().cloned(),
        actor: author
            .and_then(|a| str_at(a, &["acteurRef"]))
            .map(str::to_string),
        quality: author
            .and_then(|a| str_at(a, &["typeAuteur"]))
            .map(str::to_string),
        organ: author
            .and_then(|a| {
                str_at(a, &["groupePolitiqueRef"]).or(str_at(a, &["auteurRapporteurOrganeRef"]))
            })
            .map(str::to_string),
    }];
    authors.extend(cosigned.iter().enumerate().map(|(i, c)| DocAuthor {
        name: zipped.then(|| names[i + 1].clone()),
        actor: c.as_str().map(str::to_string),
        ..DocAuthor::default()
    }));
    let life = record.get("cycleDeVie");
    let state = life.and_then(|l| str_at(l, &["etatDesTraitements", "etat", "libelle"]));
    let fate = life
        .and_then(|l| str_at(l, &["sort"]))
        .or(state.filter(|s| s.starts_with("Irrecevable") || s.starts_with("Retiré")))
        .map(str::to_string);
    let div = record
        .get("pointeurFragmentTexte")
        .and_then(|p| p.get("division"));
    let position = match div.and_then(|d| str_at(d, &["avant_A_Apres"])) {
        Some("Avant") => Position::Before,
        Some("Après") => Position::After,
        _ => Position::On,
    };
    let (heading, bill_article) = div
        .and_then(|d| str_at(d, &["titre"]))
        .map_or((String::new(), None), |t| division(t, position));
    let body = record.get("corps").and_then(|c| c.get("contenuAuteur"));
    let passages = passages(
        number,
        heading,
        bill_article,
        body.and_then(|b| str_at(b, &["dispositif"])).unwrap_or(""),
        "Exposé sommaire",
        body.and_then(|b| str_at(b, &["exposeSommaire"]))
            .unwrap_or(""),
        speakers(&authors),
    );
    Ok(Amendment {
        uid: uid.to_string(),
        legislature,
        session: None,
        number: number.to_string(),
        title: match str_at(record, &["texteLegislatifRef"]).and_then(text_number) {
            Some(text) => format!("Amendement n° {number} au texte n° {text}"),
            None => format!("Amendement n° {number}"),
        },
        authors,
        dated: life.and_then(|l| str_at(l, &["dateDepot"])).and_then(day),
        fate,
        url: format!(
            "https://www.assemblee-nationale.fr/dyn/{}/amendements/{uid}",
            legislature.map_or(String::new(), |l| l.to_string())
        ),
        dossier: Some(dossier.to_string()),
        passages,
    })
}

type Row = HashMap<String, String>;

/// The tables of the Ameli dump an amendment reads, besides its own.
const AMELI_TABLES: [&str; 9] = [
    "txt_ameli",
    "ses",
    "sor",
    "sub",
    "irr",
    "ent",
    "sen_ameli",
    "com_ameli",
    "grppol_ameli",
];

fn get<'r>(r: &'r Row, k: &str) -> Option<&'r str> {
    r.get(k).map(String::as_str)
}

fn owned(row: &CopyRow) -> Row {
    row.columns
        .iter()
        .filter_map(|c| row.get(c).map(|v| (c.clone(), v.to_string())))
        .collect()
}

/// The Sénat's Ameli base in two passes over its dump: `row` every line of the first, which keeps
/// each amendment's last rectification, then `amendment` each `amd` row of the second.
#[derive(Default)]
pub struct Ameli {
    tables: HashMap<String, HashMap<String, Row>>,
    /// The signatory senators of each amendment, with their rank.
    signatories: HashMap<String, Vec<(i64, String)>>,
    /// `(text, number)` to the last rectification's `(rev, id)`.
    last: HashMap<(String, String), (i64, i64)>,
}

/// After `rect.`, a Sénat amendment's rectifications past the first.
const RECTIFIED: [&str; 10] = [
    "",
    "bis",
    "ter",
    "quater",
    "quinquies",
    "sexies",
    "septies",
    "octies",
    "nonies",
    "decies",
];

impl Ameli {
    /// A row of the first pass.
    pub fn row(&mut self, table: &str, row: &CopyRow) {
        match table {
            "amd" => {
                let (Some(id), Some(txt), Some(num)) =
                    (row.get("id"), row.get("txtid"), row.get("num"))
                else {
                    return;
                };
                let id: i64 = id.parse().unwrap_or(0);
                let rev: i64 = row.get("rev").and_then(|r| r.parse().ok()).unwrap_or(0);
                let last = self
                    .last
                    .entry((txt.to_string(), num.to_string()))
                    .or_insert((rev, id));
                *last = (*last).max((rev, id));
            }
            "amdsen" => {
                let (Some(amd), Some(senator)) = (row.get("amdid"), row.get("senid")) else {
                    return;
                };
                let rank = row.get("rng").and_then(|r| r.parse().ok()).unwrap_or(0);
                self.signatories
                    .entry(amd.to_string())
                    .or_default()
                    .push((rank, senator.to_string()));
            }
            t if AMELI_TABLES.contains(&t) => {
                let key = if t.ends_with("_ameli") && t != "txt_ameli" {
                    "entid"
                } else {
                    "id"
                };
                if let Some(k) = row.get(key) {
                    self.tables
                        .entry(t.to_string())
                        .or_default()
                        .insert(k.to_string(), owned(row));
                }
            }
            _ => {}
        }
    }

    fn at(&self, table: &str, key: Option<&str>) -> Option<&Row> {
        self.tables.get(table)?.get(key?)
    }

    fn senator(&self, entity: &str) -> DocAuthor {
        let sen = self.at("sen_ameli", Some(entity));
        let name = ["qua", "prenomuse", "nomusemin"]
            .into_iter()
            .filter_map(|c| sen.and_then(|s| get(s, c)))
            .collect::<Vec<_>>()
            .join(" ");
        DocAuthor {
            name: (!name.is_empty()).then_some(name),
            actor: sen.and_then(|s| get(s, "mat")).map(str::to_string),
            ..DocAuthor::default()
        }
    }

    /// Who tabled it: the group or committee it is filed under, then its signatory senators, or
    /// the senator it is filed under when it lists none.
    fn authors(&self, amd: &Row) -> Vec<DocAuthor> {
        let entity = get(amd, "nomentid");
        let kind = self.at("ent", entity).and_then(|e| get(e, "typ"));
        let mut authors = Vec::new();
        match kind {
            Some("G") => authors.extend(self.at("grppol_ameli", entity).map(|g| DocAuthor {
                name: get(g, "lilcou").map(str::to_string),
                organ: get(g, "codint").map(str::to_string),
                ..DocAuthor::default()
            })),
            Some("C") => authors.extend(self.at("com_ameli", entity).map(|c| DocAuthor {
                name: get(c, "lil").map(str::to_string),
                organ: get(c, "codint").map(str::to_string),
                ..DocAuthor::default()
            })),
            _ => {}
        }
        let mut signed: Vec<&(i64, String)> = get(amd, "id")
            .and_then(|id| self.signatories.get(id))
            .map(|s| s.iter().collect())
            .unwrap_or_default();
        signed.sort_by_key(|(rank, _)| *rank);
        if signed.is_empty() {
            if let (Some("E"), Some(e)) = (kind, entity) {
                authors.push(self.senator(e));
            }
        }
        authors.extend(signed.into_iter().map(|(_, s)| self.senator(s)));
        authors
    }

    /// A row of the second pass, `None` for a rectification a later one replaces.
    pub fn amendment(&self, row: &CopyRow) -> Option<Result<Amendment, String>> {
        let amd = owned(row);
        let (id, txt_id, num) = (get(&amd, "id")?, get(&amd, "txtid")?, get(&amd, "num")?);
        let rev: i64 = get(&amd, "rev").and_then(|r| r.parse().ok()).unwrap_or(0);
        if self.last.get(&(txt_id.to_string(), num.to_string()))
            != Some(&(rev, id.parse().unwrap_or(0)))
        {
            return None;
        }
        Some(self.read(&amd, txt_id, num, rev))
    }

    fn read(&self, amd: &Row, txt_id: &str, num: &str, rev: i64) -> Result<Amendment, String> {
        let id = get(amd, "id").unwrap_or_default();
        let txt = self
            .at("txt_ameli", Some(txt_id))
            .ok_or_else(|| format!("amendment {id}: no text {txt_id}"))?;
        let year: i16 = self
            .at("ses", get(txt, "sesdepid"))
            .and_then(|s| get(s, "ann"))
            .and_then(|a| a.parse().ok())
            .ok_or_else(|| format!("amendment {id}: no session"))?;
        let text_num = get(txt, "num").unwrap_or_default();
        let committee = get(txt, "txttyp") == Some("C");
        let session = format!("{year}-{}", year + 1);
        let printed = match RECTIFIED.get((rev - 1) as usize) {
            _ if rev == 0 => num.to_string(),
            Some(&"") => format!("{num} rect."),
            Some(suffix) => format!("{num} rect. {suffix}"),
            None => format!("{num} rect. {rev}"),
        };
        let fate = get(amd, "sorid")
            .and_then(|s| self.at("sor", Some(s)))
            .and_then(|s| get(s, "lib"))
            .or_else(|| {
                self.at("irr", get(amd, "irrid"))
                    .and_then(|i| get(i, "libirr"))
            })
            .map(str::to_string);
        let position = match get(amd, "subpos").and_then(|p| p.parse::<i64>().ok()) {
            Some(p) if p < 0 => Position::Before,
            Some(p) if p > 0 => Position::After,
            _ => Position::On,
        };
        let (heading, bill_article) = self
            .at("sub", get(amd, "subid"))
            .and_then(|s| get(s, "lib"))
            .map_or((String::new(), None), |l| division(l, position));
        let authors = self.authors(amd);
        let passages = passages(
            &printed,
            heading,
            bill_article,
            get(amd, "dis").unwrap_or(""),
            "Objet",
            get(amd, "obj").unwrap_or(""),
            speakers(&authors),
        )
        .into_iter()
        .map(|p| Passage {
            amendments: vec![num.to_string()],
            ..p
        })
        .collect();
        Ok(Amendment {
            uid: format!("amdt{:02}-{text_num}-{num}", year % 100),
            legislature: None,
            session: Some(session.clone()),
            number: num.to_string(),
            title: format!("Amendement n° {printed} au texte n° {text_num}"),
            authors,
            dated: get(amd, "datdep").and_then(day),
            fate,
            url: format!(
                "https://www.senat.fr/amendements/{}{session}/{text_num}/Amdt_{num}.html",
                if committee { "commissions/" } else { "" }
            ),
            dossier: get(txt, "doslegsignet").map(str::to_string),
            passages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_assemblee_amendment_after_an_article_names_its_signatories_and_no_bill_article() {
        let record: Value = serde_json::from_str(
            r#"{"uid": "AMANR5L17PO838901B3210P1D1N000666", "legislature": "17",
            "identification": {"numeroLong": "I-666", "numeroRect": "0"},
            "texteLegislatifRef": "PRJLANR5L17B3210",
            "signataires": {"auteur": {"typeAuteur": "Député", "acteurRef": "PA795778", "groupePolitiqueRef": "PO845401"},
                "cosignataires": {"acteurRef": ["PA1", "PA2"]},
                "libelle": "M. Tanguy,  Mme Blanc et M. Bovet"},
            "pointeurFragmentTexte": {"division": {"titre": "Article 4", "avant_A_Apres": "Après"}},
            "corps": {"contenuAuteur": {"dispositif": "<p>I.&nbsp;&#x2013; L&#x2019;article 167 <i>bis</i> est abrog&#x00E9;.</p><p>II. &#x2013; Gage.</p>",
                "exposeSommaire": "<p>Cet amendement supprime.</p>"}},
            "cycleDeVie": {"dateDepot": "2026-10-20", "etatDesTraitements": {"etat": {"libelle": "Discuté"}}, "sort": "Rejeté"}}"#,
        )
        .unwrap();
        let a = an_amendment(&record, "DLR5L17N52100").unwrap();
        assert_eq!(a.title, "Amendement n° I-666 au texte n° 3210");
        assert_eq!(a.fate.as_deref(), Some("Rejeté"));
        assert_eq!(
            a.url,
            "https://www.assemblee-nationale.fr/dyn/17/amendements/AMANR5L17PO838901B3210P1D1N000666"
        );
        let names: Vec<_> = a.authors.iter().map(|x| x.name.as_deref()).collect();
        assert_eq!(
            names,
            [Some("M. Tanguy"), Some("Mme Blanc"), Some("M. Bovet")]
        );
        let [p] = a.passages.as_slice() else {
            panic!("{:?}", a.passages)
        };
        assert_eq!(p.heading, "Après l'article 4");
        assert_eq!(p.bill_article, None);
        assert_eq!(
            p.text,
            "I. \u{2013} L\u{2019}article 167 bis est abrogé.\nII. \u{2013} Gage.\nExposé sommaire\nCet amendement supprime."
        );
        assert_eq!(p.speakers.len(), 3);
    }

    fn copy<'a>(columns: &'a [String], line: &str) -> CopyRow<'a> {
        CopyRow {
            columns,
            values: crate::questions::copy_values(line),
        }
    }

    #[test]
    fn a_senat_amendment_keeps_its_last_rectification_with_its_text_fate_and_signatories() {
        let cols = |c: &str| c.split(' ').map(str::to_string).collect::<Vec<_>>();
        let amd = cols("id txtid num rev sorid subid subpos nomentid datdep dis obj irrid");
        let mut base = Ameli::default();
        let rows = [
            "10538\t311\t98\t0\t\\N\t6116\t0\t116\t2003-03-19 00:00:00\t<p>Supprimer.</p>\t\\N\t\\N",
            "10883\t311\t98\t1\tA\t6116\t0\t116\t2003-03-25 18:22:21\t<p>Supprimer cet article.</p>\t<p>Coh&#233;rence.</p>\t\\N",
        ];
        for r in rows {
            base.row("amd", &copy(&amd, r));
        }
        let tables = [
            (
                "txt_ameli",
                "id num sesdepid txttyp doslegsignet",
                "311\t170\t5\tS\tpjl02-170",
            ),
            ("ses", "id ann", "5\t2002"),
            ("sor", "id lib", "A\tAdopté"),
            ("sub", "id lib", "6116\tArticle 18\u{a0}bis"),
            ("ent", "id typ", "116\tG"),
            (
                "grppol_ameli",
                "entid lilcou codint",
                "116\tgroupe socialiste\tSOC",
            ),
            (
                "sen_ameli",
                "entid mat qua prenomuse nomusemin",
                "573\t89017R\tM.\tBruno\tSido",
            ),
        ];
        for (t, c, r) in tables {
            base.row(t, &copy(&cols(c), r));
        }
        let signed = cols("amdid senid rng");
        base.row("amdsen", &copy(&signed, "10883\t573\t0"));
        assert!(base.amendment(&copy(&amd, rows[0])).is_none());
        let a = base.amendment(&copy(&amd, rows[1])).unwrap().unwrap();
        assert_eq!(a.uid, "amdt02-170-98");
        assert_eq!(a.title, "Amendement n° 98 rect. au texte n° 170");
        assert_eq!(a.fate.as_deref(), Some("Adopté"));
        assert_eq!(a.dossier.as_deref(), Some("pjl02-170"));
        assert_eq!(
            a.url,
            "https://www.senat.fr/amendements/2002-2003/170/Amdt_98.html"
        );
        let names: Vec<_> = a.authors.iter().map(|x| x.name.as_deref()).collect();
        assert_eq!(names, [Some("groupe socialiste"), Some("M. Bruno Sido")]);
        let [p] = a.passages.as_slice() else {
            panic!("{:?}", a.passages)
        };
        assert_eq!(p.bill_article.as_deref(), Some("18 bis"));
        assert_eq!(p.amendments, ["98"]);
        assert_eq!(p.label.as_deref(), Some("98 rect."));
        assert_eq!(p.text, "Supprimer cet article.\nObjet\nCohérence.");
    }
}
