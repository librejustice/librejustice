//! Parliamentary dossiers and their documents: the Assemblée's open data, the Sénat's `dosleg` base.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;
use serde_json::Value;

use crate::questions::{an_legislature, day, one_or_many, str_at, Chamber, CopyRow};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dossier {
    /// Every id a chamber gives it, the preferred first: `DLR5L17N54083`, `pjl25-635`.
    pub ids: Vec<String>,
    pub title: String,
    /// `pjl`, `ppl`, `ppr`, `cvn` as the Sénat groups them, and `info`, `enquete`, `other`.
    pub kind: String,
    /// `pending`, `promulgated`, `adopted`, `rejected`, `lapsed`, `withdrawn`, `merged`.
    pub state: String,
    pub opened: Option<Date>,
    pub closed: Option<Date>,
    pub law: Option<Law>,
    /// The Assemblée's acts in their order, a step per act with no act under it; none from the Sénat.
    pub procedure: Vec<Step>,
}

/// An act of a dossier's procedure, under its stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The stage's code and label as the Assemblée prints them: `SN1`, `1ère lecture`.
    pub stage: String,
    pub stage_label: String,
    /// `AN1-COM-FOND-RAPPORT`, `Dépôt de rapport`.
    pub code: String,
    pub label: String,
    pub dated: Option<Date>,
    /// The organ acting, when it is not the stage's own: a committee within a reading.
    pub organ: Option<String>,
    /// Actor ids.
    pub rapporteurs: Vec<String>,
    /// The documents it names, by their ids.
    pub texts: Vec<String>,
    /// `adopté`, `Accord`.
    pub outcome: Option<String>,
}

/// The law a dossier gave, as its chamber names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Law {
    /// `2023-1196`.
    pub number: Option<String>,
    pub nor: Option<String>,
    pub jorftext: Option<String>,
    pub signed: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// Its id, then the other chamber's for it.
    pub ids: Vec<String>,
    pub chamber: Chamber,
    /// The Assemblée's type codes (`PRJL`, `PION`, `RAPP`…), `TA` a text adopted in sitting, `TCOM` a committee's.
    pub kind: String,
    pub legislature: Option<u16>,
    /// The Sénat's session, `2025-2026`.
    pub session: Option<String>,
    pub number: Option<String>,
    pub title: Option<String>,
    pub authors: Vec<DocAuthor>,
    pub dated: Option<Date>,
    pub url: Option<String>,
    /// The id of its dossier as its source names it.
    pub dossier: Option<String>,
    pub fate: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocAuthor {
    pub name: Option<String>,
    pub actor: Option<String>,
    /// `rapporteur`, `auteur`.
    pub quality: Option<String>,
    /// A committee or a chamber's organ.
    pub organ: Option<String>,
}

static SENAT_SIGNET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"senat\.fr/(?:dossier-legislatif|dossierleg)/([a-z0-9-]+?)\.html").unwrap()
});
static JORFTEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"JORFTEXT\d{12}").unwrap());
static TA_UID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:BTA|TAP)0*(\d+)$").unwrap());

/// The edition a chamber's document id names after its legislature: `BTA` and `TAP` an adopted
/// text, `BTC` a committee's.
static EDITION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"R5[LS]\d+(BTA|TAP|BTC)\d+$").unwrap());

fn edition_kind<'a>(uid: &str, classified: &'a str) -> &'a str {
    match EDITION
        .captures(uid)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
    {
        Some("BTA" | "TAP") => "TA",
        Some("BTC") => "TCOM",
        _ => classified,
    }
}

/// The Sénat's session of a day: from 1 October to 30 September.
fn senat_session(on: Date) -> i16 {
    if on.month() >= 10 {
        on.year()
    } else {
        on.year() - 1
    }
}

fn session_label(start: i16) -> String {
    format!("{start}-{}", start + 1)
}

/// Each act of a dossier, depth first.
fn acts(node: Option<&Value>, out: &mut Vec<Value>) {
    for act in one_or_many(node.and_then(|n| n.get("acteLegislatif"))) {
        out.push(act.clone());
        acts(act.get("actesLegislatifs"), out);
    }
}

fn label_of(act: &Value) -> Option<String> {
    let label = str_at(act, &["libelleActe", "libelleCourt"])
        .or_else(|| str_at(act, &["libelleActe", "nomCanonique"]))?;
    Some(label.trim_end_matches('.').to_string())
}

fn steps(stage: &Value, node: Option<&Value>, out: &mut Vec<Step>) {
    for act in one_or_many(node.and_then(|n| n.get("acteLegislatif"))) {
        let children = act.get("actesLegislatifs").filter(|c| !c.is_null());
        if children.is_some() {
            steps(stage, children, out);
            continue;
        }
        let texts = [
            str_at(act, &["texteAssocie"]),
            str_at(act, &["texteAdopte"]),
        ]
        .into_iter()
        .flatten()
        .chain(
            one_or_many(
                act.get("textesAssocies")
                    .and_then(|t| t.get("texteAssocie")),
            )
            .into_iter()
            .filter_map(|t| str_at(t, &["refTexteAssocie"])),
        )
        .map(str::to_string)
        .collect();
        out.push(Step {
            stage: str_at(stage, &["codeActe"]).unwrap_or_default().to_string(),
            stage_label: label_of(stage).unwrap_or_default(),
            code: str_at(act, &["codeActe"]).unwrap_or_default().to_string(),
            label: label_of(act).unwrap_or_default(),
            dated: str_at(act, &["dateActe"]).and_then(day),
            organ: str_at(act, &["organeRef"])
                .filter(|o| Some(*o) != str_at(stage, &["organeRef"]))
                .map(str::to_string),
            rapporteurs: one_or_many(act.get("rapporteurs").and_then(|r| r.get("rapporteur")))
                .into_iter()
                .filter_map(|r| str_at(r, &["acteurRef"]))
                .map(str::to_string)
                .collect(),
            texts,
            outcome: str_at(act, &["statutConclusion", "libelle"]).map(str::to_string),
        });
    }
}

fn an_kind(procedure: &str, first: Option<&str>) -> &'static str {
    match procedure {
        "1" | "3" | "4" | "21" | "33" => "pjl",
        "2" | "23" => "ppl",
        "5" | "7" => match first {
            Some(uid) if uid.starts_with("PRJL") => "pjl",
            _ => "ppl",
        },
        "6" => "cvn",
        "8" | "22" => "ppr",
        "10" | "19" => "info",
        "9" => "enquete",
        _ => "other",
    }
}

/// The object under `dossierParlementaire`: its acts give its dates, its fate and its law.
pub fn an_dossier(record: &Value) -> Result<Dossier, String> {
    let uid = str_at(record, &["uid"]).ok_or("dossier without uid")?;
    let title =
        str_at(record, &["titreDossier", "titre"]).ok_or_else(|| format!("{uid}: no title"))?;
    let mut all = Vec::new();
    acts(record.get("actesLegislatifs"), &mut all);
    let first = all
        .iter()
        .find_map(|a| str_at(a, &["texteAssocie"]))
        .map(str::to_string);
    let procedure_code = str_at(record, &["procedureParlementaire", "code"]).unwrap_or("");
    let dates: Vec<Date> = all
        .iter()
        .filter_map(|a| str_at(a, &["dateActe"]).and_then(day))
        .collect();
    let promulgation = all
        .iter()
        .find(|a| str_at(a, &["codeActe"]) == Some("PROM-PUB"));
    let law = promulgation.map(|p| Law {
        number: str_at(p, &["codeLoi"]).map(str::to_string),
        nor: str_at(p, &["infoJO", "referenceNOR"]).map(str::to_string),
        jorftext: str_at(p, &["infoJO", "urlLegifrance"])
            .and_then(|u| JORFTEXT.find(u))
            .map(|m| m.as_str().to_string()),
        signed: str_at(p, &["dateActe"]).and_then(day),
    });
    let withdrawn = all
        .iter()
        .any(|a| str_at(a, &["@xsi:type"]) == Some("RetraitInitiative_Type"));
    let state = if law.is_some() {
        "promulgated"
    } else if record.get("fusionDossier").is_some_and(|f| !f.is_null()) {
        "merged"
    } else if withdrawn {
        "withdrawn"
    } else {
        "pending"
    };
    let mut ids = vec![uid.to_string()];
    if let Some(signet) = str_at(record, &["titreDossier", "senatChemin"])
        .and_then(|u| SENAT_SIGNET.captures(u))
        .map(|c| c[1].to_string())
    {
        ids.push(signet);
    }
    let mut procedure = Vec::new();
    for stage in one_or_many(
        record
            .get("actesLegislatifs")
            .and_then(|a| a.get("acteLegislatif")),
    ) {
        steps(stage, stage.get("actesLegislatifs"), &mut procedure);
    }
    Ok(Dossier {
        ids,
        title: title.to_string(),
        kind: an_kind(procedure_code, first.as_deref()).to_string(),
        state: state.to_string(),
        opened: dates.iter().min().copied(),
        closed: law.as_ref().and_then(|l| l.signed),
        law,
        procedure,
    })
}

/// The texts adopted in sitting a dossier's acts name, which the referential has no record for.
pub fn an_adopted_texts(record: &Value) -> Vec<Document> {
    let dossier = str_at(record, &["uid"]).map(str::to_string);
    let mut all = Vec::new();
    acts(record.get("actesLegislatifs"), &mut all);
    let mut seen = BTreeMap::new();
    for act in &all {
        let Some(uid) = str_at(act, &["texteAdopte"]) else {
            continue;
        };
        let Some(number) = TA_UID.captures(uid).map(|c| c[1].to_string()) else {
            continue;
        };
        let dated = str_at(act, &["dateActe"]).and_then(day);
        seen.entry(uid.to_string()).or_insert_with(|| {
            let senat = uid.get(4..6) == Some("SN");
            Document {
                ids: vec![uid.to_string()],
                chamber: if senat {
                    Chamber::Senat
                } else {
                    Chamber::Assemblee
                },
                kind: "TA".to_string(),
                legislature: if senat {
                    None
                } else {
                    dated.and_then(an_legislature)
                },
                session: senat
                    .then(|| dated.map(|d| session_label(senat_session(d))))
                    .flatten(),
                number: Some(number),
                title: None,
                authors: Vec::new(),
                dated,
                url: None,
                dossier: dossier.clone(),
                fate: None,
            }
        });
    }
    seen.into_values().collect()
}

/// The object under `document`; a Sénat document the referential names keeps its `SNR5` uid here.
pub fn an_document(record: &Value) -> Result<Document, String> {
    let uid = str_at(record, &["uid"]).ok_or("document without uid")?;
    let senat = uid.get(4..6) == Some("SN");
    let kind = str_at(record, &["classification", "type", "code"])
        .ok_or_else(|| format!("{uid}: no type"))?;
    let kind = edition_kind(uid, kind);
    // A text adopted in sitting has no filing date; it is created the day of its sitting.
    let dated = str_at(record, &["cycleDeVie", "chrono", "dateDepot"])
        .or_else(|| {
            (kind == "TA")
                .then(|| str_at(record, &["cycleDeVie", "chrono", "dateCreation"]))
                .flatten()
        })
        .and_then(day);
    let authors = one_or_many(record.get("auteurs").and_then(|a| a.get("auteur")))
        .into_iter()
        .map(|a| DocAuthor {
            name: None,
            actor: str_at(a, &["acteur", "acteurRef"]).map(str::to_string),
            quality: str_at(a, &["acteur", "qualite"]).map(str::to_string),
            organ: str_at(a, &["organe", "organeRef"]).map(str::to_string),
        })
        .collect();
    Ok(Document {
        ids: vec![uid.to_string()],
        chamber: if senat {
            Chamber::Senat
        } else {
            Chamber::Assemblee
        },
        kind: kind.to_string(),
        legislature: str_at(record, &["legislature"]).and_then(|l| l.parse().ok()),
        session: senat
            .then(|| dated.map(|d| session_label(senat_session(d))))
            .flatten(),
        number: str_at(record, &["notice", "numNotice"]).map(str::to_string),
        title: str_at(record, &["titres", "titrePrincipal"]).map(str::to_string),
        authors,
        dated,
        url: (!senat)
            .then(|| format!("https://www.assemblee-nationale.fr/dyn/opendata/{uid}.html")),
        dossier: str_at(record, &["dossierRef"]).map(str::to_string),
        fate: str_at(record, &["classification", "statutAdoption"]).map(str::to_string),
    })
}

/// An actor or an organ of the Assemblée's register, the record under `acteur` or `organe`: its
/// uid and its name, `M. Erwan Balanant`, `Commission des lois …`.
pub fn an_register_entry(record: &Value) -> Option<(String, String)> {
    if let Some(actor) = record.get("acteur") {
        let ident = actor.get("etatCivil")?.get("ident")?;
        let name = ["civ", "prenom", "nom"]
            .iter()
            .filter_map(|k| str_at(ident, &[k]))
            .collect::<Vec<_>>()
            .join(" ");
        let uid = str_at(actor, &["uid", "#text"])?;
        return (!name.is_empty()).then(|| (uid.to_string(), name));
    }
    let organ = record.get("organe")?;
    Some((
        str_at(organ, &["uid"])?.to_string(),
        str_at(organ, &["libelle"])?.to_string(),
    ))
}

type Row = HashMap<String, String>;

/// The Sénat's `dosleg` dump read table by table, joined once every table is in.
#[derive(Default)]
pub struct Dosleg {
    tables: HashMap<String, Vec<Row>>,
}

const DOSLEG_TABLES: [&str; 12] = [
    "loi",
    "typloi",
    "lecture",
    "lecass",
    "texte",
    "oritxt",
    "rap",
    "lecassrap",
    "raporg",
    "ecr",
    "auteur",
    "org",
];

fn get<'r>(r: &'r Row, k: &str) -> Option<&'r str> {
    r.get(k).map(String::as_str)
}

impl Dosleg {
    /// Keeps a row of a table the join reads.
    pub fn row(&mut self, table: &str, row: &CopyRow) {
        if !DOSLEG_TABLES.contains(&table) {
            return;
        }
        let values = row
            .columns
            .iter()
            .filter_map(|c| row.get(c).map(|v| (c.clone(), v.to_string())))
            .collect();
        self.tables
            .entry(table.to_string())
            .or_default()
            .push(values);
    }

    fn rows(&self, table: &str) -> &[Row] {
        self.tables.get(table).map_or(&[], Vec::as_slice)
    }

    fn by(&self, table: &str, key: &str) -> HashMap<&str, &Row> {
        self.rows(table)
            .iter()
            .filter_map(|r| get(r, key).map(|k| (k, r)))
            .collect()
    }

    /// Each dossier with its law, each document under its own chamber's id, and the rows left out.
    pub fn finish(&self) -> (Vec<Dossier>, Vec<Document>, usize) {
        let typloi = self.by("typloi", "typloicod");
        let oritxt = self.by("oritxt", "oritxtcod");
        let lecture = self.by("lecture", "lecidt");
        let lecass = self.by("lecass", "lecassidt");
        let loi = self.by("loi", "loicod");
        let org = self.by("org", "orgcod");
        let auteur = self.by("auteur", "autcod");
        let raporg = self.by("raporg", "rapcod");

        let dossier_of = |lecassidt: &str| -> Option<&Row> {
            let la = lecass.get(lecassidt)?;
            let lec = lecture.get(get(la, "lecidt")?)?;
            loi.get(get(lec, "loicod")?).copied()
        };
        let group_of = |l: &Row| -> String {
            get(l, "typloicod")
                .and_then(|t| typloi.get(t))
                .and_then(|t| get(t, "groupe"))
                .unwrap_or("other")
                .to_string()
        };
        let law_title = |l: &Row| get(l, "loiint").or(get(l, "loitit")).map(str::to_string);

        let mut dossiers = Vec::new();
        for l in self.rows("loi") {
            let Some(signet) = get(l, "signet") else {
                continue;
            };
            let label = get(l, "typloicod")
                .and_then(|t| typloi.get(t))
                .and_then(|t| get(t, "typloiden"));
            let title = [label, get(l, "loiint").or(get(l, "loitit"))]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            let group = group_of(l);
            let state = match get(l, "etaloicod") {
                Some("02") => "merged",
                Some("03") => "rejected",
                Some("04") if group == "ppr" => "adopted",
                Some("04") => "promulgated",
                Some("05") => "lapsed",
                Some("06") => "withdrawn",
                _ => "pending",
            };
            let signed = get(l, "date_loi").and_then(day);
            let law = (state == "promulgated").then(|| Law {
                number: get(l, "numero").map(str::to_string),
                nor: None,
                jorftext: get(l, "url_jo")
                    .and_then(|u| JORFTEXT.find(u))
                    .map(|m| m.as_str().to_string()),
                signed,
            });
            // `signetalt` is free text, « pjl » or « Inde » on several bills: no id to join on.
            dossiers.push(Dossier {
                ids: vec![signet.to_string()],
                title: if title.is_empty() {
                    signet.to_string()
                } else {
                    title
                },
                kind: group,
                state: state.to_string(),
                opened: None,
                closed: signed,
                law,
                procedure: Vec::new(),
            });
        }

        let mut writers: HashMap<(&str, &str), Vec<DocAuthor>> = HashMap::new();
        for e in self.rows("ecr") {
            let key = match get(e, "typedoc") {
                Some("R") => ("R", get(e, "rapcod").unwrap_or("")),
                Some("T") => ("T", get(e, "texcod").unwrap_or("")),
                _ => continue,
            };
            let name = get(e, "autcod").and_then(|a| auteur.get(a)).map(|a| {
                [get(a, "prenom"), get(a, "nomuse")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
            writers.entry(key).or_default().push(DocAuthor {
                name,
                actor: get(e, "autcod").map(str::to_string),
                quality: get(e, "ecrqua").map(str::to_string),
                organ: None,
            });
        }

        let mut documents = Vec::new();
        let mut skipped = 0;
        for t in self.rows("texte") {
            let lecassidt = get(t, "lecassidt").unwrap_or("");
            let Some(la) = lecass.get(lecassidt) else {
                skipped += 1;
                continue;
            };
            let l = dossier_of(lecassidt);
            let ori = get(t, "oritxtcod").and_then(|o| oritxt.get(o));
            let url = get(t, "texurl").unwrap_or("");
            let chamber = match ori.and_then(|o| get(o, "codass")).or(get(la, "codass")) {
                Some("A") => Chamber::Assemblee,
                Some("S") => Chamber::Senat,
                _ if url.contains("assemblee-nationale") => Chamber::Assemblee,
                _ => Chamber::Senat,
            };
            let bill = match l.map(group_of).as_deref() {
                Some("ppl") => "PION",
                Some("ppr") => "PNRE",
                _ => "PRJL",
            };
            let kind = match ori.and_then(|o| get(o, "oriordre")) {
                Some("1") => "TA",
                Some("2") => "TCOM",
                _ => bill,
            };
            let dated = get(t, "txtoritxtdat").or(get(t, "texdatsea")).and_then(day);
            let session: Option<i16> = get(t, "sesann")
                .and_then(|s| s.parse().ok())
                .filter(|s| *s > 0)
                .or(dated.map(senat_session));
            let Some(number) = get(t, "texnum")
                .map(|n| n.trim_start_matches('0').to_string())
                .filter(|n| !n.is_empty())
            else {
                skipped += 1;
                continue;
            };
            let id = match chamber {
                Chamber::Senat => senat_text_id(url, kind, bill, session, &number),
                Chamber::Assemblee => an_minted_id(kind, bill, dated, &number),
            };
            let Some(id) = id else {
                skipped += 1;
                continue;
            };
            documents.push(Document {
                ids: vec![id],
                chamber,
                kind: kind.to_string(),
                legislature: match chamber {
                    Chamber::Assemblee => dated.and_then(an_legislature),
                    Chamber::Senat => None,
                },
                session: (chamber == Chamber::Senat)
                    .then(|| session.map(session_label))
                    .flatten(),
                number: Some(number),
                title: l.and_then(law_title),
                authors: get(t, "texcod")
                    .and_then(|c| writers.get(&("T", c)))
                    .cloned()
                    .unwrap_or_default(),
                dated,
                url: text_url(url),
                dossier: l.and_then(|l| get(l, "signet")).map(str::to_string),
                fate: ori.and_then(|o| get(o, "oritxtlib")).map(str::to_string),
            });
        }

        let mut rap_dossier: HashMap<&str, &str> = HashMap::new();
        for lr in self.rows("lecassrap") {
            if let (Some(rap), Some(signet)) = (
                get(lr, "rapcod"),
                get(lr, "lecassidt")
                    .and_then(dossier_of)
                    .and_then(|l| get(l, "signet")),
            ) {
                rap_dossier.entry(rap).or_insert(signet);
            }
        }
        for r in self.rows("rap") {
            let url = get(r, "rapurl").unwrap_or("");
            let chamber = if url.contains("assemblee-nationale") {
                Chamber::Assemblee
            } else {
                Chamber::Senat
            };
            let denomination = get(r, "coddenrap");
            let kind = match denomination {
                Some("LEGIS" | "SUPPL" | "GENER") => "RAPP",
                Some("AVISL") => "AVIS",
                _ => "RINF",
            };
            let Some(number) = get(r, "rapnum")
                .map(|n| n.trim_start_matches('0').to_string())
                .filter(|n| !n.is_empty())
            else {
                skipped += 1;
                continue;
            };
            let dated = get(r, "date_depot").and_then(day);
            let session: Option<i16> = get(r, "sesann")
                .and_then(|s| s.parse().ok())
                .filter(|s| *s > 0)
                .or(dated.map(senat_session));
            let id = match chamber {
                Chamber::Senat => senat_report_id(url, denomination, session, &number),
                Chamber::Assemblee => an_minted_id(kind, kind, dated, &number),
            };
            let Some(id) = id else {
                skipped += 1;
                continue;
            };
            let rapcod = get(r, "rapcod").unwrap_or("");
            let mut authors = writers.get(&("R", rapcod)).cloned().unwrap_or_default();
            if let Some(organ) = raporg.get(rapcod).and_then(|o| get(o, "orgcod")) {
                authors.push(DocAuthor {
                    name: org
                        .get(organ)
                        .and_then(|o| get(o, "orgnom"))
                        .map(str::to_string),
                    organ: Some(organ.to_string()),
                    ..DocAuthor::default()
                });
            }
            documents.push(Document {
                ids: vec![id],
                chamber,
                kind: kind.to_string(),
                legislature: match chamber {
                    Chamber::Assemblee => dated.and_then(an_legislature),
                    Chamber::Senat => None,
                },
                session: (chamber == Chamber::Senat)
                    .then(|| session.map(session_label))
                    .flatten(),
                number: Some(number),
                title: get(r, "raptil").or(get(r, "raptitcou")).map(str::to_string),
                authors,
                dated,
                url: report_url(url),
                dossier: rap_dossier.get(rapcod).map(|s| s.to_string()),
                fate: None,
            });
        }
        (dossiers, documents, skipped)
    }
}

/// A Sénat text's file name (`pjl22-710`, `ta1991_1992_0009`), else the one its kind and number give.
fn senat_text_id(
    url: &str,
    kind: &str,
    bill: &str,
    session: Option<i16>,
    number: &str,
) -> Option<String> {
    if !url.is_empty() && !url.starts_with("http") {
        let file = url.rsplit('/').next()?;
        let stem = file.split(['.', '#']).next()?;
        if !stem.is_empty() {
            return Some(stem.to_string());
        }
    }
    let yy = session? % 100;
    let n: u32 = number.parse().ok()?;
    let prefix = match (kind, bill) {
        ("TA", _) => "tas",
        (_, "PION") => "ppl",
        (_, "PNRE") => "ppr",
        _ => "pjl",
    };
    Some(format!("{prefix}{yy:02}-{n:03}"))
}

/// A Sénat report's folder (`l25-762`) or scan (`i1994_1995_0323`), else the name its kind gives.
fn senat_report_id(
    url: &str,
    denomination: Option<&str>,
    session: Option<i16>,
    number: &str,
) -> Option<String> {
    if !url.is_empty() && !url.starts_with("http") {
        let file = url.rsplit('/').next()?;
        let stem = if file.ends_with(".pdf") {
            file.split('.').next()?
        } else {
            url.split('/').next()?
        };
        if !stem.is_empty() {
            return Some(stem.to_string());
        }
    }
    let yy = session? % 100;
    let n: u32 = number.parse().ok()?;
    let prefix = match denomination {
        Some("LEGIS" | "SUPPL" | "GENER") => "l",
        Some("AVISL") => "a",
        _ => "r",
    };
    Some(format!("{prefix}{yy:02}-{n:03}"))
}

/// The uid the Assemblée's referential gives a document, for the legislatures before its open data.
fn an_minted_id(kind: &str, bill: &str, dated: Option<Date>, number: &str) -> Option<String> {
    let legislature = dated.and_then(an_legislature)?;
    if legislature >= 15 {
        return None;
    }
    let n: u32 = number.parse().ok()?;
    match kind {
        "TA" => Some(format!("{bill}ANR5L{legislature}BTA{n:04}")),
        "TCOM" => None,
        _ => Some(format!("{kind}ANR5L{legislature}B{n:04}")),
    }
}

fn text_url(url: &str) -> Option<String> {
    match url {
        "" => None,
        u if u.starts_with("http") => Some(u.to_string()),
        u => Some(format!("https://www.senat.fr/leg/{u}")),
    }
}

fn report_url(url: &str) -> Option<String> {
    match url {
        "" => None,
        u if u.starts_with("http") => Some(u.to_string()),
        u => Some(format!("https://www.senat.fr/rap/{u}")),
    }
}

/// A document's number series: the Sénat's per session, the Assemblée's per legislature, texts adopted apart.
pub fn numbering(d: &Document) -> Option<(Chamber, String, bool, u32)> {
    let n: u32 = d.number.as_deref()?.parse().ok()?;
    let series = match d.chamber {
        Chamber::Senat => d.session.clone()?,
        Chamber::Assemblee => d.legislature?.to_string(),
    };
    Some((d.chamber, series, d.kind == "TA", n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_senat_file_name_is_kept_and_one_without_is_minted_on_the_sites_pattern() {
        assert_eq!(
            senat_text_id("pjl22-710.html", "PRJL", "PRJL", Some(2022), "710").as_deref(),
            Some("pjl22-710")
        );
        assert_eq!(
            senat_text_id(
                "1991-1992/ta1991_1992_0009.pdf",
                "TA",
                "PRJL",
                Some(1991),
                "9"
            )
            .as_deref(),
            Some("ta1991_1992_0009")
        );
        assert_eq!(
            senat_text_id("", "TA", "PION", Some(2003), "45").as_deref(),
            Some("tas03-045")
        );
        assert_eq!(
            senat_report_id("l25-762/l25-762.html", Some("LEGIS"), Some(2025), "762").as_deref(),
            Some("l25-762")
        );
        assert_eq!(
            senat_report_id("", Some("AVISL"), Some(1982), "66").as_deref(),
            Some("a82-066")
        );
        assert_eq!(
            an_minted_id("TA", "PION", Some(jiff::civil::date(2010, 3, 1)), "45").as_deref(),
            Some("PIONANR5L13BTA0045")
        );
        assert_eq!(
            an_minted_id("RAPP", "RAPP", Some(jiff::civil::date(2019, 3, 1)), "45"),
            None
        );
    }

    #[test]
    fn an_adopted_or_committee_edition_is_read_from_the_id() {
        assert_eq!(edition_kind("PIONANR5L16BTA0208", "PION"), "TA");
        assert_eq!(edition_kind("PIONANR5L16TAP0208", "PION"), "TA");
        assert_eq!(edition_kind("PIONANR5L16BTC1927", "PION"), "TCOM");
        assert_eq!(edition_kind("PIONANR5L16B1362", "PION"), "PION");
    }

    #[test]
    fn an_dossier_reads_its_senat_signet_and_its_promulgation() {
        let record = serde_json::json!({
            "uid": "DLR5L17N54083",
            "titreDossier": {"titre": "Projet de loi actualisant la programmation militaire",
                             "senatChemin": "http://www.senat.fr/dossier-legislatif/pjl25-635.html"},
            "procedureParlementaire": {"code": "1"},
            "fusionDossier": null,
            "actesLegislatifs": {"acteLegislatif": {
                "codeActe": "AN1", "dateActe": null,
                "actesLegislatifs": {"acteLegislatif": [
                    {"codeActe": "AN1-DEPOT", "dateActe": "2026-04-08T00:00:00.000+02:00",
                     "texteAssocie": "PRJLANR5L17B2630"},
                    {"codeActe": "AN1-DEBATS-DEC", "dateActe": "2026-06-01T00:00:00.000+02:00",
                     "texteAdopte": "PRJLANR5L17BTA0214"},
                    {"@xsi:type": "Promulgation_Type", "codeActe": "PROM-PUB",
                     "dateActe": "2026-08-16T00:00:00.000+02:00", "codeLoi": "2026-791",
                     "infoJO": {"dateJO": "2026-08-18+02:00", "referenceNOR": "ARMD2602476L"}}]}}}
        });
        let d = an_dossier(&record).unwrap();
        assert_eq!(d.ids, ["DLR5L17N54083", "pjl25-635"]);
        assert_eq!((d.kind.as_str(), d.state.as_str()), ("pjl", "promulgated"));
        let law = d.law.unwrap();
        assert_eq!(law.number.as_deref(), Some("2026-791"));
        assert_eq!(law.nor.as_deref(), Some("ARMD2602476L"));
        assert_eq!(d.opened, Some(jiff::civil::date(2026, 4, 8)));
        let ta = an_adopted_texts(&record);
        assert_eq!(ta.len(), 1);
        assert_eq!(ta[0].number.as_deref(), Some("214"));
        assert_eq!(ta[0].legislature, Some(17));
    }

    #[test]
    fn an_dossier_s_procedure_is_its_leaf_acts_under_their_stage() {
        let record = serde_json::json!({
            "uid": "DLR5L17N51330",
            "titreDossier": {"titre": "Renforcer l'effectivité des droits voisins de la presse"},
            "procedureParlementaire": {"code": "2"},
            "actesLegislatifs": {"acteLegislatif": [
                {"codeActe": "AN1", "organeRef": "PO838901",
                 "libelleActe": {"nomCanonique": "1ère lecture", "libelleCourt": "1ère lecture"},
                 "actesLegislatifs": {"acteLegislatif": [
                    {"codeActe": "AN1-DEPOT", "organeRef": "PO838901",
                     "libelleActe": {"nomCanonique": "Dépôt d'une initiative",
                                     "libelleCourt": "1er dépôt d'une initiative."},
                     "dateActe": "2025-01-21T00:00:00.000+01:00", "texteAssocie": "PIONANR5L17B0844"},
                    {"codeActe": "AN1-COM", "organeRef": "PO838901",
                     "actesLegislatifs": {"acteLegislatif": {
                        "codeActe": "AN1-COM-FOND", "organeRef": "PO419604",
                        "actesLegislatifs": {"acteLegislatif": {
                            "codeActe": "AN1-COM-FOND-NOMIN", "organeRef": "PO419604",
                            "libelleActe": {"nomCanonique": "Nomination de rapporteur"},
                            "dateActe": "2025-02-12T00:00:00.000+01:00",
                            "rapporteurs": {"rapporteur": {"acteurRef": "PA719558",
                                                           "typeRapporteur": "rapporteur"}}}}}}},
                    {"codeActe": "AN1-DEBATS-DEC", "organeRef": "PO838901",
                     "libelleActe": {"nomCanonique": "Décision", "libelleCourt": "Décision"},
                     "dateActe": "2026-03-26T00:00:00.000+01:00",
                     "statutConclusion": {"fam_code": "TSORTF01", "libelle": "adoptée"},
                     "textesAssocies": {"texteAssocie": [
                        {"typeTexte": "BTA", "refTexteAssocie": "PIONANR5L17BTA0250"},
                        {"typeTexte": "TAP", "refTexteAssocie": "PIONANR5L17TAP0250"}]}}]}},
                {"codeActe": "PROM", "organeRef": "PO717136",
                 "libelleActe": {"nomCanonique": "Promulgation de la loi"},
                 "actesLegislatifs": {"acteLegislatif": {
                    "codeActe": "PROM-PUB", "organeRef": "PO717136",
                    "libelleActe": {"nomCanonique": "Promulgation d'une loi"},
                    "dateActe": "2026-11-26T00:00:00.000+01:00"}}}]}
        });
        let d = an_dossier(&record).unwrap();
        let steps: Vec<_> = d
            .procedure
            .iter()
            .map(|s| {
                (
                    s.stage_label.as_str(),
                    s.label.as_str(),
                    s.organ.as_deref(),
                    s.rapporteurs.clone(),
                    s.texts.clone(),
                    s.outcome.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            steps,
            [
                (
                    "1ère lecture",
                    "1er dépôt d'une initiative",
                    None,
                    vec![],
                    vec!["PIONANR5L17B0844".to_string()],
                    None
                ),
                (
                    "1ère lecture",
                    "Nomination de rapporteur",
                    Some("PO419604"),
                    vec!["PA719558".to_string()],
                    vec![],
                    None
                ),
                (
                    "1ère lecture",
                    "Décision",
                    None,
                    vec![],
                    vec![
                        "PIONANR5L17BTA0250".to_string(),
                        "PIONANR5L17TAP0250".to_string()
                    ],
                    Some("adoptée")
                ),
                (
                    "Promulgation de la loi",
                    "Promulgation d'une loi",
                    None,
                    vec![],
                    vec![],
                    None
                ),
            ]
        );
        assert_eq!(d.procedure[2].code, "AN1-DEBATS-DEC");
        assert_eq!(d.procedure[2].dated, Some(jiff::civil::date(2026, 3, 26)));
    }

    #[test]
    fn an_register_names_an_actor_by_civility_first_and_last_name_an_organ_by_its_label() {
        let actor = serde_json::json!({"acteur": {
            "uid": {"@xsi:type": "IdActeur_type", "#text": "PA605036"},
            "etatCivil": {"ident": {"civ": "M.", "prenom": "Erwan", "nom": "Balanant", "alpha": "Balanant"}}
        }});
        let organ = serde_json::json!({"organe": {
            "uid": "PO419604", "codeType": "COMPER",
            "libelle": "Commission des affaires culturelles et de l'éducation", "libelleAbrege": "Affaires culturelles"
        }});
        assert_eq!(
            an_register_entry(&actor),
            Some(("PA605036".to_string(), "M. Erwan Balanant".to_string()))
        );
        assert_eq!(
            an_register_entry(&organ),
            Some((
                "PO419604".to_string(),
                "Commission des affaires culturelles et de l'éducation".to_string()
            ))
        );
        assert_eq!(an_register_entry(&serde_json::json!({"deport": {}})), None);
    }
}
