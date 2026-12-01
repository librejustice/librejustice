//! The bodily-injury survey's page: each head's rows on the table, read once and cached.

use std::collections::HashMap;
use std::sync::Arc;

use lj_dtos::{
    QuantumDecision, QuantumHeadCount, QuantumHeadResponse, QuantumPoint, QUANTUM_HEADS,
};
use lj_store::repository::{DecisionRepository, QuantumPointRow};

use crate::error::{ApiError, Result};
use crate::state::AppState;

/// One head of damage, `404` for a poste the page does not plot. The survey is read again
/// once a reading is written or dropped.
pub async fn head(state: &AppState, poste: &str) -> Result<Arc<QuantumHeadResponse>> {
    let stamp = {
        let conn = state.pool.get().await?;
        DecisionRepository::new(&conn).quantum_stamp().await?
    };
    let survey = state
        .quantum_cache
        .try_get_with(stamp, load(state))
        .await
        .map_err(|e: Arc<ApiError>| ApiError::Internal(format!("quantum survey: {e}")))?;
    survey
        .iter()
        .find(|h| h.poste == poste)
        .cloned()
        .ok_or(ApiError::NotFound)
}

async fn load(state: &AppState) -> Result<Arc<Vec<Arc<QuantumHeadResponse>>>> {
    let conn = state.pool.get().await?;
    let rows = DecisionRepository::new(&conn)
        .quantum_points(&QUANTUM_HEADS)
        .await?;
    Ok(Arc::new(survey(&rows).into_iter().map(Arc::new).collect()))
}

fn survey(rows: &[QuantumPointRow]) -> Vec<QuantumHeadResponse> {
    let plotted: Vec<(&QuantumPointRow, Plotted)> = rows
        .iter()
        .filter_map(|r| plotted(r).map(|p| (r, p)))
        .collect();
    let heads: Vec<QuantumHeadCount> = QUANTUM_HEADS
        .iter()
        .map(|poste| QuantumHeadCount {
            poste: poste.to_string(),
            rows: plotted.iter().filter(|(r, _)| r.poste == *poste).count() as u32,
        })
        .collect();
    let mut all_decisions: Vec<&str> = plotted.iter().map(|(r, _)| r.public_id.as_str()).collect();
    all_decisions.sort_unstable();
    all_decisions.dedup();
    let years = plotted.iter().filter_map(|(r, _)| r.annee);
    let (first_year, last_year) = (years.clone().min().unwrap_or(0), years.max().unwrap_or(0));

    QUANTUM_HEADS
        .iter()
        .map(|poste| {
            let mut decisions: Vec<QuantumDecision> = Vec::new();
            let mut index: HashMap<&str, u32> = HashMap::new();
            let points = plotted
                .iter()
                .filter(|(r, _)| r.poste == *poste)
                .map(|(r, p)| {
                    let decision = *index.entry(r.public_id.as_str()).or_insert_with(|| {
                        decisions.push(card(r));
                        decisions.len() as u32 - 1
                    });
                    QuantumPoint {
                        decision,
                        value: cents(p.value),
                        amount: r.montant_cents.map(|c| (c as f64 / 100.0).round()),
                        monthly: p.monthly.map(cents),
                        age: r.age,
                        sex: r.sexe.clone(),
                        rate: r.taux_dfp_pct,
                        cotation: r.cotation,
                        year: r.annee,
                        regimes: r.regimes.clone(),
                        reading: r.pc_extract_version,
                    }
                })
                .collect();
            QuantumHeadResponse {
                poste: poste.to_string(),
                heads: heads.clone(),
                total_rows: plotted.len() as u32,
                total_decisions: all_decisions.len() as u32,
                first_year,
                last_year,
                decisions,
                points,
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
struct Plotted {
    value: f64,
    monthly: Option<f64>,
}

/// What a row is plotted by; `None` for a price in a unit its head is not plotted in.
fn plotted(r: &QuantumPointRow) -> Option<Plotted> {
    let euros = |c: Option<i64>| c.map(|c| c as f64 / 100.0);
    let price = euros(r.valeur_unitaire_cents);
    let (value, monthly) = match (r.poste.as_str(), r.unite.as_deref()) {
        ("DFP", Some("point")) => (
            price.or(euros(r.montant_cents).zip(r.quantite).map(|(m, q)| m / q)),
            None,
        ),
        ("DFP", _) => return None,
        ("DFT", Some("jour")) => (price, None),
        ("DFT", Some("semaine")) => (price.map(|p| p / 7.0), None),
        // A month of thirty days, as the courts that write a monthly tariff count it.
        ("DFT", Some("mois")) => (price.map(|p| p / 30.0), price),
        ("DFT", _) => return None,
        _ => (euros(r.montant_cents), None),
    };
    value
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|value| Plotted { value, monthly })
}

fn card(r: &QuantumPointRow) -> QuantumDecision {
    let title = r.search_title.as_deref().unwrap_or_default();
    QuantumDecision {
        id: r.public_id.clone(),
        court: title.split(", ").next().unwrap_or(title).to_string(),
        date: r.date_lecture.map(|d| d.to_string()).unwrap_or_default(),
        level: r
            .juridiction
            .as_deref()
            .and_then(|j| j.split('_').next())
            .unwrap_or_default()
            .to_string(),
    }
}

fn cents(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        poste: &str,
        unite: Option<&str>,
        price: Option<i64>,
        amount: Option<i64>,
    ) -> QuantumPointRow {
        QuantumPointRow {
            poste: poste.into(),
            public_id: "a".into(),
            search_title: None,
            date_lecture: None,
            juridiction: None,
            pc_extract_version: 500,
            montant_cents: amount,
            valeur_unitaire_cents: price,
            quantite: Some(10.0),
            unite: unite.map(str::to_string),
            taux_pct: None,
            cotation: None,
            taux_dfp_pct: None,
            age: None,
            sexe: None,
            annee: None,
            regimes: vec![],
        }
    }

    #[test]
    fn each_head_is_plotted_by_its_own_value() {
        let value = |r: QuantumPointRow| plotted(&r).map(|p| (p.value, p.monthly));
        assert_eq!(
            value(row("DFP", Some("point"), Some(180_000), None)),
            Some((1800.0, None))
        );
        assert_eq!(
            value(row("DFP", Some("point"), None, Some(1_800_000))),
            Some((1800.0, None))
        );
        assert_eq!(value(row("DFP", Some("jour"), Some(2_500), None)), None);
        assert_eq!(
            value(row("DFT", Some("jour"), Some(2_500), None)),
            Some((25.0, None))
        );
        assert_eq!(
            value(row("DFT", Some("semaine"), Some(17_500), None)),
            Some((25.0, None))
        );
        assert_eq!(
            value(row("DFT", Some("mois"), Some(75_000), None)),
            Some((25.0, Some(750.0)))
        );
        assert_eq!(value(row("DFT", None, Some(2_500), None)), None);
        assert_eq!(
            value(row("SE", None, None, Some(800_000))),
            Some((8000.0, None))
        );
        assert_eq!(value(row("SE", None, None, Some(0))), None);
    }
}
