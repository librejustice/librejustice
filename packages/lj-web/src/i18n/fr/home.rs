use crate::i18n::HomeUi;

pub const HOME: HomeUi = HomeUi {
    eyebrow: "Accès libre et gratuit",
    headline,
    headline_accent: "pour tous.",
    tagline,
    query_label: "Mots-clés ou question",
    query_placeholder: "Mots-clés, question ou expression exacte…",
    scope_label: "Portée de la recherche",
    advanced_search: "Recherche avancée",
    browse_directory: "Parcourir l'annuaire",
    examples_case_law: "Jurisprudence",
    examples_case_law_queries: |juris| match juris {
        "dj" => &[
            "requête en annulation des opérations électorales",
            "conformité de la loi organique à la Constitution",
        ],
        _ => &[
            "responsabilité médicale infection nosocomiale",
            "trouble anormal de voisinage indemnisation",
        ],
    },
    examples_texts: |juris| match juris {
        "fr" => "Lois, codes, conventions collectives",
        _ => "Lois et codes",
    },
    examples_texts_queries: |juris| match juris {
        "fr" => &[
            "garantie des vices cachés code civil",
            "jours fériés convention collective de la boulangerie",
        ],
        "dj" => &[
            "contrat de travail période d'essai",
            "sociétés de la zone franche",
        ],
        "be" => &[
            "garantie des vices cachés code civil",
            "divorce pension alimentaire",
        ],
        "lu" => &[
            "délai de prescription de l'action en responsabilité",
            "divorce pension alimentaire",
        ],
        "ch" => &[
            "garantie pour les défauts de la chose vendue",
            "résiliation du contrat de travail pendant le temps d'essai",
        ],
        "ca" => &[
            "délai de prescription de l'action en responsabilité",
            "contrat de travail période d'essai",
        ],
        "tn" => &[
            "code du statut personnel divorce",
            "code des obligations et des contrats vices cachés",
        ],
        "bf" | "cm" | "sn" | "ma" => &[
            "contrat de travail période d'essai",
            "divorce pension alimentaire",
        ],
        "ci" => &[
            "contrat de travail période d'essai",
            "garantie des vices cachés code civil",
        ],
        "tg" => &[
            "divorce pension alimentaire",
            "garantie des vices cachés code civil",
        ],
        "bj" | "ne" | "hu" => &["contrat de travail période d'essai"],
        "mg" => &["code du travail période d'essai"],
        "lb" => &["délai de prescription de l'action en responsabilité"],
        "bi" | "km" | "cg" | "ga" | "ht" | "mu" | "mr" | "ml" | "cf" | "cd" | "st" | "td"
        | "eg" | "gn" => &["divorce pension alimentaire"],
        _ => &[],
    },
    examples_notices: "Marchés publics, vie des entreprises",
    examples_notices_queries: |juris| match juris {
        "fr" => &["voirie communale", "redressement judiciaire"],
        _ => &[],
    },
    examples_directory_queries: |juris| match juris {
        "fr" => &["SNCF"],
        _ => &[],
    },
    mcp_eyebrow: "Connecteur MCP",
    mcp_pitch: "Connectez votre IA (Claude, ChatGPT, Perplexity, Mistral…) au droit.",
    mcp_setup: "Configurer",
    stat_decisions: "Décisions",
    stat_texts: "Textes normatifs",
};

fn headline(adjective: Option<&str>) -> String {
    match adjective {
        Some(adjective) => format!("Le droit {adjective}, "),
        None => "Le droit, ".to_string(),
    }
}

fn tagline(juris: &str) -> &'static str {
    match juris {
        "fr" => "Cherchez dans les décisions de justice, les lois, les codes, les conventions collectives et les marchés publics, ou dans l'annuaire des parties et des avocats.",
        "ch" | "be" | "mg" | "dj" | "ma" | "tg" | "tn" => "Cherchez dans les décisions de justice, les lois, les codes et le journal officiel.",
        _ => "Cherchez dans les décisions de justice, les lois et les codes.",
    }
}
