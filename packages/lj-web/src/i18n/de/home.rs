use crate::i18n::HomeUi;

pub const HOME: HomeUi = HomeUi {
    eyebrow: "Frei zugänglich und kostenlos",
    headline,
    headline_accent: "für alle.",
    tagline,
    query_label: "Stichwörter oder Frage",
    query_placeholder: "Stichwörter, Frage oder exakte Wortfolge …",
    scope_label: "Suchbereich",
    advanced_search: "Erweiterte Suche",
    browse_directory: "Verzeichnis durchblättern",
    examples_case_law: "Rechtsprechung",
    examples_case_law_queries: |_| {
        &[
            "Arzthaftung Spitalinfektion",
            "übermässige Immissionen Nachbarn Entschädigung",
        ]
    },
    examples_texts: |juris| match juris {
        "fr" => "Gesetze, Gesetzbücher, GAV",
        _ => "Gesetze und Gesetzbücher",
    },
    examples_texts_queries: |juris| match juris {
        "ch" => &[
            "Gewährleistung versteckte Mängel Obligationenrecht",
            "Kündigung während der Probezeit",
        ],
        _ => &[
            "Gewährleistung versteckte Mängel Obligationenrecht",
            "Feiertage Gesamtarbeitsvertrag Bäckerei",
        ],
    },
    examples_notices: "Ausschreibungen, Unternehmensmeldungen",
    examples_notices_queries: |juris| match juris {
        "fr" => &["voirie communale", "redressement judiciaire"],
        _ => &[],
    },
    examples_directory_queries: |juris| match juris {
        "fr" => &["SNCF"],
        _ => &[],
    },
    mcp_eyebrow: "MCP-Connector",
    mcp_pitch: "Verbinden Sie Ihre KI (Claude, ChatGPT, Perplexity, Mistral …) mit dem Recht.",
    mcp_setup: "Einrichten",
    stat_decisions: "Entscheide",
    stat_texts: "Erlasse",
};

fn headline(adjective: Option<&str>) -> String {
    match adjective {
        Some(adjective) => format!("Das {adjective} Recht, "),
        None => "Das Recht, ".to_string(),
    }
}

fn tagline(juris: &str) -> &'static str {
    match juris {
        "fr" => "Durchsuchen Sie Gerichtsentscheide, Gesetze, Gesetzbücher, Gesamtarbeitsverträge und öffentliche Ausschreibungen oder das Verzeichnis der Parteien und der Anwältinnen und Anwälte.",
        "ch" | "be" | "mg" | "dj" | "ma" | "tg" | "tn" => "Durchsuchen Sie Gerichtsentscheide, Gesetze, Gesetzbücher und das Amtsblatt.",
        _ => "Durchsuchen Sie Gerichtsentscheide, Gesetze und Gesetzbücher.",
    }
}
