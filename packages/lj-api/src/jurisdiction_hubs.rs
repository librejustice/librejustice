//! Hubs juridiction : catalogue `/api/juridictions`, hub
//! `/api/juridictions/{code}`, page année `/api/juridictions/{code}/{annee}`.
//! Chemins de crawl SSR vers les décisions — réponses stables (le corpus bouge à
//! l'ingest quotidien), cache CDN long côté routes.

use crate::error::{ApiError, Result};
use crate::referential;
use crate::state::AppState;
use lj_dtos::{
    JurisdictionCatalogueResponse, JurisdictionHubDecision, JurisdictionHubEntry,
    JurisdictionHubResponse, JurisdictionTypeGroup, JurisdictionYearCount, JurisdictionYearMonth,
    JurisdictionYearResponse,
};
use lj_store::repository::DecisionRepository;
use lj_vocab::HUB_PAGE_SIZE;
use std::sync::Arc;

/// Ordre éditorial des familles du catalogue : ordre administratif, ordre
/// judiciaire, juridictions spécialisées, cours européennes. Une famille
/// inconnue passe en queue, dans l'ordre du GROUP BY (alphabétique).
const TYPE_ORDER: &[&str] = &[
    "CE", "CAA", "TA", "CONSTIT", "TC", "CC", "CA", "TJ", "TCOM", "CPH", "ASSISES", "CCD", "CNDA",
    "CNIL", "DDD", "ADLC", "AMF", "CADA", "ARCOM", "CRE", "ARCEP", "ART", "ACPR", "ANJ", "CNESER",
    "CSE", "CCOMPTES", "CAF", "CRTC", "CDBF", "CEDH", "CEDS", "ONU", "CIJ", "CJUE", "COMEU",
];

/// Catalogue des juridictions groupé par famille. Une seule entrée de cache
/// (clé `()`), TTL 12 h : le DTO des 376 juridictions groupées ne se réassemble
/// pas par requête.
pub async fn catalogue(state: &AppState) -> Result<Arc<JurisdictionCatalogueResponse>> {
    state
        .jurisdiction_catalogue_cache
        .try_get_with(String::new(), load_catalogue(state))
        .await
        .map_err(|e: Arc<ApiError>| ApiError::Internal(format!("catalogue juridictions: {e}")))
}

async fn load_catalogue(state: &AppState) -> Result<Arc<JurisdictionCatalogueResponse>> {
    let referential = referential::referential(state).await?;
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let rows = repo.jurisdiction_catalogue().await?;

    let mut groups: Vec<JurisdictionTypeGroup> = Vec::new();
    for row in rows {
        let group = match groups
            .iter_mut()
            .find(|g| g.jurisdiction_type == row.jurisdiction_type)
        {
            Some(g) => g,
            None => {
                groups.push(JurisdictionTypeGroup {
                    label: referential
                        .jurisdiction_type_label(&row.jurisdiction_type)
                        .unwrap_or(&row.jurisdiction_type)
                        .to_string(),
                    jurisdiction_type: row.jurisdiction_type.clone(),
                    jurisdictions: Vec::new(),
                });
                groups.last_mut().expect("groupe fraîchement poussé")
            }
        };
        group.jurisdictions.push(JurisdictionHubEntry {
            court_names: referential.court_names(Some(&row.code)),
            code: row.code,
            label: row.label,
            decision_count: row.decision_count,
        });
    }
    let rank = |t: &str| {
        TYPE_ORDER
            .iter()
            .position(|c| *c == t)
            .unwrap_or(TYPE_ORDER.len())
    };
    groups.sort_by_key(|g| rank(&g.jurisdiction_type));
    Ok(Arc::new(JurisdictionCatalogueResponse { groups }))
}

/// Token of the `seat` filter for this court, derived here because the front
/// compiles to wasm and never sees the vocabulary that renames one.
fn seat_path(jurisdiction_type: &str, code: &str) -> String {
    lj_core::chamber::jurisdiction_trunk(jurisdiction_type, Some(code)).join(".")
}

/// Hub d'une juridiction : années couvertes + volume. 404 si le code est
/// inconnu du référentiel ou sans décision datée.
pub async fn hub(state: &AppState, code: &str) -> Result<JurisdictionHubResponse> {
    let referential = referential::referential(state).await?;
    let entry = referential.jurisdiction(code).ok_or(ApiError::NotFound)?;
    let label = entry.label.clone();
    let jurisdiction_type = entry.jurisdiction_type.clone();
    let type_label = referential
        .jurisdiction_type_label(&jurisdiction_type)
        .unwrap_or(&jurisdiction_type)
        .to_string();

    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let years = repo.jurisdiction_years(code).await?;
    if years.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(JurisdictionHubResponse {
        court_names: referential.court_names(Some(code)),
        code: code.to_string(),
        label,
        seat_path: seat_path(&jurisdiction_type, code),
        jurisdiction_type,
        type_label,
        decision_count: years.iter().map(|(_, c)| c).sum(),
        years: years
            .into_iter()
            .map(|(year, count)| JurisdictionYearCount { year, count })
            .collect(),
    })
}

/// Page paginée des décisions d'une juridiction×année. 404 si le couple est
/// vide ; la page hors bornes renvoie une liste vide (total exact fourni).
pub async fn year_page(
    state: &AppState,
    code: &str,
    year: i32,
    page: u32,
    lang: &str,
) -> Result<JurisdictionYearResponse> {
    let referential = referential::referential(state).await?;
    let entry = referential.jurisdiction(code).ok_or(ApiError::NotFound)?;
    let label = entry.label.clone();

    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let total = repo
        .jurisdiction_year_total(code, year)
        .await?
        .ok_or(ApiError::NotFound)?;

    let page = page.max(1);
    let offset = i64::from(page - 1) * i64::from(HUB_PAGE_SIZE);
    let rows = repo
        .jurisdiction_year_decisions(code, year, i64::from(HUB_PAGE_SIZE), offset, lang)
        .await?;
    let months = year_months(state, &repo, code, year).await?;
    Ok(JurisdictionYearResponse {
        court_names: referential.court_names(Some(code)),
        code: code.to_string(),
        label,
        jurisdiction_type: lj_dtos::JurisdictionType::from_code(&entry.jurisdiction_type)
            .expect("a stored jurisdiction_type is a known variant"),
        seat_path: seat_path(&entry.jurisdiction_type, code),
        year,
        total,
        page,
        page_size: HUB_PAGE_SIZE,
        months: months.as_ref().clone(),
        decisions: rows
            .into_iter()
            .map(|r| JurisdictionHubDecision {
                public_id: r.public_id,
                title: r.title,
                date_lecture: r.date_lecture,
                summary: r.summary,
                summary_lang: r.summary_lang,
            })
            .collect(),
    })
}

/// A court's year by month, newest first, kept 12 h: the count runs to 300 ms on a court's busiest
/// year, and every page of that year carries it.
async fn year_months(
    state: &AppState,
    repo: &DecisionRepository<'_>,
    code: &str,
    year: i32,
) -> Result<Arc<Vec<JurisdictionYearMonth>>> {
    state
        .court_year_months_cache
        .try_get_with(format!("{code}/{year}"), async {
            let months = repo.jurisdiction_year_months(code, year).await?;
            Ok::<_, ApiError>(Arc::new(month_pages(&months, HUB_PAGE_SIZE)))
        })
        .await
        .map_err(|e: Arc<ApiError>| ApiError::Internal(format!("court year months: {e}")))
}

/// The page each month's newest day starts on, the decisions running newest first.
fn month_pages(months: &[(i32, i64, String)], page_size: u32) -> Vec<JurisdictionYearMonth> {
    let mut before = 0i64;
    months
        .iter()
        .map(|(month, count, latest)| {
            let page = before / i64::from(page_size) + 1;
            before += count;
            JurisdictionYearMonth {
                month: u32::try_from(*month).expect("a month is 1 to 12"),
                page: u32::try_from(page).expect("a year's pages fit a u32"),
                latest: latest.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_opens_on_the_page_its_newest_day_starts_on() {
        let months = [
            (12, 30, "2025-12-19".to_string()),
            (11, 100, "2025-11-28".to_string()),
            (10, 5, "2025-10-31".to_string()),
        ];
        let pages: Vec<(u32, u32)> = month_pages(&months, 100)
            .iter()
            .map(|m| (m.month, m.page))
            .collect();
        assert_eq!(pages, [(12, 1), (11, 1), (10, 2)]);
    }
}
