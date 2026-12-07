//! Leginova, New Caledonia's law portal: the paths of its API and of its pages.

pub const SITE: &str = "https://leginova.gouv.nc";

pub const CODES_PATH: &str = "/api/code";

/// Every consolidated text, in one answer.
pub const TEXTS_PATH: &str = "/api/texte-consolide";

/// A code whole, its tree and its articles.
pub fn code_path(slug: &str) -> String {
    format!("/api/code/{slug}/contenu-complet")
}

pub fn text_path(slug: &str) -> String {
    format!("/api/texte-consolide/{slug}")
}

pub fn code_page(slug: &str) -> String {
    format!("{SITE}/codes/{slug}")
}

pub fn text_page(slug: &str) -> String {
    format!("{SITE}/textes-consolides/{slug}")
}
