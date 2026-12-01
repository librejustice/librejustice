//! The reader's jurisdiction, and the seats a search held within it reads.

use lj_dtos::ReaderJurisdiction;

use crate::error::{validation, ApiError, Result};
use crate::referential::Referential;

/// The states whose courts hold decisions, France first, then by name. A root
/// that is an organisation's court, `EU` or `OHADA`, is no state.
pub fn known(refs: &Referential) -> Vec<ReaderJurisdiction> {
    let organisations = organisation_courts();
    let mut states: Vec<ReaderJurisdiction> = refs
        .seat_nodes()
        .iter()
        .filter(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_uppercase()))
        .filter(|p| !organisations.contains(&p.as_str()))
        .map(|p| {
            let code = p.to_ascii_lowercase();
            ReaderJurisdiction {
                seats: scope_seats(&code),
                label: refs.label(&format!("geo:{p}")).to_string(),
                code,
            }
        })
        .collect();
    states.sort_by_cached_key(|j| (j.code != "fr", lj_fold::fold(&j.label)));
    states
}

/// The seat roots of the courts ruling on a journal's law, the organisations' courts.
fn organisation_courts() -> Vec<&'static str> {
    lj_norm::applicability::journals()
        .iter()
        .flat_map(|j| j.courts.iter().copied())
        .collect()
}

/// A jurisdiction code as the addresses write it, two lower-case letters.
pub(crate) fn parse_home(value: &str) -> Result<String> {
    if value.len() == 2 && value.bytes().all(|b| b.is_ascii_lowercase()) {
        Ok(value.to_string())
    } else {
        Err(ApiError::Unprocessable(validation::value_error(
            &["query", "home"],
            value,
            "a jurisdiction is two lower-case letters",
        )))
    }
}

/// The jurisdiction's own order, then the courts of the organisations whose law reaches it.
pub(crate) fn scope_seats(home: &str) -> Vec<String> {
    let order = home.to_ascii_uppercase();
    let path = if order == "FR" {
        vec![
            format!("geo:{}", lj_dtos::DEFAULT_READER_PLACE),
            "geo:FR".to_string(),
        ]
    } else {
        vec![format!("geo:{order}")]
    };
    let courts = lj_norm::journal_rules::court_orders(&path);
    std::iter::once(order)
        .chain(courts.into_iter().map(str::to_string))
        .collect()
}

/// The seats a decision's similar decisions are drawn from: its state's scope;
/// the European courts' for a decision of the Union or of the CEDH; its own court
/// for an organisation's.
pub fn similar_scope(seat_paths: &[String]) -> Vec<String> {
    let root = seat_paths
        .iter()
        .find(|p| !p.contains('.'))
        .map(String::as_str)
        .unwrap_or_default();
    if root == "EU" || seat_paths.iter().any(|p| p == "INTL.CEDH") {
        vec!["EU".to_string(), "INTL.CEDH".to_string()]
    } else if root.len() == 2 {
        scope_seats(root)
    } else {
        vec![root.to_string()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seats(home: &str) -> std::collections::BTreeSet<String> {
        scope_seats(home).into_iter().collect()
    }

    fn set(v: &[&str]) -> std::collections::BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// France reads the Union's courts and the CEDH, Switzerland the CEDH and not
    /// the Union's, Senegal its three West African organisations and the African
    /// Union's court, Morocco, outside its Protocol, its own courts; every one the
    /// United Nations bodies and the International Court of Justice.
    #[test]
    fn a_jurisdiction_reads_the_courts_of_the_organisations_it_belongs_to() {
        assert_eq!(
            seats("fr"),
            set(&["FR", "EU", "INTL.CEDH", "INTL.CEDS", "INTL.ONU", "INTL.CIJ"])
        );
        assert_eq!(
            seats("ch"),
            set(&["CH", "INTL.CEDH", "INTL.CEDS", "INTL.ONU", "INTL.CIJ"])
        );
        assert_eq!(
            seats("be"),
            set(&["BE", "EU", "INTL.CEDH", "INTL.CEDS", "INTL.ONU", "INTL.CIJ"])
        );
        assert_eq!(
            seats("sn"),
            set(&[
                "SN",
                "OHADA",
                "UEMOA",
                "CEDEAO",
                "UNIONAFRICAINE",
                "INTL.ONU",
                "INTL.CIJ"
            ])
        );
        assert_eq!(
            seats("cm"),
            set(&[
                "CM",
                "OHADA",
                "CEMAC",
                "UNIONAFRICAINE",
                "INTL.ONU",
                "INTL.CIJ"
            ])
        );
        assert_eq!(seats("ma"), set(&["MA", "INTL.ONU", "INTL.CIJ"]));
    }

    fn similar(paths: &[&str]) -> std::collections::BTreeSet<String> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        similar_scope(&paths).into_iter().collect()
    }

    /// A national decision's similar decisions come from its jurisdiction's default
    /// scope, a European court's from the European courts, an organisation court's
    /// from that court.
    #[test]
    fn similar_decisions_stay_in_the_source_s_scope() {
        assert_eq!(
            similar(&["FR", "FR.CC", "FR.CC.C1_CIVILE"]),
            set(&["FR", "EU", "INTL.CEDH", "INTL.CEDS", "INTL.ONU", "INTL.CIJ"])
        );
        assert_eq!(
            similar(&[
                "CH",
                "CH.TRIBUNAL_ADMINISTRATIF",
                "CH.TRIBUNAL_ADMINISTRATIF.BERNE"
            ]),
            set(&["CH", "INTL.CEDH", "INTL.CEDS", "INTL.ONU", "INTL.CIJ"])
        );
        assert_eq!(
            similar(&["SN", "SN.COUR_SUPREME"]),
            set(&[
                "SN",
                "OHADA",
                "UEMOA",
                "CEDEAO",
                "UNIONAFRICAINE",
                "INTL.ONU",
                "INTL.CIJ"
            ])
        );
        assert_eq!(similar(&["EU", "EU.CJUE"]), set(&["EU", "INTL.CEDH"]));
        assert_eq!(similar(&["INTL", "INTL.CEDH"]), set(&["EU", "INTL.CEDH"]));
        assert_eq!(similar(&["OHADA", "OHADA.CCJA"]), set(&["OHADA"]));
        assert_eq!(
            similar(&["INTL", "INTL.ONU", "INTL.ONU.CCPR"]),
            set(&["INTL"])
        );
        assert_eq!(similar(&["INTL", "INTL.CIJ"]), set(&["INTL"]));
    }

    /// A two-letter root an organisation's court sits at, `EU`, is no state, whatever the
    /// number of courts its journal names.
    #[test]
    fn an_organisation_s_court_is_no_state() {
        let courts = organisation_courts();
        for root in [
            "EU",
            "OHADA",
            "INTL.CEDH",
            "INTL.CEDS",
            "INTL.ONU",
            "INTL.CIJ",
        ] {
            assert!(courts.contains(&root), "{root}");
        }
        assert!(!courts.contains(&"FR"));
    }

    #[test]
    fn a_home_is_two_lower_case_letters() {
        assert!(parse_home("ch").is_ok());
        for bad in ["CH", "che", "c", "c1", ""] {
            assert!(parse_home(bad).is_err(), "{bad}");
        }
    }
}
