//! The address of a parliamentary document under `/norm/fr/`, unique beside the French texts' slugs.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use lj_norm::parliament;
use lj_store::repository::{DecisionRepository, ParliamentSlugSource};

use super::slugs::{truncate_slug, DANGLING, WIDE_SLUG_LEN};

fn slug_base(d: &ParliamentSlugSource) -> String {
    let kind = parliament::kind_label(&d.kind).unwrap_or(&d.kind);
    let chamber = parliament::chamber_name(&d.chamber);
    let period =
        parliament::period(&d.chamber, d.session.as_deref(), d.legislature).unwrap_or_default();
    let title = d.title.as_deref().unwrap_or_default();
    let raw = match d.kind.as_str() {
        "CRSA" => format!("{kind} {chamber} {title}"),
        "AMEN" => {
            let title = title.replace(" (Rect)", "");
            let title = match title.split_once(" rect.") {
                Some((head, tail)) => {
                    format!(
                        "{head}{}",
                        tail.find(" au texte").map_or("", |i| &tail[i..])
                    )
                }
                None => title,
            };
            format!("{title} {chamber} {period}")
        }
        _ => {
            let id = format!(
                "{kind} {chamber} n {} {period}",
                d.number.as_deref().unwrap_or_default()
            );
            return with_object(&lj_fold::slug(&id, '-'), kind, d);
        }
    };
    lj_fold::slug(&raw, '-')
}

/// A numbered document's slug followed by its title, else its dossier's, the kind it repeats
/// taken off, cut on a word and never on a dangling article.
fn with_object(id: &str, kind: &str, d: &ParliamentSlugSource) -> String {
    let object = d
        .title
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .or(d.dossier_title.as_deref())
        .map(|o| lj_fold::slug(o, '-'))
        .unwrap_or_default();
    let kind = format!("{}-", lj_fold::slug(kind, '-'));
    joined(id, object.strip_prefix(&kind).unwrap_or(&object))
}

/// A dossier's slug: `dossier-legislatif-` and its title.
fn dossier_slug(title: &str) -> String {
    joined("dossier-legislatif", &lj_fold::slug(title, '-'))
}

/// `id-object`, cut on a word and never on a dangling article.
fn joined(id: &str, object: &str) -> String {
    if object.is_empty() {
        return id.to_string();
    }
    let full = truncate_slug(&format!("{id}-{object}"), WIDE_SLUG_LEN);
    let mut tokens: Vec<&str> = full.split('-').collect();
    let floor = id.split('-').count();
    while tokens.len() > floor && tokens.last().is_some_and(|t| DANGLING.contains(t)) {
        tokens.pop();
    }
    tokens.join("-")
}

/// Fills the documents' and the dossiers' `slug` where it is null, under the lock of the texts'
/// slug pass, which reads these too.
pub(super) async fn assign_parliament_slugs(repo: &DecisionRepository<'_>) -> Result<u64> {
    repo.begin_slug_pass()
        .await
        .map_err(|e| anyhow!("begin_slug_pass: {e}"))?;
    let written = slug_pass(repo).await;
    repo.end_slug_pass(written.is_ok())
        .await
        .map_err(|e| anyhow!("end_slug_pass: {e}"))?;
    written
}

async fn slug_pass(repo: &DecisionRepository<'_>) -> Result<u64> {
    let kinds: Vec<&str> = parliament::KINDS.iter().map(|(kind, _)| *kind).collect();
    let pending = repo
        .parliament_documents_without_slug(&kinds)
        .await
        .map_err(|e| anyhow!("parliament_documents_without_slug: {e}"))?;
    let dossiers = repo
        .parliament_dossiers_without_slug()
        .await
        .map_err(|e| anyhow!("parliament_dossiers_without_slug: {e}"))?;
    if pending.is_empty() && dossiers.is_empty() {
        return Ok(0);
    }
    let mut taken: HashSet<String> = repo
        .existing_text_slugs()
        .await
        .map_err(|e| anyhow!("existing_text_slugs: {e}"))?
        .into_iter()
        .filter(|(jurisdiction, _)| jurisdiction == "FR")
        .map(|(_, slug)| slug)
        .collect();
    let mut free = |base: String| {
        let slug = std::iter::once(base.clone())
            .chain((2..).map(|i| format!("{base}-{i}")))
            .find(|s| !taken.contains(s))
            .expect("an ordinal is free");
        taken.insert(slug.clone());
        slug
    };
    let documents: Vec<(String, String)> = pending
        .into_iter()
        .map(|d| {
            let slug = free(slug_base(&d));
            (d.uid, slug)
        })
        .collect();
    let dossiers: Vec<(String, String)> = dossiers
        .into_iter()
        .map(|(uid, title)| (uid, free(dossier_slug(&title))))
        .collect();
    let mut written = 0;
    for chunk in documents.chunks(10_000) {
        written += repo
            .set_parliament_slugs(chunk)
            .await
            .map_err(|e| anyhow!("set_parliament_slugs: {e}"))?;
    }
    let mut dossiers_written = 0;
    for chunk in dossiers.chunks(10_000) {
        dossiers_written += repo
            .set_parliament_dossier_slugs(chunk)
            .await
            .map_err(|e| anyhow!("set_parliament_dossier_slugs: {e}"))?;
    }
    tracing::info!(
        documents = written,
        dossiers = dossiers_written,
        "parliament: slugs minted"
    );
    Ok(written + dossiers_written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slug(chamber: &str, kind: &str, number: &str, session: Option<&str>, title: &str) -> String {
        slug_base(&source(chamber, kind, number, session, Some(title), None))
    }

    fn source(
        chamber: &str,
        kind: &str,
        number: &str,
        session: Option<&str>,
        title: Option<&str>,
        dossier: Option<&str>,
    ) -> ParliamentSlugSource {
        ParliamentSlugSource {
            uid: String::new(),
            chamber: chamber.to_string(),
            kind: kind.to_string(),
            number: Some(number.to_string()),
            session: session.map(str::to_string),
            legislature: Some(17),
            title: title.map(str::to_string),
            dossier_title: dossier.map(str::to_string),
        }
    }

    #[test]
    fn a_document_is_named_by_its_kind_chamber_number_period_and_title() {
        assert_eq!(
            slug(
                "senat",
                "RAPP",
                "762",
                Some("2025-2026"),
                "Accélération de l'action publique"
            ),
            "rapport-senat-n-762-2025-2026-acceleration-de-l-action-publique"
        );
        assert_eq!(
            slug(
                "an",
                "RINF",
                "3484",
                None,
                "rapport d'information sur la mission"
            ),
            "rapport-d-information-assemblee-nationale-n-3484-17e-legislature-sur-la-mission"
        );
        assert_eq!(
            slug(
                "an",
                "RAPP",
                "3538",
                None,
                "rapport  de la commission mixte paritaire chargée de proposer un texte les dispositions restant en discussion"
            ),
            "rapport-assemblee-nationale-n-3538-17e-legislature-de-la-commission-mixte-paritaire-chargee-de-proposer-un-texte"
        );
        assert_eq!(
            slug_base(&source(
                "senat",
                "RAPP",
                "194",
                Some("2026-2027"),
                Some(""),
                Some("Projet de loi de financement de la sécurité sociale pour 2027")
            )),
            "rapport-senat-n-194-2026-2027-projet-de-loi-de-financement-de-la-securite-sociale-pour-2027"
        );
        assert_eq!(
            slug(
                "an",
                "CRSA",
                "56",
                None,
                "Deuxième séance du mercredi 04 novembre 2026"
            ),
            "compte-rendu-assemblee-nationale-deuxieme-seance-du-mercredi-04-novembre-2026"
        );
        assert_eq!(
            slug("senat", "CRSA", "", None, "Séance du 12 novembre 2025"),
            "compte-rendu-senat-seance-du-12-novembre-2025"
        );
        assert_eq!(
            slug(
                "an",
                "AMEN",
                "CF207",
                None,
                "Amendement n° CF207 au texte n° 2247"
            ),
            "amendement-n-cf207-au-texte-n-2247-assemblee-nationale-17e-legislature"
        );
        assert_eq!(
            slug(
                "an",
                "AMEN",
                "1478 (Rect)",
                None,
                "Amendement n° 1478 (Rect) au texte n° 1907"
            ),
            "amendement-n-1478-au-texte-n-1907-assemblee-nationale-17e-legislature"
        );
        assert_eq!(
            slug(
                "senat",
                "AMEN",
                "98",
                Some("2002-2003"),
                "Amendement n° 98 rect. bis au texte n° 170"
            ),
            "amendement-n-98-au-texte-n-170-senat-2002-2003"
        );
    }
}
