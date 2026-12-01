//! Meta generiques du site + page 404.

/// Carte Open Graph (1200x630). The image prints its host, so each host has its own card.
pub fn og_image() -> String {
    let card = match crate::site::web().ends_with("librejustice.org") {
        true => "og-card-v5.png",
        false => "og-card-v4.png",
    };
    crate::site::web_url(&format!("/{card}"))
}

/// JSON-LD d'entité, posé sur l'accueil : une `Organization` et un `WebSite`
/// liés par `@id`. Les `sameAs` listent les endroits où le nom LibreJustice est
/// déjà porté ailleurs (dépôt, réutilisation data.gouv, annuaire MCP), ce qui
/// rattache ces profils au domaine pour un moteur.
pub fn site_jsonld() -> String {
    let web = crate::site::web();
    serde_json::json!({
        "@context": "https://schema.org",
        "@graph": [
            {
                "@type": "Organization",
                "@id": format!("{web}/#organization"),
                "name": "LibreJustice",
                "alternateName": "Libre Justice",
                "url": format!("{web}/"),
                "logo": format!("{web}/icon-192.png"),
                "sameAs": [
                    "https://github.com/librejustice",
                    "https://github.com/librejustice/librejustice",
                    "https://www.data.gouv.fr/reuses/librejustice-moteur-de-recherche-libre-sur-la-jurisprudence-et-les-textes-de-loi-francais",
                    "https://glama.ai/mcp/servers/fnxeb5mhsh"
                ]
            },
            {
                "@type": "WebSite",
                "@id": format!("{web}/#website"),
                "name": "LibreJustice",
                "alternateName": "Libre Justice",
                "url": format!("{web}/"),
                "inLanguage": ["fr", "de", "nl"],
                "publisher": { "@id": format!("{web}/#organization") }
            }
        ]
    })
    .to_string()
}

/// URL canonique d'une page decision.
pub fn canonical_url(
    jurisdiction_type: lj_dtos::JurisdictionType,
    jurisdiction_code: Option<&str>,
    id: &str,
) -> String {
    crate::site::web_url(&lj_dtos::decision_path(
        jurisdiction_type,
        jurisdiction_code,
        id,
    ))
}

/// The page's canonical address in the reader's language: each version is its own canonical.
#[leptos::component]
pub fn Canonical(#[prop(into)] href: String) -> impl leptos::IntoView {
    let href = crate::i18n::in_lang(&href, crate::i18n::use_reader_lang().get());
    leptos::view! { <leptos_meta::Link rel="canonical" href=href /> }
}
