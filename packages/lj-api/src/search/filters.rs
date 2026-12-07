//! SQL filters: the scalar facets as a pre-filter, the arrays in tantivy or SQL.
//!
//! The referential filters (solution, domain, court, publication, seat and
//! formation paths) target the columns of `decisions`. On the ANN leg
//! (`decision_chunks`, which does not carry them), they pass through an `EXISTS`
//! on `decisions`.

use serde_json::Value;
use tokio_postgres::types::ToSql;

use lj_dtos::{DecisionPart, Domain, JurisdictionType, SearchRequest, Solution};
use lj_vocab::passage_zones;
use lj_vocab::DocumentKind;

/// Param dynamique : on accumule `Box<dyn ToSql>` et on génère les `$n`.
/// `Send` requis pour que les futures de handler axum restent `Send`.
pub(crate) type Params = Vec<Box<dyn ToSql + Sync + Send>>;

pub(crate) fn as_refs(params: &Params) -> Vec<&(dyn ToSql + Sync)> {
    params
        .iter()
        .map(|b| b.as_ref() as &(dyn ToSql + Sync))
        .collect()
}

pub(crate) fn jt_codes(types: &[JurisdictionType]) -> Vec<String> {
    types.iter().map(|t| jt_to_str(*t).to_string()).collect()
}

/// Un tableau de filtre vide n'est pas un filtre : `= ANY('{}')` ne matche rien,
/// donc `{"jurisdiction_type": []}` rendrait zéro résultat sans erreur.
/// [`nonempty`] pose la même règle pour les filtres de chaînes.
pub(crate) fn present<T>(v: &Option<Vec<T>>) -> Option<&[T]> {
    v.as_deref().filter(|s| !s.is_empty())
}

pub(crate) fn jt_to_str(t: JurisdictionType) -> &'static str {
    match t {
        JurisdictionType::Ta => "TA",
        JurisdictionType::Caa => "CAA",
        JurisdictionType::Ce => "CE",
        JurisdictionType::Constit => "CONSTIT",
        JurisdictionType::Tc => "TC",
        JurisdictionType::Cc => "CC",
        JurisdictionType::Ca => "CA",
        JurisdictionType::Tj => "TJ",
        JurisdictionType::Tcom => "TCOM",
        JurisdictionType::Cph => "CPH",
        JurisdictionType::Assises => "ASSISES",
        JurisdictionType::Ccd => "CCD",
        JurisdictionType::Cedh => "CEDH",
        JurisdictionType::Cjue => "CJUE",
        JurisdictionType::Cnda => "CNDA",
        JurisdictionType::Cnil => "CNIL",
        JurisdictionType::Ddd => "DDD",
        JurisdictionType::Adlc => "ADLC",
        JurisdictionType::Amf => "AMF",
        JurisdictionType::Cada => "CADA",
        JurisdictionType::Ccomptes => "CCOMPTES",
        JurisdictionType::Caf => "CAF",
        JurisdictionType::Crtc => "CRTC",
        JurisdictionType::Cdbf => "CDBF",
        JurisdictionType::Arcom => "ARCOM",
        JurisdictionType::Cre => "CRE",
        JurisdictionType::Arcep => "ARCEP",
        JurisdictionType::Art => "ART",
        JurisdictionType::Acpr => "ACPR",
        JurisdictionType::Anj => "ANJ",
        JurisdictionType::Cneser => "CNESER",
        JurisdictionType::Cse => "CSE",
        JurisdictionType::Ceds => "CEDS",
        JurisdictionType::Onu => "ONU",
        JurisdictionType::Cij => "CIJ",
        JurisdictionType::Comeu => "COMEU",
        JurisdictionType::CourSupreme => "COUR_SUPREME",
        JurisdictionType::CourCassation => "COUR_CASSATION",
        JurisdictionType::CourConstitutionnelle => "COUR_CONSTITUTIONNELLE",
        JurisdictionType::CourAppel => "COUR_APPEL",
        JurisdictionType::CourAdministrative => "COUR_ADMINISTRATIVE",
        JurisdictionType::TribunalAdministratif => "TRIBUNAL_ADMINISTRATIF",
        JurisdictionType::TribunalPremiereInstance => "TRIBUNAL_PREMIERE_INSTANCE",
        JurisdictionType::TribunalCommerce => "TRIBUNAL_COMMERCE",
        JurisdictionType::CourCriminelle => "COUR_CRIMINELLE",
        JurisdictionType::CourJustice => "COUR_JUSTICE",
        JurisdictionType::Ccja => "CCJA",
        JurisdictionType::CourDroitsHomme => "COUR_DROITS_HOMME",
        JurisdictionType::AutoriteAdministrative => "AUTORITE_ADMINISTRATIVE",
    }
}

/// Sérialise un enum schéma vers son code SCREAMING (via serde_json).
fn enum_code<T: serde::Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// Uids complets `facet_value` d'une sélection d'enums : `prefix:<CODE>`.
pub(crate) fn enum_uids<T: serde::Serialize>(prefix: &str, vs: &[T]) -> Vec<String> {
    vs.iter()
        .map(|v| format!("{prefix}:{}", enum_code(v)))
        .collect()
}

/// The uids a selection of solution roots matches: a decision carries a leaf.
pub(crate) fn solution_uids(roots: &[Solution]) -> Vec<String> {
    roots
        .iter()
        .flat_map(|root| root.leaves())
        .map(|leaf| format!("solution:{leaf}"))
        .collect()
}

/// A selected root matches itself and its leaves, the codes of `Domain::ALL`
/// prefixed `<ROOT>_`; a leaf, or a root with none, matches itself alone.
pub(crate) fn legal_domain_uids(selected: &[Domain]) -> Vec<String> {
    let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for d in selected {
        let code = enum_code(d);
        let leaf_prefix = format!("{code}_");
        out.insert(format!("legal_domain:{code}"));
        for other in Domain::ALL {
            let oc = enum_code(&other);
            if oc.starts_with(&leaf_prefix) {
                out.insert(format!("legal_domain:{oc}"));
            }
        }
    }
    out.into_iter().collect()
}

/// Ajoute une clause `sql` (avec `$?` substitué par le prochain placeholder) +
/// son param.
fn add_clause(
    clauses: &mut Vec<String>,
    params: &mut Params,
    idx: &mut usize,
    sql: &str,
    p: Box<dyn ToSql + Sync + Send>,
) {
    clauses.push(sql.replace("$?", &format!("${idx}")));
    params.push(p);
    *idx += 1;
}

/// Table ciblée par le filtre : `decisions` (alias `d`, toutes colonnes
/// locales) côté jambes BM25, ou `decision_chunks` (alias `c`) côté ANN — les
/// colonnes référentielles `_uid`/`jurisdiction_code` n'existent que sur
/// `decisions`, elles y sont atteintes par `EXISTS`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterTable {
    Decisions,
    Chunks,
}

/// Construit le filtre facettes scalaire d'une jambe. Renvoie le fragment SQL
/// (préfixé ` AND `), en remplissant `params` à partir de `next_idx`.
pub(crate) fn build_facet_filter(
    req: &SearchRequest,
    next_idx: &mut usize,
    params: &mut Params,
    arrays: ArrayFilters,
    table: FilterTable,
) -> String {
    let alias = match table {
        FilterTable::Decisions => "d",
        FilterTable::Chunks => "c",
    };
    let mut clauses: Vec<String> = Vec::new();
    // Colonnes présentes sur les deux tables (dénormalisées côté chunks).
    if let Some(types) = present(&req.jurisdiction_type) {
        add_clause(
            &mut clauses,
            params,
            next_idx,
            &format!("{alias}.jurisdiction_type = ANY($?)"),
            Box::new(jt_codes(types)),
        );
    }
    if arrays == ArrayFilters::AsSql {
        for (col, values) in array_filter_values(req) {
            add_clause(
                &mut clauses,
                params,
                next_idx,
                &format!("{alias}.{col} && $?::text[]"),
                Box::new(values),
            );
        }
        // `publication_codes` est dénormalisée sur les deux tables : clause directe
        // sur l'alias local, aucun `EXISTS` vers `decisions`. Côté jambes BM25
        // (`Tantivy`), le filtre est composé DANS le `@@@` par
        // [`build_array_filter_queries`].
        if let Some(v) = nonempty(&req.publication) {
            if let Some(clause) = publication_clause(alias, &v) {
                clauses.push(clause);
            }
        }
    }
    if let Some(d) = &req.date_from {
        add_clause(
            &mut clauses,
            params,
            next_idx,
            &format!("{alias}.date_lecture >= $?::text::date"),
            Box::new(d.clone()),
        );
    }
    if let Some(d) = &req.date_to {
        add_clause(
            &mut clauses,
            params,
            next_idx,
            &format!("{alias}.date_lecture <= $?::text::date"),
            Box::new(d.clone()),
        );
    }
    // Colonnes référentielles, sur `decisions` uniquement.
    let mut ref_clauses: Vec<String> = Vec::new();
    let ref_alias = match table {
        FilterTable::Decisions => "d",
        FilterTable::Chunks => "fd",
    };
    if let Some(v) = present(&req.solution) {
        add_clause(
            &mut ref_clauses,
            params,
            next_idx,
            &format!("{ref_alias}.solution_uid = ANY($?)"),
            Box::new(solution_uids(v)),
        );
    }
    if let Some(v) = present(&req.legal_domain) {
        add_clause(
            &mut ref_clauses,
            params,
            next_idx,
            &format!("{ref_alias}.legal_domain_uid = ANY($?)"),
            Box::new(legal_domain_uids(v)),
        );
    }
    if let Some(v) = nonempty(&req.jurisdiction_code) {
        add_clause(
            &mut ref_clauses,
            params,
            next_idx,
            &format!("{ref_alias}.jurisdiction_code = ANY($?)"),
            Box::new(v),
        );
    }
    // Seat: an overlap of paths, the GIN serving the SQL leg. The BM25 legs
    // pass it as a `term_set` inside the `@@@`, where the multi-valued fast
    // field answers without touching the table.
    if arrays == ArrayFilters::AsSql {
        for (column, values) in [
            ("seat_paths", &req.seat),
            ("formation_paths", &req.formation),
        ] {
            if let Some(v) = nonempty(values) {
                add_clause(
                    &mut ref_clauses,
                    params,
                    next_idx,
                    &format!("{ref_alias}.{column} && $?::text[]"),
                    Box::new(v),
                );
            }
        }
        if let Some(home) = &req.home {
            add_clause(
                &mut ref_clauses,
                params,
                next_idx,
                &format!("{ref_alias}.seat_paths && $?::text[]"),
                Box::new(crate::jurisdictions::scope_seats(home)),
            );
        }
    }
    if table == FilterTable::Chunks {
        if let Some(clause) = passage_clause(req, "$?") {
            match passage_tags(req) {
                Some(tags) => add_clause(&mut clauses, params, next_idx, &clause, Box::new(tags)),
                None => clauses.push(clause),
            }
        }
    }
    if !ref_clauses.is_empty() {
        match table {
            FilterTable::Decisions => clauses.extend(ref_clauses),
            // The seat GIN is partial on live decisions: without this clause a
            // narrow seat scope reads `decisions` whole.
            FilterTable::Chunks => clauses.push(format!(
                "EXISTS (SELECT 1 FROM decisions fd WHERE fd.id = c.decision_id \
                 AND fd.deleted_at IS NULL AND {})",
                ref_clauses.join(" AND ")
            )),
        }
    }
    if clauses.is_empty() {
        String::new()
    } else {
        format!(" AND {}", clauses.join(" AND "))
    }
}

/// Sort des filtres tableau (`legal_instrument`, `legal_article` composite)
/// dans `build_facet_filter`.
///
/// - Jambes BM25 (`@@@` sur `decisions_bm25`) : `Tantivy` — le term/term_set
///   passe par l'index inversé. Les filtres sont composés dans la requête via
///   [`compose_tantivy_query`].
/// - Jambe ANN (pas de `@@@`) : `AsSql` — `&&` évalué par le prefilter
///   VectorChord sur le heap.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrayFilters {
    AsSql,
    Tantivy,
}

/// `(colonne, valeurs)` des filtres tableau actifs (sémantique `&&` = overlap).
fn array_filter_values(req: &SearchRequest) -> Vec<(&'static str, Vec<String>)> {
    [
        ("legal_instruments", nonempty(&req.legal_instrument)),
        ("legal_article_composite", nonempty(&req.legal_article)),
    ]
    .into_iter()
    .filter_map(|(col, v)| v.map(|values| (col, values)))
    .collect()
}

/// Codes source des valeurs de publication sélectionnées, dédupliqués. Ce sont
/// des constantes du référentiel compilé, jamais de l'entrée utilisateur (la
/// frontière la valide en 422) : inlinées, pas de paramètre.
fn publication_selected_codes(keys: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for key in keys {
        for code in lj_core::publication::publication_codes_of(key) {
            if !out.contains(code) {
                out.push(code);
            }
        }
    }
    out
}

/// Clause SQL de publication : appartenance multiple, l'union des codes des
/// valeurs cochées. `None` si la sélection est vide.
fn publication_clause(alias: &str, keys: &[String]) -> Option<String> {
    let codes = publication_selected_codes(keys);
    if codes.is_empty() {
        return None;
    }
    let list: Vec<String> = codes.iter().map(|c| format!("'{c}'")).collect();
    Some(format!(
        "{alias}.publication_codes && ARRAY[{}]",
        list.join(",")
    ))
}

/// Même filtre en requête tantivy, pour les jambes BM25. `publication_codes` est
/// un champ `pdb.literal` de `decisions_bm25` : termes exacts, pas de
/// lowercasing (`r` != `R`, `C+` intact).
fn publication_tantivy(keys: &[String]) -> Option<String> {
    let terms: Vec<String> = publication_selected_codes(keys)
        .iter()
        .map(|c| format!("paradedb.term('publication_codes', '{c}')"))
        .collect();
    match terms.len() {
        0 => None,
        1 => terms.into_iter().next(),
        _ => Some(format!(
            "paradedb.term_set(terms => ARRAY[{}])",
            terms.join(", ")
        )),
    }
}

/// Requêtes tantivy des filtres tableau, `paradedb.term` (1 valeur) ou
/// `paradedb.term_set` (overlap = ANY), plus le filtre de publication
/// ([`publication_tantivy`]). À AND-er dans le `@@@` via [`compose_tantivy_query`].
pub(crate) fn build_array_filter_queries(
    req: &SearchRequest,
    next_idx: &mut usize,
    params: &mut Params,
) -> Vec<String> {
    let mut out = Vec::new();
    for (col, values) in array_filter_values(req) {
        let terms: Vec<String> = values
            .into_iter()
            .map(|v| {
                params.push(Box::new(v) as Box<dyn ToSql + Sync + Send>);
                let expr = format!("paradedb.term('{col}', ${next_idx}::text)");
                *next_idx += 1;
                expr
            })
            .collect();
        out.push(if terms.len() == 1 {
            terms.into_iter().next().expect("non vide")
        } else {
            format!("paradedb.term_set(terms => ARRAY[{}])", terms.join(", "))
        });
    }
    if let Some(v) = nonempty(&req.seat) {
        out.push(term_any("seat_paths", &v, next_idx, params));
    }
    if let Some(home) = &req.home {
        let seats = crate::jurisdictions::scope_seats(home);
        out.push(term_any("seat_paths", &seats, next_idx, params));
    }
    if let Some(v) = nonempty(&req.formation) {
        out.push(term_any("formation_paths", &v, next_idx, params));
    }
    if let Some(v) = &req.publication {
        if let Some(expr) = publication_tantivy(v) {
            out.push(expr);
        }
    }
    if let Some(kind) = kind(req) {
        out.push(format!("paradedb.term('kind', '{kind}')"));
    }
    out
}

/// `paradedb.term` d'une valeur, `term_set` de plusieurs.
pub(crate) fn term_any(
    field: &str,
    values: &[String],
    next_idx: &mut usize,
    params: &mut Params,
) -> String {
    let terms: Vec<String> = values
        .iter()
        .map(|v| {
            params.push(Box::new(v.clone()) as Box<dyn ToSql + Sync + Send>);
            let expr = format!("paradedb.term('{field}', ${next_idx}::text)");
            *next_idx += 1;
            expr
        })
        .collect();
    if terms.len() == 1 {
        terms.into_iter().next().expect("non vide")
    } else {
        format!("paradedb.term_set(terms => ARRAY[{}])", terms.join(", "))
    }
}

/// The decision's parts a search runs in: every part when it names none, none when
/// it names the conclusions alone.
fn parts(req: &SearchRequest) -> Vec<DecisionPart> {
    match req.search_in.as_deref() {
        Some(asked) if !asked.is_empty() => DecisionPart::OF_A_DECISION
            .into_iter()
            .filter(|p| asked.contains(p))
            .collect(),
        _ => DecisionPart::OF_A_DECISION.to_vec(),
    }
}

/// Whether the search runs in the conclusions.
pub(crate) fn conclusions(req: &SearchRequest) -> bool {
    req.search_in
        .as_deref()
        .is_some_and(|asked| asked.contains(&DecisionPart::Conclusions))
}

/// Whether the search runs in the conclusions alone.
pub(crate) fn conclusions_alone(req: &SearchRequest) -> bool {
    parts(req).is_empty()
}

/// Whether the search runs in every part of a decision.
pub(crate) fn every_part(req: &SearchRequest) -> bool {
    parts(req).len() == DecisionPart::OF_A_DECISION.len()
}

/// The one kind of document a search holds to, none when it runs in both.
fn kind(req: &SearchRequest) -> Option<&'static str> {
    match (conclusions_alone(req), conclusions(req)) {
        (false, false) => Some(DocumentKind::Decision.as_str()),
        (true, _) => Some(DocumentKind::Conclusions.as_str()),
        (false, true) => None,
    }
}

/// The lexical question over what the search runs in, `q` the placeholder of the
/// parsed query. The judgment alone is `full_text` where no annexes start and
/// `text_before_annexes` where they do; with the annexes it is `full_text` whole.
/// Conclusions are searched whole, beside the decisions' parts asked. `forms`, the
/// placeholder of an Arabic query's other forms, is matched in each field beside it.
pub(crate) fn parts_query(req: &SearchRequest, q: &str, forms: Option<&str>) -> String {
    let field = |name: &str| {
        let parsed = format!("paradedb.parse_with_field('{name}', {q})");
        match forms {
            None => parsed,
            Some(forms) => format!(
                "paradedb.boolean(should => ARRAY[{parsed}, paradedb.match('{name}', {forms})])"
            ),
        }
    };
    // A text scores on its best part: summed, a matching headnote put its ruling above every judgment without one.
    let alternatives = |parts: &[String]| match parts {
        [one] => one.clone(),
        _ => format!(
            "paradedb.disjunction_max(disjuncts => ARRAY[{}])",
            parts.join(", ")
        ),
    };
    let whole = || alternatives(&[field("full_text"), field("official_summary")]);
    let parts = parts(req);
    if parts.is_empty() || (conclusions(req) && every_part(req)) {
        return whole();
    }
    let mut should = Vec::new();
    match (
        parts.contains(&DecisionPart::Judgment),
        parts.contains(&DecisionPart::Annexes),
    ) {
        (true, true) => should.push(field("full_text")),
        (true, false) => {
            should.push(format!(
                "paradedb.boolean(must => ARRAY[{}], must_not => ARRAY[paradedb.exists('annex_start')])",
                field("full_text")
            ));
            should.push(field("text_before_annexes"));
        }
        (false, true) => should.push(field("annexes")),
        (false, false) => {}
    }
    if parts.contains(&DecisionPart::Headnote) {
        should.push(field("official_summary"));
    }
    let decision = alternatives(&should);
    if !conclusions(req) {
        return decision;
    }
    let of_kind = |kind: &str, expr: String| {
        format!("paradedb.boolean(must => ARRAY[{expr}, paradedb.term('kind', '{kind}')])")
    };
    format!(
        "paradedb.boolean(should => ARRAY[{}, {}])",
        of_kind(DocumentKind::Decision.as_str(), decision),
        of_kind(DocumentKind::Conclusions.as_str(), whole())
    )
}

/// The passage tags a semantic leg keeps when the search leaves a part of the
/// decision out: `text` for the judgment, `annexes`, and `headnote`, which the base
/// keeps on the passages of a decision carrying one.
pub(crate) fn passage_tags(req: &SearchRequest) -> Option<Vec<String>> {
    let parts = parts(req);
    if parts.is_empty()
        || (parts.contains(&DecisionPart::Judgment) && parts.contains(&DecisionPart::Annexes))
    {
        return None;
    }
    Some(
        parts
            .iter()
            .map(|part| match part {
                DecisionPart::Headnote => passage_zones::HEADNOTE,
                DecisionPart::Judgment => passage_zones::TEXT,
                DecisionPart::Annexes => passage_zones::ANNEXES,
                DecisionPart::Conclusions => unreachable!("not a part of a decision"),
            })
            .map(str::to_string)
            .collect(),
    )
}

/// The passage tags a semantic leg keeps, `tags` the placeholder of [`passage_tags`]:
/// a conclusions' passages are kept whole.
pub(crate) fn passage_zones_clause(req: &SearchRequest, tags: &str) -> Option<String> {
    passage_tags(req)?;
    let zones = format!("c.zones && {tags}::text[]");
    Some(if conclusions(req) {
        format!(
            "(c.kind = '{}' OR {zones})",
            DocumentKind::Conclusions.as_str()
        )
    } else {
        zones
    })
}

/// The passages a semantic leg keeps: their kind, and their tags as
/// [`passage_zones_clause`] has them.
pub(crate) fn passage_clause(req: &SearchRequest, tags: &str) -> Option<String> {
    let kind = kind(req).map(|kind| format!("c.kind = '{kind}'"));
    match (kind, passage_zones_clause(req, tags)) {
        (Some(kind), Some(zones)) => Some(format!("{kind} AND {zones}")),
        (kind, zones) => kind.or(zones),
    }
}

/// Compose l'expression `@@@` d'une jambe BM25 : la requête primaire seule,
/// ou `paradedb.boolean(must => …)` avec les filtres tableau in-index.
pub(crate) fn compose_tantivy_query(primary: &str, filters: Vec<String>) -> String {
    let must_not = lj_store::held::bm25()
        .map(|held| format!(", must_not => ARRAY[{held}]"))
        .unwrap_or_default();
    if filters.is_empty() && must_not.is_empty() {
        primary.to_string()
    } else {
        let must: Vec<&str> = std::iter::once(primary)
            .chain(filters.iter().map(String::as_str))
            .collect();
        format!(
            "paradedb.boolean(must => ARRAY[{}]{must_not})",
            must.join(", ")
        )
    }
}

pub(crate) fn nonempty(v: &Option<Vec<String>>) -> Option<Vec<String>> {
    let filtered: Vec<String> = v
        .as_ref()
        .map(|x| x.iter().filter(|s| !s.is_empty()).cloned().collect())
        .unwrap_or_default();
    if filtered.is_empty() {
        None
    } else {
        Some(filtered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domaine_root_expands_to_leaves() {
        let uids = legal_domain_uids(&[Domain::Civil]);
        assert!(uids.contains(&"legal_domain:CIVIL".to_string()));
        assert!(uids.contains(&"legal_domain:CIVIL_DROIT_LOCATIF".to_string()));
        assert_eq!(uids.len(), 17);
        assert!(uids.iter().all(|u| u.starts_with("legal_domain:CIVIL")));
        assert_eq!(
            legal_domain_uids(&[Domain::Criminel]),
            vec!["legal_domain:CRIMINEL".to_string()]
        );
        assert_eq!(legal_domain_uids(&[Domain::Europeen]).len(), 6);
        assert_eq!(
            legal_domain_uids(&[Domain::SocialDroitTravail]),
            vec!["legal_domain:SOCIAL_DROIT_TRAVAIL".to_string()]
        );
    }

    #[test]
    fn empty_filter_arrays_are_no_filter_at_all() {
        let req: SearchRequest = serde_json::from_value(serde_json::json!({
            "query": "x",
            "jurisdictionType": [],
            "solution": [],
            "formation": [],
            "legalDomain": [],
            "publication": [],
            "jurisdictionCode": [],
        }))
        .unwrap();
        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let frag = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Decisions,
        );
        assert!(frag.is_empty(), "{frag}");
        assert!(params.is_empty());
    }

    /// The seat filters by an overlap of paths: the BM25 legs pass it inside
    /// the `@@@`, the ANN leg through the array, never both.
    #[test]
    fn seat_filter_recouvre_les_chemins_selon_la_jambe() {
        let req: SearchRequest = serde_json::from_value(serde_json::json!({
            "query": "x",
            "seat": ["CC.SOCIALE", "CA.PARIS.C1"],
        }))
        .unwrap();

        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let bm25 = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::Tantivy,
            FilterTable::Decisions,
        );
        assert_eq!(bm25, "", "le chemin part dans le `@@@`, pas en SQL");
        let index_query = build_array_filter_queries(&req, &mut idx, &mut params);
        assert_eq!(index_query.len(), 2);
        assert!(
            index_query[0].contains("paradedb.term_set"),
            "{index_query:?}"
        );
        assert!(
            index_query[0].contains("paradedb.term('seat_paths', $1::text)"),
            "{index_query:?}"
        );
        assert_eq!(params.len(), 2);

        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let ann = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Chunks,
        );
        assert!(ann.contains("fd.seat_paths && $1::text[]"), "{ann}");
        assert!(ann.contains("EXISTS (SELECT 1 FROM decisions fd"), "{ann}");
        assert_eq!(params.len(), 1);
    }

    /// The jurisdiction holds the search apart from `seat`: a court ticked under
    /// `fr` narrows within the scope and never widens it to the scope's roots.
    #[test]
    fn home_is_its_own_clause_beside_seat() {
        let req: SearchRequest = serde_json::from_value(serde_json::json!({
            "query": "x",
            "seat": ["FR.CA.PARIS"],
            "home": "fr",
        }))
        .unwrap();

        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let index_query = build_array_filter_queries(&req, &mut idx, &mut params);
        assert_eq!(index_query.len(), 3, "{index_query:?}");
        assert!(index_query[0].contains("$1::text"), "{index_query:?}");
        assert!(!index_query[1].contains("$1::text"), "{index_query:?}");

        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let sql = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Decisions,
        );
        assert!(
            sql.contains("seat_paths && $1::text[]") && sql.contains("seat_paths && $2::text[]"),
            "{sql}"
        );
        assert!(sql.contains(" AND "), "{sql}");
    }

    /// Appartenance multiple : la sélection est l'union des codes cochés, sans
    /// exclusion d'un palier par un autre.
    #[test]
    fn publication_filter_routes_by_leg_on_source_codes() {
        let req: SearchRequest = serde_json::from_value(serde_json::json!({
            "query": "x",
            "publication": ["PUBLIE_RAPPORT", "LETTRE_CHAMBRE"],
        }))
        .unwrap();
        // Jambes BM25 : composé DANS le `@@@` (index inversé), absent du fragment SQL.
        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let frag = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::Tantivy,
            FilterTable::Decisions,
        );
        assert!(!frag.contains("publication_codes"));
        let queries = build_array_filter_queries(&req, &mut idx, &mut params);
        assert_eq!(queries.len(), 2);
        assert_eq!(
            queries[0],
            "paradedb.term_set(terms => ARRAY[paradedb.term('publication_codes', 'r'), \
             paradedb.term('publication_codes', 'l')])"
        );
        assert!(params.is_empty());

        // Jambe ANN : clause SQL directe sur la colonne dénormalisée du chunk,
        // aucun `EXISTS` vers `decisions`.
        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let frag = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Chunks,
        );
        assert!(frag.contains("c.publication_codes && ARRAY['r','l']"));
        assert!(!frag.contains("EXISTS"));
        assert!(params.is_empty());
    }

    #[test]
    fn chunk_filter_reaches_uid_columns_via_exists() {
        let req: SearchRequest = serde_json::from_value(serde_json::json!({
            "query": "x",
            "solution": ["DISMISSED"],
            "publication": ["PUBLIE_BULLETIN"],
            "jurisdictionCode": ["tj76351"],
        }))
        .unwrap();
        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let frag = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Chunks,
        );
        assert!(frag.contains("EXISTS (SELECT 1 FROM decisions fd WHERE fd.id = c.decision_id"));
        assert!(frag.contains("fd.solution_uid = ANY($1)"));
        assert!(frag.contains("fd.jurisdiction_code = ANY($2)"));
        // La publication ne passe plus par l'`EXISTS` : `publication_codes` est
        // dénormalisée sur le chunk.
        assert!(frag.contains("c.publication_codes && ARRAY['b']"));
        assert_eq!(params.len(), 2);

        // Même requête côté decisions : clauses directes sur `d`.
        let mut params: Params = Vec::new();
        let mut idx = 1usize;
        let frag = build_facet_filter(
            &req,
            &mut idx,
            &mut params,
            ArrayFilters::Tantivy,
            FilterTable::Decisions,
        );
        assert!(!frag.contains("EXISTS"));
        assert!(frag.contains("d.solution_uid = ANY($1)"));
    }

    fn in_parts(parts: serde_json::Value) -> SearchRequest {
        serde_json::from_value(serde_json::json!({ "query": "x", "searchIn": parts })).unwrap()
    }

    /// Each part is its own field: the judgment alone keeps the texts without
    /// annexes whole and cuts the others at their boundary, the headnote is the
    /// court's words.
    #[test]
    fn each_part_is_searched_in_its_own_field() {
        let f = |name: &str| format!("paradedb.parse_with_field('{name}', $1)");
        let judgment = format!(
            "paradedb.boolean(must => ARRAY[{}], must_not => ARRAY[paradedb.exists('annex_start')]), {}",
            f("full_text"),
            f("text_before_annexes")
        );
        let any =
            |fields: &[&str]| format!("paradedb.boolean(should => ARRAY[{}])", fields.join(", "));
        let best = |fields: &[&str]| {
            format!(
                "paradedb.disjunction_max(disjuncts => ARRAY[{}])",
                fields.join(", ")
            )
        };
        let every = best(&[&f("full_text"), &f("official_summary")]);
        for (parts, expected) in [
            (serde_json::Value::Null, every.clone()),
            (serde_json::json!([]), every.clone()),
            (
                serde_json::json!(["annexes", "headnote", "judgment"]),
                every.clone(),
            ),
            (serde_json::json!(["headnote"]), f("official_summary")),
            (serde_json::json!(["judgment"]), best(&[&judgment])),
            (serde_json::json!(["annexes"]), f("annexes")),
            (serde_json::json!(["judgment", "annexes"]), f("full_text")),
            (
                serde_json::json!(["headnote", "judgment"]),
                best(&[&judgment, &f("official_summary")]),
            ),
            (
                serde_json::json!(["headnote", "annexes"]),
                best(&[&f("annexes"), &f("official_summary")]),
            ),
            (serde_json::json!(["conclusions"]), every.clone()),
            (
                serde_json::json!(["conclusions", "annexes", "headnote", "judgment"]),
                every.clone(),
            ),
            (
                serde_json::json!(["judgment", "conclusions"]),
                any(&[
                    &format!(
                        "paradedb.boolean(must => ARRAY[{}, paradedb.term('kind', 'decision')])",
                        best(&[&judgment])
                    ),
                    &format!(
                        "paradedb.boolean(must => ARRAY[{every}, paradedb.term('kind', 'conclusions')])"
                    ),
                ]),
            ),
        ] {
            assert_eq!(
                parts_query(&in_parts(parts.clone()), "$1", None),
                expected,
                "{parts}"
            );
        }
    }

    /// A passage holds a part by its tag: asking both the judgment and the
    /// annexes keeps them all.
    #[test]
    fn the_passages_kept_hold_a_part_asked() {
        for (parts, expected) in [
            (serde_json::Value::Null, None),
            (serde_json::json!(["judgment", "annexes"]), None),
            (serde_json::json!(["headnote"]), Some(vec!["headnote"])),
            (serde_json::json!(["judgment"]), Some(vec!["text"])),
            (
                serde_json::json!(["headnote", "judgment"]),
                Some(vec!["headnote", "text"]),
            ),
            (serde_json::json!(["annexes"]), Some(vec!["annexes"])),
            (
                serde_json::json!(["annexes", "headnote"]),
                Some(vec!["headnote", "annexes"]),
            ),
        ] {
            assert_eq!(
                passage_tags(&in_parts(parts.clone())),
                expected.map(|tags| tags.into_iter().map(str::to_string).collect()),
                "{parts}"
            );
        }
        let mut params: Params = Vec::new();
        let frag = build_facet_filter(
            &in_parts(serde_json::json!(["annexes"])),
            &mut 1,
            &mut params,
            ArrayFilters::AsSql,
            FilterTable::Chunks,
        );
        assert_eq!(frag, " AND c.kind = 'decision' AND c.zones && $1::text[]");
        assert_eq!(params.len(), 1);
    }

    /// A search holds to decisions unless it asks the conclusions, to them alone
    /// when it asks no part of a decision, and to neither kind when it asks both;
    /// the conclusions' passages are kept whole beside the parts asked.
    #[test]
    fn conclusions_are_searched_when_asked() {
        let kind = |parts: serde_json::Value| {
            build_array_filter_queries(&in_parts(parts), &mut 1, &mut Vec::new())
        };
        let term = |kind: &str| vec![format!("paradedb.term('kind', '{kind}')")];
        assert_eq!(kind(serde_json::Value::Null), term("decision"));
        assert_eq!(kind(serde_json::json!(["judgment"])), term("decision"));
        assert_eq!(
            kind(serde_json::json!(["conclusions"])),
            term("conclusions")
        );
        assert!(kind(serde_json::json!(["judgment", "conclusions"])).is_empty());

        let chunks = |parts: serde_json::Value| {
            build_facet_filter(
                &in_parts(parts),
                &mut 1,
                &mut Vec::new(),
                ArrayFilters::AsSql,
                FilterTable::Chunks,
            )
        };
        assert_eq!(chunks(serde_json::Value::Null), " AND c.kind = 'decision'");
        assert_eq!(
            chunks(serde_json::json!(["conclusions"])),
            " AND c.kind = 'conclusions'"
        );
        assert_eq!(
            chunks(serde_json::json!(["judgment", "annexes", "conclusions"])),
            ""
        );
        assert_eq!(
            chunks(serde_json::json!(["annexes", "conclusions"])),
            " AND (c.kind = 'conclusions' OR c.zones && $1::text[])"
        );
    }
}
