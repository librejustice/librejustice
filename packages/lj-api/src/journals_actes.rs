//! The `actes` fond, the local authorities' acts, newest first: the département and the nature
//! are its axes.

use chrono::NaiveDate;
use lj_dtos::{
    journal_acteur_role, journal_fond_label, FacetChoice, FacetTag, JournalFacetAxis, JournalHit,
    JournalSearchRequest,
};
use lj_norm::referential_labels::departement_label;
use lj_store::repository::{DecisionRepository, LocalActFilter, LocalActHitRow};
use lj_vocab::JOURNAL_FOND_ACTES;

use crate::error::Result;
use crate::journals_gazette::by_count;
use crate::journals_raa::unescape;
use crate::state::AppState;

/// The natures an act is filed under, each with its label.
const NATURES: [(&str, &str); 6] = [
    ("deliberation", "Délibération"),
    ("arrete", "Arrêté"),
    ("decision", "Décision"),
    ("proces-verbal", "Procès-verbal ou compte rendu"),
    ("ordre-du-jour", "Ordre du jour ou convocation"),
    ("autre", "Autre"),
];

pub(crate) fn nature_label(nature: &str) -> Option<&'static str> {
    NATURES.iter().find(|(n, _)| *n == nature).map(|(_, l)| *l)
}

fn question(req: &JournalSearchRequest) -> Option<&str> {
    req.q.as_deref().map(str::trim).filter(|q| !q.is_empty())
}

/// The filter a request asks of the fond; `None` when another fond's filter leaves it nothing.
fn filter(req: &JournalSearchRequest) -> Option<LocalActFilter<'_>> {
    if !req.cpv.is_empty()
        || !req.metier.is_empty()
        || req.echeance_jours.is_some()
        || req.famille.iter().any(|f| nature_label(f).is_none())
    {
        return None;
    }
    let (date_from, date_to) = crate::journals::dates(req);
    Some(LocalActFilter {
        text: question(req),
        depts: &req.zone,
        natures: &req.famille,
        date_from,
        date_to,
    })
}

/// A page of the fond, newest first, and its total.
pub async fn page(
    state: &AppState,
    req: &JournalSearchRequest,
    avec_hits: bool,
) -> Result<(Vec<JournalHit>, i64)> {
    let Some(f) = filter(req) else {
        return Ok((Vec::new(), 0));
    };
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let total = repo.local_act_total(&f).await?;
    if !avec_hits {
        return Ok((Vec::new(), total));
    }
    let rows = repo
        .local_act_search(&f, i64::from(req.limit.min(100)), i64::from(req.offset))
        .await?;
    Ok((rows.iter().map(hit_from).collect(), total))
}

/// The département and nature axes, each counted without its own filter.
pub async fn axes(state: &AppState, req: &JournalSearchRequest) -> Result<Vec<JournalFacetAxis>> {
    let Some(f) = filter(req) else {
        return Ok(Vec::new());
    };
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let depts = repo.local_act_depts(&f).await?;
    let natures = repo.local_act_natures(&f).await?;
    let choice = |value: String, label: &str, count: i64| FacetChoice {
        label: label.to_string(),
        value,
        count,
        parent: None,
        hint: None,
    };
    Ok(vec![
        JournalFacetAxis {
            key: "zone".to_string(),
            label: "Département".to_string(),
            choices: by_count(
                depts
                    .into_iter()
                    .map(|(code, count)| {
                        let label = departement_label(&code).unwrap_or(&code).to_string();
                        choice(code, &label, count)
                    })
                    .collect(),
            ),
        },
        JournalFacetAxis {
            key: "famille".to_string(),
            label: "Nature".to_string(),
            choices: by_count(
                natures
                    .into_iter()
                    .filter_map(|(nature, count)| {
                        let label = nature_label(&nature)?;
                        Some(choice(nature, label, count))
                    })
                    .collect(),
            ),
        },
    ])
}

/// The title of an act: its nature, its number and its date, and its subject after them.
pub(crate) fn title(
    nature: Option<&str>,
    number: Option<&str>,
    date: Option<NaiveDate>,
    subject: Option<&str>,
) -> String {
    let mut head = nature.and_then(nature_label).unwrap_or("Acte").to_string();
    if let Some(number) = number {
        head.push_str(&format!(" n° {number}"));
    }
    if let Some(date) = date {
        head.push_str(&format!(" du {}", date.format("%d/%m/%Y")));
    }
    match subject {
        Some(subject) => format!("{head} : {subject}"),
        None => head,
    }
}

fn hit_from(r: &LocalActHitRow) -> JournalHit {
    JournalHit {
        uid: format!("{JOURNAL_FOND_ACTES}:{}", r.id),
        fond: JOURNAL_FOND_ACTES.to_string(),
        fond_label: journal_fond_label(JOURNAL_FOND_ACTES)
            .unwrap_or_default()
            .to_string(),
        titre: title(
            r.nature.as_deref(),
            r.number.as_deref(),
            r.act_date,
            r.subject.as_deref(),
        ),
        description: r
            .excerpt
            .as_deref()
            .map(unescape)
            .filter(|e| !e.trim().is_empty()),
        acteur: r.authority.clone(),
        acteur_role: journal_acteur_role(JOURNAL_FOND_ACTES).to_string(),
        jurisdiction: "FR".to_string(),
        journal: None,
        zones: r
            .depts
            .iter()
            .map(|code| FacetTag {
                key: code.clone(),
                label: departement_label(code).unwrap_or(code).to_string(),
            })
            .collect(),
        famille: None,
        cpv: None,
        cpv_deduit: false,
        metiers: Vec::new(),
        metiers_deduits: false,
        date_publication: r.act_date.map(|d| d.to_string()).unwrap_or_default(),
        echeance: None,
        closed: false,
        attribue: false,
        url_action: r.url.clone().unwrap_or_default(),
        reference: None,
        procedure: None,
        first_seen_at: None,
        canaux: vec![JOURNAL_FOND_ACTES.to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_act_is_titled_by_its_nature_number_and_date_before_its_subject() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 12);
        assert_eq!(
            title(
                Some("deliberation"),
                Some("2026-14"),
                day,
                Some("Tarifs de la cantine")
            ),
            "Délibération n° 2026-14 du 12/03/2026 : Tarifs de la cantine"
        );
        assert_eq!(title(None, None, None, Some("Voirie")), "Acte : Voirie");
        assert_eq!(
            title(Some("arrete"), None, day, None),
            "Arrêté du 12/03/2026"
        );
    }
}
