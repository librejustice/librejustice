//! The parliamentary work at `/norm/fr/{slug}`: a document (a report, a sitting, an amendment, a
//! bill) or a legislative dossier.

use std::collections::HashMap;

use chrono::NaiveDate;
use lj_dtos::{
    LinkedTextRef, ParliamentDocument, ParliamentDossier, ParliamentPage, ParliamentPassage,
    ParliamentStage, ParliamentStep,
};
use lj_norm::parliament::{self, Named};
use lj_store::repository::{DecisionRepository, ParliamentDossierDocument};
use serde::Deserialize;
use serde_json::Value;

use crate::error::{ApiError, Result};
use crate::state::AppState;

/// The document `slug` names, else the dossier.
pub async fn page(state: &AppState, slug: &str) -> Result<ParliamentPage> {
    match document(state, slug).await {
        Err(ApiError::NotFound) => dossier(state, slug).await.map(ParliamentPage::Dossier),
        other => other.map(ParliamentPage::Document),
    }
}

/// A step of `parliament_dossier.procedure`, as sync-parliament writes it.
#[derive(Deserialize)]
struct StoredStep {
    stage: String,
    stage_label: String,
    code: String,
    label: String,
    date: Option<String>,
    organ: Option<String>,
    rapporteurs: Vec<String>,
    texts: Vec<String>,
    outcome: Option<String>,
}

pub async fn dossier(state: &AppState, slug: &str) -> Result<ParliamentDossier> {
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let x = repo
        .parliament_dossier_by_slug(slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let steps: Vec<StoredStep> = serde_json::from_value(x.procedure)
        .map_err(|e| ApiError::Internal(format!("procedure of {}: {e}", x.uid)))?;
    let sittings = repo.parliament_dossier_sittings(&x.uid).await?;
    let first_rank: HashMap<&str, i32> = sittings.iter().map(|(u, r)| (u.as_str(), *r)).collect();
    let ids: Vec<&str> = steps
        .iter()
        .flat_map(|s| s.texts.iter().map(String::as_str))
        .chain(sittings.iter().map(|(u, _)| u.as_str()))
        .collect();
    let documents = repo.parliament_dossier_documents(&x.uid, &ids).await?;
    let people: Vec<&str> = steps
        .iter()
        .flat_map(|s| s.organ.iter().chain(&s.rapporteurs))
        .map(String::as_str)
        .collect();
    let register = if people.is_empty() {
        HashMap::new()
    } else {
        repo.parliament_register_names(&people).await?
    };
    let amendments = repo.parliament_dossier_amendments(&x.uid).await?;
    let law = x.law.map(|(jurisdiction, slug, title)| LinkedTextRef {
        label: title,
        href: Some(lj_vocab::norm_path(&jurisdiction, &slug)),
        date: None,
    });

    let by_id: HashMap<&str, usize> = documents
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            std::iter::once(d.uid.as_str())
                .chain(d.aliases.iter().map(String::as_str))
                .map(move |id| (id, i))
        })
        .collect();
    let mut placed = vec![false; documents.len()];
    let named: Vec<Vec<usize>> = steps
        .iter()
        .map(|s| {
            s.texts
                .iter()
                .filter_map(|id| by_id.get(id.as_str()).copied())
                .filter(|&i| {
                    documents[i].kind != "CRSA" && !std::mem::replace(&mut placed[i], true)
                })
                .collect()
        })
        .collect();
    // A sitting is named by no act: it goes to its chamber's debate of its day, else its vote.
    let mut seated: Vec<Vec<usize>> = vec![Vec::new(); steps.len()];
    for (i, d) in documents.iter().enumerate() {
        if placed[i] || !first_rank.contains_key(d.uid.as_str()) {
            continue;
        }
        let day = d.dated.map(|x| x.to_string());
        let on = |suffix: &str| {
            steps.iter().position(|s| {
                s.code.ends_with(suffix)
                    && s.date.is_some()
                    && s.date == day
                    && parliament::act_chamber(&s.code) == Some(d.chamber.as_str())
            })
        };
        if let Some(at) = on("-SEANCE").or_else(|| on("-DEC")) {
            seated[at].push(i);
            placed[i] = true;
        }
    }
    let sitting = |d: &ParliamentDossierDocument, label: String| LinkedTextRef {
        label,
        href: d.slug.as_deref().map(|s| {
            let rank = first_rank.get(d.uid.as_str()).copied().unwrap_or_default();
            format!("{}#p{rank}", lj_vocab::norm_path("FR", s))
        }),
        date: None,
    };

    let mut stages: Vec<Stage> = Vec::new();
    for (k, s) in steps.iter().enumerate() {
        if stages.last().is_none_or(|st| st.code != s.stage) {
            stages.push(Stage {
                code: s.stage.clone(),
                label: parliament::stage_label(&s.stage, &s.stage_label),
                committee: None,
                rapporteurs: Vec::new(),
                lines: Vec::new(),
                texts: Vec::new(),
                amendments: None,
            });
        }
        let st = stages.last_mut().expect("a stage was opened");
        if s.code.contains("-COM-FOND") && st.committee.is_none() {
            st.committee = s.organ.as_ref().and_then(|o| register.get(o)).cloned();
        }
        if s.code.ends_with("-NOMIN") && !s.code.contains("-AVIS") {
            for name in s.rapporteurs.iter().filter_map(|r| register.get(r)) {
                if !st.rapporteurs.contains(name) {
                    st.rapporteurs.push(name.clone());
                }
            }
        }
        let debate = s.code.contains("-DEBATS");
        let chamber = parliament::act_chamber(&s.stage)
            .is_none()
            .then(|| parliament::act_chamber(&s.code))
            .flatten()
            .map(parliament::chamber_name);
        let outcome = s
            .outcome
            .as_deref()
            .filter(|o| !matches!(*o, "adopté" | "adoptée"));
        let docs: Vec<&ParliamentDossierDocument> =
            named[k].iter().map(|&i| &documents[i]).collect();
        st.texts.extend(
            docs.iter()
                .filter_map(|d| Some((d.chamber.clone(), d.number.clone()?))),
        );
        for &i in &seated[k] {
            let d = &documents[i];
            st.lines.push((
                debate,
                ParliamentStep {
                    date: d.dated.map(|x| x.to_string()),
                    until: None,
                    documents: vec![sitting(d, sitting_title(d))],
                    note: Some(
                        chamber
                            .unwrap_or("compte rendu, passages du dossier")
                            .to_string(),
                    ),
                },
            ));
        }
        if !docs.is_empty() {
            st.lines.push((
                debate,
                ParliamentStep {
                    date: s.date.clone(),
                    until: None,
                    documents: labelled(&docs),
                    note: joined([chamber, outcome]),
                },
            ));
        }
        if docs.is_empty() && seated[k].is_empty() {
            if s.code == "PROM-PUB" {
                st.lines.push((
                    debate,
                    ParliamentStep {
                        date: s.date.clone(),
                        until: None,
                        documents: law.iter().cloned().collect(),
                        note: Some("publiée au Journal officiel".to_string()),
                    },
                ));
            } else if let Some(outcome) = &s.outcome {
                st.lines.push((
                    debate,
                    ParliamentStep {
                        date: s.date.clone(),
                        until: None,
                        documents: Vec::new(),
                        note: Some(format!(
                            "{} : {}",
                            parliament::act_label(&s.label),
                            lowercase_first(outcome)
                        )),
                    },
                ));
            }
        }
    }
    for a in &amendments {
        let Some(number) = &a.text_number else {
            continue;
        };
        let Some(st) = stages
            .iter_mut()
            .find(|st| st.texts.iter().any(|(c, n)| *c == a.chamber && n == number))
        else {
            continue;
        };
        let tally = st.amendments.get_or_insert_with(Tally::default);
        tally.count += a.count;
        tally.adopted += a.adopted;
        tally.first = [tally.first, a.first].into_iter().flatten().min();
        tally.last = [tally.last, a.last].into_iter().flatten().max();
    }
    for st in &mut stages {
        st.lines.sort_by(|(_, a), (_, b)| {
            (a.date.is_none(), &a.date).cmp(&(b.date.is_none(), &b.date))
        });
        let Some(tally) = st.amendments.take() else {
            continue;
        };
        let at = st
            .lines
            .iter()
            .position(|(debate, _)| *debate)
            .unwrap_or(st.lines.len());
        st.lines.insert(
            at,
            (
                false,
                ParliamentStep {
                    date: tally.first.map(|d| d.to_string()),
                    until: tally
                        .last
                        .filter(|l| Some(*l) != tally.first)
                        .map(|d| d.to_string()),
                    documents: Vec::new(),
                    note: Some(parliament::amendments_note(tally.count, tally.adopted)),
                },
            ),
        );
    }

    let unplaced: Vec<&ParliamentDossierDocument> = documents
        .iter()
        .zip(&placed)
        .filter(|(_, placed)| !**placed)
        .map(|(d, _)| d)
        .collect();
    let both = unplaced.iter().any(|d| d.chamber != unplaced[0].chamber);
    let rest: Vec<LinkedTextRef> = unplaced
        .into_iter()
        .map(|d| {
            let mut label = if d.kind == "CRSA" {
                sitting_title(d)
            } else {
                labelled(&[d]).remove(0).label
            };
            if both {
                label = format!("{label} ({})", parliament::chamber_name(&d.chamber));
            }
            let date = d.dated.map(|x| x.to_string());
            match first_rank.contains_key(d.uid.as_str()) {
                true => LinkedTextRef {
                    date,
                    ..sitting(d, label)
                },
                false => LinkedTextRef {
                    label,
                    href: d.slug.as_deref().map(|s| lj_vocab::norm_path("FR", s)),
                    date,
                },
            }
        })
        .collect();
    let opened = x
        .opened
        .or_else(|| documents.iter().filter_map(|d| d.dated).min());
    let opened_in = steps
        .first()
        .and_then(|s| parliament::act_chamber(&s.stage))
        .or((x.source == "senat").then_some("senat"))
        .map(|c| parliament::chamber_name(c).to_string());
    let period = x
        .uid
        .strip_prefix("DLR5L")
        .and_then(|rest| rest.split('N').next()?.parse::<i16>().ok())
        .and_then(|l| parliament::period("an", None, Some(l)));
    Ok(ParliamentDossier {
        slug: x.slug,
        title: parliament::capitalised(&x.title),
        kind_label: parliament::dossier_kind_label(&x.kind).to_string(),
        state_label: parliament::dossier_state_label(&x.state).to_string(),
        closed: x.closed.map(|d| d.to_string()),
        opened: opened.map(|d| d.to_string()),
        opened_in,
        period,
        law,
        stages: stages
            .into_iter()
            .map(|st| ParliamentStage {
                people: parliament::stage_people(st.committee.as_deref(), &st.rapporteurs),
                label: st.label,
                steps: st.lines.into_iter().map(|(_, line)| line).collect(),
            })
            .collect(),
        documents: rest,
    })
}

/// A stage as the procedure is walked.
struct Stage {
    code: String,
    label: String,
    committee: Option<String>,
    rapporteurs: Vec<String>,
    /// Its lines, each marked when it comes of a debate, the amendments' line going before them.
    lines: Vec<(bool, ParliamentStep)>,
    /// The chamber and number of each document it names, for its amendments.
    texts: Vec<(String, String)>,
    amendments: Option<Tally>,
}

/// A stage's amendments: how many, how many adopted, their first and last day.
#[derive(Default)]
struct Tally {
    count: i64,
    adopted: i64,
    first: Option<NaiveDate>,
    last: Option<NaiveDate>,
}

/// The documents of one act: `Rapport n° 720 et texte de la commission n° 721`, a number the
/// previous one gave left out.
fn labelled(docs: &[&ParliamentDossierDocument]) -> Vec<LinkedTextRef> {
    let mut previous: Option<&str> = None;
    docs.iter()
        .enumerate()
        .map(|(i, d)| {
            let kind = parliament::kind_label(&d.kind).unwrap_or(&d.kind);
            let kind = if i == 0 {
                kind.to_string()
            } else {
                lowercase_first(kind)
            };
            let label = match d.number.as_deref() {
                Some(n) if previous != Some(n) => format!("{kind} n° {n}"),
                _ => kind,
            };
            previous = d.number.as_deref();
            LinkedTextRef {
                label,
                href: d.slug.as_deref().map(|s| lj_vocab::norm_path("FR", s)),
                date: None,
            }
        })
        .collect()
}

fn sitting_title(d: &ParliamentDossierDocument) -> String {
    d.title
        .as_deref()
        .map_or_else(|| "Compte rendu".to_string(), parliament::capitalised)
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The parts present, comma-joined.
fn joined<const N: usize>(parts: [Option<&str>; N]) -> Option<String> {
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

pub async fn document(state: &AppState, slug: &str) -> Result<ParliamentDocument> {
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let d = repo
        .parliament_document_by_slug(slug)
        .await?
        .ok_or(ApiError::NotFound)?;
    let passages = repo.parliament_passages(&d.uid).await?;
    let unnamed: Vec<&str> = d
        .authors
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p.get("name").and_then(Value::as_str).is_none())
        .filter_map(id_of)
        .collect();
    let register = if unnamed.is_empty() {
        HashMap::new()
    } else {
        repo.parliament_register_names(&unnamed).await?
    };
    let title = parliament::full_title(&Named {
        chamber: &d.chamber,
        kind: &d.kind,
        number: d.number.as_deref(),
        session: d.session.as_deref(),
        legislature: d.legislature,
        title: d.title.as_deref(),
        dossier: d.dossier_title.as_deref(),
    });
    Ok(ParliamentDocument {
        slug: d.slug,
        title,
        chamber_name: parliament::chamber_name(&d.chamber).to_string(),
        kind_label: parliament::kind_label(&d.kind)
            .unwrap_or(&d.kind)
            .to_string(),
        chamber: d.chamber,
        analysis: d.analysis,
        authors: names(&d.authors, &register),
        dated: d.dated.map(|x| x.to_string()),
        fate: d.fate.as_deref().map(parliament::fate_label),
        source_url: d.url,
        dossier: d.dossier_title.map(|title| LinkedTextRef {
            label: title,
            href: d
                .dossier_slug
                .as_deref()
                .map(|s| lj_vocab::norm_path("FR", s)),
            date: None,
        }),
        law: d.law.map(|(jurisdiction, slug, title)| LinkedTextRef {
            label: title,
            href: Some(lj_vocab::norm_path(&jurisdiction, &slug)),
            date: None,
        }),
        passages: passages
            .into_iter()
            .map(|p| {
                let heading = p.heading.as_deref().map(parliament::capitalised);
                ParliamentPassage {
                    rank: p.rank,
                    label: p
                        .label
                        .filter(|l| d.kind != "AMEN" && Some(l) != heading.as_ref()),
                    depth: heading.as_deref().map_or(1, parliament::heading_depth),
                    heading,
                    speakers: if d.kind == "CRSA" {
                        speaker_names(&p.speakers)
                    } else {
                        Vec::new()
                    },
                    text: p.text,
                }
            })
            .collect(),
    })
}

/// An author's Assemblée id, the actor's else the organ's.
fn id_of(p: &Value) -> Option<&str> {
    ["actor", "organ"]
        .iter()
        .find_map(|k| p.get(*k).and_then(Value::as_str))
}

/// `[{name, quality}]` as `name, quality`, an Assemblée id named from its register; an id the
/// register does not know is left out.
fn names(people: &Value, register: &HashMap<String, String>) -> Vec<String> {
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
    people
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let name = field(p, "name").or_else(|| register.get(id_of(p)?).cloned())?;
            Some(match field(p, "quality") {
                Some(quality) => format!("{name}, {quality}"),
                None => name,
            })
        })
        .collect()
}

fn speaker_names(people: &Value) -> Vec<String> {
    people
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}
