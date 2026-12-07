//! Lexpol, French Polynesia's law portal: the paths of its listing of consolidated versions, of a text's page, of a version's text.

use base64::Engine;
use serde_json::json;

pub const SITE: &str = "https://lexpol.cloud.pf";

/// Lexpol answers an empty body past a hundred rows.
pub const LISTING_ROWS: usize = 100;

/// The consolidated versions, newest first, `LISTING_ROWS` from `offset`.
pub fn listing_path(offset: usize) -> String {
    let query = json!({
        "page": "consolidations",
        "chargement_separe": false,
        "filtres": {},
        "tri": "x.dateconsolidation desc nulls last, t.datetexte desc nulls last, t.id_texte desc",
        "offset": offset,
        "limit": LISTING_ROWS,
        "type_charge_liste": "liste_et_filtre",
    });
    let data = base64::engine::general_purpose::STANDARD.encode(query.to_string());
    format!("/action.php?module=liste&action=charger&data={data}")
}

pub fn page_path(id: u64) -> String {
    format!("/LexpolAfficheTexte.php?texte={id}")
}

/// A version whole, or a code's table of contents.
pub fn version_path(editor: u64, version: u64, id: u64) -> String {
    format!("/action.php?module=conso&action=affiche_texte&id_texte={editor}&id_version={version}&id_texte_lexpol={id}&lg=fr")
}

pub fn part_path(editor: u64, version: u64, id: u64, node: u64) -> String {
    format!("/action.php?module=conso&action=affiche_partie&id_texte={editor}&id_version={version}&id_texte_lexpol={id}&id_partie={node}&lg=fr")
}
