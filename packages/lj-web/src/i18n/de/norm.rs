use crate::i18n::NormUi;

pub const NORM: NormUi = NormUi {
    article_n,
    article_of,
    art_short,
    article_status,
    read_from: "Standort",
    not_found_title: "Artikel nicht gefunden - LibreJustice",
    no_version_on,
    unknown_address:
        "Diese URL bezeichnet weder einen uns bekannten Ort noch ein uns bekanntes Datum",
    see_in_force: "Geltende Fassung anzeigen",
    gap_explained,
    gap_unexplained,
    version_before,
    version_after,
    in_force_on,
    wording_of,
    since,
    article_expired: "Dieser Artikel ist nicht mehr in Kraft",
    version_expired: "Diese Fassung ist nicht mehr in Kraft",
    in_force: "In Kraft",
    will_enter_into_force: "Inkrafttreten dieses Artikels",
    will_be_modified: "Änderung dieses Artikels",
    neighbours: "Benachbarte Artikel",
    article_versions: "Fassungen des Artikels",
    back_to_in_force: "Zur geltenden Fassung",
    on_date: "Stand am",
    source_legi: "LEGI-Datenbank · DILA",
    source_jorf: "Journal officiel · DILA",
    same_chapter: "Im selben Kapitel",
    text_unavailable: "Text nicht verfügbar.",
    unofficial_translation: "Nichtamtliche Übersetzung",
    automatic_translation: "Automatische Übersetzung, nicht geprüft",
    original_text: "Originaltext",
    original_text_arabic: "Originaltext (Arabisch)",
    original_text_in,
    notes: "Hinweise",
    modifies: "Ändert",
    creates: "Fügt ein",
    repeals: "Hebt auf",
    preparatory_work: ", Materialien auf Légifrance",
    law_dossier: ", Gesetzgebungsverfahren",
    parliamentary_work,
    places_and_more,
    at_this_date: "an diesem Datum",
    today: "heute",
    read_from_place,
    not_applicable_frozen,
    not_applicable,
    no_mention,
    frozen,
    outside_window,
    applies_elsewhere: " Er gilt in: ",
    by_rule,
    applies_in,
    since_clause,
    start_undated: " (Beginn von der Quelle nicht datiert)",
    stops_on,
    end_computed: " (Ende aus dem folgenden Stand abgeleitet)",
    by_source,
    competing,
    applies_in_short,
    also_applies,
    metropole: "Europäisches Frankreich",
    overseas_identity: "Übersee, legislative Identität",
    overseas_specialty: "Übersee, legislative Spezialität",
    other_states: "Andere Staaten",
    other_version: "andere Fassung",
    filter_places: "Filtern (z. B. Mayotte …)",
    no_place_matches: "Kein passender Ort.",
    undetermined_date: "zu einem noch unbestimmten Zeitpunkt",
    on_day,
    in_force_from_to,
    in_force_since,
    compare_versions: "Fassungen vergleichen",
    versions: "Fassungen",
    initial_version: "Erste Fassung",
    upcoming: "noch nicht in Kraft",
    by: "durch ",
    related_articles: "Verknüpfte Artikel",
    often_cited_with: "Oft zitiert mit",
    cited_together_in,
    copy_reference: "Referenz kopieren",
    most_cited: "Meistzitierte Artikel",
    cited_by: "Zitiert in",
    this_article: "diesen Artikel",
    this_division: "diese Gliederungseinheit",
    cites_division_articles,
    loading_decisions: "Entscheide werden geladen …",
    citing_unavailable,
    no_citing_decision,
    see_all_citing,
    cites_art_one,
    cites_art_list,
    cites_art_more,
    invalid_article: "Ungültige Artikelreferenz",
    invalid_section: "Ungültige Abschnittsreferenz",
    nothing_at_address: "Unter dieser URL gibt es weder einen Artikel noch eine Gliederungseinheit",
    invalid_code: "Ungültiges Gesetzbuch",
    norms: "Erlasse",
    code_not_found_title: "Gesetzbuch nicht gefunden - LibreJustice",
    code_description,
    year_n,
    undated: "ohne Datum",
    data_sources: "Daten & Quellen",
    journal_name: super::journal_name,
    text_will_change: "Änderung dieses Erlasses",
    text_repealed: "Dieser Erlass ist aufgehoben.",
    text_heading: "Text",
    pub_notice: "Erläuterung",
    pub_summary: "Zusammenfassung",
    pub_visas: "Ingress",
    pub_text: "Publizierter Text",
    pub_signatories: "Unterzeichnende",
    pub_preparatory: "Materialien",
    search_in_code: "In diesem Gesetzbuch suchen",
    search_in_code_placeholder: "In diesem Gesetzbuch suchen …",
    loading_toc: "Inhaltsverzeichnis wird geladen …",
    toc_unavailable,
    full_text: "Volltext",
    toc: "Inhaltsverzeichnis",
    text_plan: "Gliederung",
    n_art,
    read: "Lesen",
    loading: "Wird geladen …",
    contents: "Inhaltsverzeichnis",
    section_not_found_title: "Abschnitt nicht gefunden - LibreJustice",
    section_description,
    section_count,
    show_repealed: "Aufgehobene Artikel anzeigen",
    hide_repealed: "Aufgehobene Artikel ausblenden",
    related_articles_divisions: "Verknüpfte Artikel und Gliederungseinheiten",
    in_this_division: "In dieser Gliederungseinheit",
    previous_block: "← Vorheriger Abschnitt",
    next_block: "Nächster Abschnitt →",
    neighbour_divisions: "Benachbarte Gliederungseinheiten",
    nota: "Hinweis",
    compare_not_found_title: "Vergleich nicht gefunden - LibreJustice",
    change_n,
    reference_version: "Referenzfassung",
    absent_paragraph: "Absatz fehlt in dieser Fassung",
    compared_version: "Vergleichsfassung",
    deleted_paragraph: "Absatz gestrichen",
    compare_title,
    identical: "Die beiden Fassungen sind Wort für Wort identisch.",
    n_changes,
    go_to_first: "Zur ersten",
    back_to_article,
    comparator: "Fassungsvergleich",
    reference: "Referenz",
    compared: "Vergleich",
    removed: "entfernt",
    removed_from: " (aus der Referenzfassung)",
    added: "eingefügt",
    added_in: " (in der Vergleichsfassung)",
    notice_description_on,
    notice_description,
    fact_published: "Publikationsdatum",
    fact_text_date: "Datum des Erlasses",
    fact_articles: "Anzahl der Artikel",
    fact_last_modified: "Letzte Änderung",
    fact_nature: "Art",
    fact_issuer: "Erlassende Behörde",
    in_force_text: "Geltende Fassung: ",
    printed_decision: "Die Entscheidung: ",
    see_official: "Amtliche Publikation ansehen",
    fact_authors: "Urheber",
    fact_fate: "Ergebnis",
    fact_dossier: "Gesetzgebungsverfahren",
    law_of_dossier: "Aus dem Verfahren hervorgegangenes Gesetz: ",
    fact_state: "Stand",
    fact_filed: "Einreichung",
    fact_period: "Legislaturperiode",
    fact_law: "Aus dem Verfahren hervorgegangenes Gesetz",
    dossier_documents: "Dokumente des Verfahrens",
    state_on: |state, day| format!("{state} am {day}"),
    action_verb,
    amends,
};

fn article_n(num: &str) -> String {
    if lj_dtos::num_names_its_unit(num) {
        num.to_string()
    } else {
        format!("Art. {}", super::article_num(num))
    }
}

fn article_of(num: &str, text: &str) -> String {
    format!("{} {text}", article_n(num))
}

fn art_short(num: &str) -> String {
    article_n(num)
}

fn no_version_on(day: &str) -> String {
    format!("Keine Fassung dieses Artikels am {day}")
}

fn gap_explained(status: &str, closed: &str, resumed: &str) -> String {
    format!(
        "{status} am {closed}, ab dem {resumed} wieder vorhanden: Am gewählten Datum gab es unter dieser Nummer keinen Artikel."
    )
}

fn gap_unexplained(closed: &str, resumed: &str) -> String {
    format!(
        "Der Artikel besteht vor und nach diesem Datum, doch zwischen dem {closed} und dem {resumed} liegt uns keine Fassung vor."
    )
}

fn version_before(day: &str) -> String {
    format!("Vorherige Fassung vom {day}")
}

fn version_after(day: &str) -> String {
    format!("Folgende Fassung vom {day}")
}

fn in_force_on(day: &str) -> String {
    format!("Am {day} geltende Fassung")
}

fn wording_of(day: &str) -> String {
    format!("Fassung vom {day}")
}

fn since(day: &str) -> String {
    format!("seit dem {day}")
}

fn original_text_in(lang: &str) -> String {
    format!("Originaltext ({lang})")
}

fn parliamentary_work(n: usize) -> String {
    format!("Parlamentarische Materialien · {n}")
}

fn places_and_more(places: &str, more: usize) -> String {
    format!("{places} und {more} weitere Orte")
}

fn read_from_place(place: &str) -> String {
    format!("Standort {place}: ")
}

fn not_applicable_frozen(lead: &str, day: &str) -> String {
    format!(
        "{lead}Dieser Artikel gilt dort nicht: Er war am {day} nicht in Kraft, dem Tag, an dem die Zuständigkeit für das Rechtsgebiet an die Gebietskörperschaft überging."
    )
}

fn not_applicable(lead: &str, when: &str) -> String {
    format!("{lead}Dieser Artikel gilt dort {when} nicht.")
}

fn no_mention(lead: &str) -> String {
    format!(
        "{lead}Ein Gesetz gilt dort nur, wenn ein Erlass es vorsieht, und es wurde kein Vermerk gefunden, der diesen Artikel dorthin erstreckt."
    )
}

fn frozen(lead: &str, day: &str) -> String {
    format!(
        "{lead}Die Zuständigkeit für das Rechtsgebiet liegt seit dem {day} bei der Gebietskörperschaft. Der nationale Erlass gilt dort in seiner Fassung von diesem Datum weiter, solange die Gebietskörperschaft ihn nicht ersetzt hat: Angezeigt wird diese Fassung."
    )
}

fn outside_window(place: &str, when: &str) -> String {
    format!("Kein Stand dieses Artikels ist {when} bekannt (Standort {place}).")
}

fn by_rule(rule: &str) -> String {
    format!("Gemäss Regel: «{rule}»")
}

fn applies_in(lead: &str, places: &str) -> String {
    format!("{lead}Geltungsbereich {places}")
}

fn since_clause(day: &str) -> String {
    format!(", seit dem {day}")
}

fn stops_on(day: &str) -> String {
    format!(", endet am {day}")
}

fn by_source(clause: &str) -> String {
    format!("Gemäss Quelle: «{clause}»")
}

fn competing(place: &str, when: &str) -> String {
    format!(
        "Mehrere Stände gelten {when} (Standort {place}), und die Quelle entscheidet nicht zwischen ihnen. Ebenfalls anwendbar, in einer anderen Fassung: "
    )
}

fn applies_in_short(place: &str) -> String {
    format!("Geltungsbereich {place}")
}

fn also_applies(n: usize) -> String {
    match n {
        1 => "gilt auch an 1 weiteren Ort".to_string(),
        n => format!("gilt auch an {n} weiteren Orten"),
    }
}

fn on_day(day: &str) -> String {
    format!("am {day}")
}

fn in_force_from_to(start: &str, end: &str) -> String {
    format!("In Kraft vom {start} bis {end}")
}

fn in_force_since(start: &str) -> String {
    format!("In Kraft seit dem {start}")
}

fn cited_together_in(decisions: &str) -> String {
    format!("Gemeinsam zitiert in {decisions}")
}

fn cites_division_articles(n: i64) -> String {
    match n {
        1 => "zitiert 1 Artikel dieser Gliederungseinheit".to_string(),
        n => format!("zitiert {n} Artikel dieser Gliederungseinheit"),
    }
}

fn citing_unavailable(error: &str) -> String {
    format!("Zitierende Entscheide nicht verfügbar ({error}).")
}

fn no_citing_decision(subject: &str) -> String {
    format!("Es wurde noch kein Entscheid gefunden, der {subject} zitiert.")
}

fn see_all_citing(subject: &str) -> String {
    format!("Alle Entscheide anzeigen, die {subject} zitieren")
}

fn cites_art_one(num: &str) -> String {
    format!("zitiert Art. {}", super::article_num(num))
}

fn cites_art_list(first: &str, last: &str) -> String {
    format!(
        "zitiert Art. {} und {}",
        super::article_num(first),
        super::article_num(last)
    )
}

fn cites_art_more(named: &str, more: usize) -> String {
    format!("zitiert Art. {named} und {more} weitere")
}

fn code_description(title: &str, articles: i64) -> String {
    format!("{title}: {articles} Artikel. Konsolidiert, Fassungen nach Stichtag.")
}

fn year_n(year: i32) -> String {
    format!("Jahr {year}")
}

fn toc_unavailable(error: &str) -> String {
    format!("Inhaltsverzeichnis nicht verfügbar ({error}).")
}

fn n_art(n: &str) -> String {
    format!("{n} Art.")
}

fn section_description(title: &str, text: &str) -> String {
    format!(
        "{title}, {text}. Die Artikel der Gliederungseinheit fortlaufend, in der geltenden konsolidierten Fassung."
    )
}

fn section_count(in_force: usize, repealed: usize) -> String {
    match (in_force, repealed) {
        (1, 0) => "1 Artikel in Kraft".to_string(),
        (n, 0) => format!("{n} Artikel in Kraft"),
        (n, 1) => format!("{n} in Kraft, 1 aufgehoben"),
        (n, m) => format!("{n} in Kraft, {m} aufgehoben"),
    }
}

fn change_n(n: usize) -> String {
    format!("Änderung {n}")
}

fn compare_title(num: &str, text: &str) -> String {
    format!(
        "Fassungen von Art. {} {text} - LibreJustice",
        super::article_num(num)
    )
}

fn n_changes(n: usize) -> String {
    let plural = if n == 1 { "" } else { "en" };
    format!("{n} Änderung{plural}")
}

fn back_to_article(num: &str, text: &str) -> String {
    format!("← Art. {} {text}", super::article_num(num))
}

fn notice_description_on(title: &str, journal: &str, day: &str) -> String {
    format!(
        "{title}, publiziert am {day} im {}.",
        super::journal_name(journal)
    )
}

fn notice_description(title: &str, journal: &str) -> String {
    format!("{title}, publiziert im {}.", super::journal_name(journal))
}

fn action_verb(action: &str) -> Option<&'static str> {
    match action {
        "modifie" => Some("geänderte"),
        "cree" => Some("eingefügte"),
        "abroge" => Some("aufgehobene"),
        _ => None,
    }
}

fn amends(title: &str, verbs: &str, codes: &str) -> String {
    format!("{title}: {verbs} Bestimmungen ({codes}).")
}

fn article_status(status: &str) -> Option<&'static str> {
    Some(match status {
        "VIGUEUR" => "In Kraft",
        "MODIFIE" => "Geändert",
        "ABROGE" => "Aufgehoben",
        "PERIME" => "Hinfällig",
        "REMPLACE" => "Ersetzt",
        "TRANSFERE" => "Übertragen",
        "DEPLACE" => "Verschoben",
        "ANNULE" => "Für nichtig erklärt",
        "DENONCE" => "Gekündigt",
        "DISJOINT" => "Abgetrennt",
        "VIGUEUR_DIFF" => "Inkrafttreten aufgeschoben",
        "ABROGE_DIFF" => "Aufhebung aufgeschoben",
        "MODIFIE_MORT_NE" => "Geändert, nie in Kraft getreten",
        _ => return None,
    })
}
