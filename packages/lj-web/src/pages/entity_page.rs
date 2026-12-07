//! Page `/entity/{juris}/{ns}/{id}` (entity page). Registry identity
//! (`entity`/`entity_denomination`) and litigation aggregates from the actors
//! linked to it. Header and aggregates blocking in SSR (SEO in the initial
//! document), the list of citing decisions streamed (`PartiallyBlocked`),
//! paginated by `?page=`.
//!
//! Le rendu s'adapte au namespace (`siren` entreprise, `rna` association,
//! `cnb`/`oacc` avocat) : libellé de catégorie et forme lisible de l'uid registre.

use leptos::either::{Either, EitherOf3};
use leptos::prelude::*;
use leptos_meta::{Meta, Title};
use leptos_router::components::A;
use leptos_router::hooks::{use_params_map, use_query_map};
use lj_dtos::{
    EntityDecisionHitDto, EntityDecisionsResponse, EntityHeaderDto, EntityKeyCountDto,
    EntityPageResponse, EntityRegistreResponse, EntityStatsDto, EntityYearCountDto,
    RegistreEntrepriseDto,
};
use serde::{Deserialize, Serialize};

use crate::api::{ApiClient, Failure};
use crate::components::own_page_description;
use crate::components::search::{CardView, ResultCard};
use crate::helpers::{format_iso_date, group_thousands, split_entity_uid};
use crate::i18n::{DirectoryUi, EntityUi};
use crate::pages::decision_page::data::{sendable, PageError};

/// Décisions citantes par page (offset-based).
const PAGE_SIZE: i64 = lj_vocab::ENTITY_DECISIONS_PAGE_SIZE;

fn client() -> ApiClient {
    ApiClient::from_context()
}

// ── Chargement ───────────────────────────────────────────────────────────────

/// Liste paginée résolue : réponse ou erreur repliée (jamais de rejet, parité
/// `CitingResult` de la page /texte).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityDecisionsResult {
    pub response: Option<EntityDecisionsResponse>,
    pub error: Option<crate::api::Failure>,
}

/// Fiche (identité + agrégats), bloquante SSR pour le SEO. Uid inconnu ⇒ 404.
pub async fn fetch_entity(ns: String, id: String) -> Result<EntityPageResponse, PageError> {
    if ns.trim().is_empty() || id.trim().is_empty() {
        return Err(PageError {
            status: 400,
            failure: Failure::InvalidEntity,
        });
    }
    let data = client().fetch_entity(&ns, &id).await?;
    Ok(data)
}

/// Volet registre (non bloquant, streamé). `None` = namespace sans volet ou
/// amont indisponible : la section ne se rend pas, jamais d'erreur.
pub async fn fetch_entity_registre(ns: String, id: String) -> Option<EntityRegistreResponse> {
    if !matches!(ns.as_str(), "siren" | "rna") {
        return None;
    }
    #[cfg(feature = "ssr")]
    {
        let parts = use_context::<axum::http::request::Parts>()?;
        client().fetch_entity_registre(&ns, &id, &parts).await.ok()
    }
    #[cfg(not(feature = "ssr"))]
    client().fetch_entity_registre(&ns, &id).await.ok()
}

/// Décisions citantes (non bloquant, streamé). Erreur repliée en `error`.
pub async fn fetch_entity_decisions(ns: String, id: String, page: i64) -> EntityDecisionsResult {
    match client()
        .fetch_entity_decisions(&ns, &id, page, PAGE_SIZE)
        .await
    {
        Ok(response) => EntityDecisionsResult {
            response: Some(response),
            error: None,
        },
        Err(err) => EntityDecisionsResult {
            response: None,
            error: Some(err.failure),
        },
    }
}

/// Segments `ns`/`id` de la route `/entity/:juris/:ns/:id`.
fn entity_params() -> (Signal<String>, Signal<String>) {
    let params = use_params_map();
    let ns = Signal::derive(move || params.read().get("ns").unwrap_or_default());
    let id = Signal::derive(move || params.read().get("id").unwrap_or_default());
    (ns, id)
}

/// Page courante depuis `?page=` (1 par défaut ; valeurs `< 1` ramenées à 1).
fn page_param() -> Signal<i64> {
    let query = use_query_map();
    Signal::derive(move || {
        query
            .read()
            .get("page")
            .and_then(|p| p.parse::<i64>().ok())
            .filter(|&p| p >= 1)
            .unwrap_or(1)
    })
}

#[component]
pub fn EntityPage() -> impl IntoView {
    own_page_description();

    let (ns, id) = entity_params();
    let page = page_param();

    let entity = Resource::new_blocking(
        move || (ns.get(), id.get()),
        |(ns, id)| sendable(fetch_entity(ns, id)),
    );
    let decisions = Resource::new(
        move || (ns.get(), id.get(), page.get()),
        |(ns, id, page)| sendable(fetch_entity_decisions(ns, id, page)),
    );
    let registre = Resource::new(
        move || (ns.get(), id.get()),
        |(ns, id)| sendable(fetch_entity_registre(ns, id)),
    );

    view! {
        <Suspense fallback=EntitySkeleton>
            {move || Suspend::new(async move {
                match entity.await {
                    Ok(data) => {
                        set_cache_control(200, &ns.get_untracked(), &id.get_untracked());
                        Either::Left(
                            view! {
                                <EntityLoaded
                                    data=data
                                    decisions=decisions
                                    registre=registre
                                    page=page
                                />
                            },
                        )
                    }
                    Err(err) => {
                        set_cache_control(err.status, &ns.get_untracked(), &id.get_untracked());
                        Either::Right(view! { <EntityError err=err /> })
                    }
                }
            })}
        </Suspense>
    }
}

/// `Cache-Control` of the document: 7 days at the edge for a 200, 5 minutes for a
/// 4xx, none for a 5xx or a render without the identity, the edge serving one copy to all.
#[cfg(feature = "ssr")]
fn set_cache_control(status: u16, ns: &str, id: &str) {
    use axum::http::{header::CACHE_CONTROL, HeaderValue, StatusCode};
    let withheld = use_context::<axum::http::request::Parts>()
        .is_some_and(|parts| client().entity_registre_withheld(ns, id, &parts));
    let value = match status {
        200 if !withheld => "public, max-age=0, s-maxage=604800, stale-while-revalidate=86400",
        404 | 400 | 422 => "public, max-age=0, s-maxage=300",
        _ => "no-store",
    };
    if let Some(resp) = use_context::<leptos_axum::ResponseOptions>() {
        if status != 200 {
            if let Ok(code) = StatusCode::from_u16(status) {
                resp.set_status(code);
            }
        }
        if let Ok(hv) = HeaderValue::from_str(value) {
            resp.insert_header(CACHE_CONTROL, hv);
        }
    }
}

#[cfg(not(feature = "ssr"))]
fn set_cache_control(_status: u16, _ns: &str, _id: &str) {}

#[component]
fn EntityError(err: PageError) -> impl IntoView {
    if err.status == 404 {
        crate::pages::not_found::signaler_lien_mort();
    }
    let all = crate::i18n::use_ui();
    let eyebrow = if err.status == 404 {
        all.shell.not_found
    } else {
        all.shell.error
    };
    view! {
        <Title text=all.entity.not_found_title />
        <Meta name="robots" content="noindex" />
        <div class="mx-auto flex w-full max-w-3xl flex-1 flex-col px-4 py-16 sm:px-6 lg:px-8">
            <p class="text-xs uppercase tracking-[0.2em] text-[var(--color-ink-subtle)]">
                {eyebrow}
            </p>
            <h1 class="mt-2 font-sans text-3xl text-[var(--color-ink)]">{err.failure.text(&crate::i18n::use_ui().shell)}</h1>
        </div>
    }
}

#[component]
fn EntitySkeleton() -> impl IntoView {
    use crate::components::ui::Skeleton;
    view! {
        <div class="mx-auto w-full max-w-4xl flex-1 px-4 py-10 sm:px-6 lg:px-8">
            <div class="flex flex-col gap-4">
                <Skeleton class="h-4 w-24" />
                <Skeleton class="h-10 w-2/3" />
                <Skeleton class="h-4 w-1/3" />
            </div>
            <div class="mt-10 grid grid-cols-3 gap-4">
                {(0..3)
                    .map(|_| view! { <Skeleton class="h-20 w-full rounded-lg" /> })
                    .collect::<Vec<_>>()}
            </div>
            <div class="mt-10 flex flex-col gap-3">
                {(0..5)
                    .map(|_| view! { <Skeleton class="h-16 w-full rounded-md" /> })
                    .collect::<Vec<_>>()}
            </div>
        </div>
    }
}

// ── Page chargée ──────────────────────────────────────────────────────────────

#[component]
fn EntityLoaded(
    data: EntityPageResponse,
    decisions: Resource<EntityDecisionsResult>,
    registre: Resource<Option<EntityRegistreResponse>>,
    page: Signal<i64>,
) -> impl IntoView {
    let EntityPageResponse { header, stats } = data;
    let (ns, local) = split_entity_uid(&header.uid);
    let (ns, local) = (ns.to_string(), local.to_string());
    let base_path = lj_vocab::entity_path(&ns, &local);
    let ui = &crate::i18n::use_ui().entity;

    let category = namespace_label(ui, &ns);
    let title = header.denomination.clone();
    let page_title = format!("{title} - LibreJustice");
    let url = crate::site::web_url(&base_path);
    #[cfg(feature = "hydrate")]
    {
        let document = url.clone();
        Effect::new(move |_| crate::reads::report(lj_dtos::ReadKind::Entity, &document));
    }
    let description = meta_description(ui, &header, &stats, category);
    let jsonld = build_json_ld(&header, &url, category);

    let is_lawyer = matches!(ns.as_str(), "cnb" | "oacc") && header.nature == "physique";
    let denominations = denominations_section(ui, &header);
    let contentieux = contentieux_section(ui, &stats, matches!(ns.as_str(), "cnb" | "oacc"));
    let documents = (ns == "siren").then(|| view! { <DocumentsSection siren=local.clone() /> });

    view! {
        <Title text=page_title />
        <Meta name="description" content=description.clone() />
        <Meta property="og:type" content="profile" />
        <Meta property="og:site_name" content="LibreJustice" />
        <Meta property="og:title" content=title.clone() />
        <Meta property="og:description" content=description.clone() />
        <Meta property="og:url" content=url.clone() />
        <Meta
            property="og:locale"
            content=crate::i18n::use_og_locale()
        />
        <Meta property="og:image" content=crate::seo::og_image() />
        {is_lawyer.then(|| view! { <Meta name="robots" content="noindex" /> })}
        <crate::seo::Canonical href=url />
        <leptos_meta::Script type_="application/ld+json">{jsonld}</leptos_meta::Script>

        <div class="mx-auto w-full max-w-4xl flex-1 px-4 py-10 sm:px-6 lg:px-8">
            <EntityHeader header=header category=category />
            {denominations}
            {contentieux}
            <RegistreSection registre=registre />
            {documents}
            <DecisionsSection decisions=decisions base_path=base_path page=page />
        </div>
    }
}

/// Libellé de catégorie d'un namespace registre.
fn namespace_label(ui: &'static EntityUi, ns: &str) -> &'static str {
    match ns {
        "siren" => ui.company,
        "rna" => ui.association,
        "cnb" => ui.lawyer,
        "oacc" => ui.supreme_lawyer,
        _ => ui.entity,
    }
}

/// Forme lisible de l'uid registre (`SIREN 552 043 002`, `RNA W123456789`…).
/// `None` si le namespace n'a pas de forme d'affichage dédiée.
fn registry_label(ui: &EntityUi, ns: &str, local: &str) -> Option<String> {
    match ns {
        "siren" => Some(format!("SIREN {}", format_siren(local))),
        "rna" => Some(format!("RNA {}", local.to_uppercase())),
        "cnb" => Some(format!("CNB {local}")),
        "oacc" => Some(format!("{} · {local}", ui.supreme_lawyers)),
        _ => None,
    }
}

/// Groupe un SIREN en 3-3-3 (`552 043 002`). Non-conforme (≠ 9 chiffres) ⇒ brut.
fn format_siren(s: &str) -> String {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.len() == 9 {
        format!("{} {} {}", &digits[0..3], &digits[3..6], &digits[6..9])
    } else {
        s.to_string()
    }
}

/// Groups a SIRET as its SIREN 3-3-3 then its NIC (`552 032 534 00703`); a malformed one stays raw.
fn format_siret(s: &str) -> String {
    match s.len() == 14 && s.bytes().all(|b| b.is_ascii_digit()) {
        true => format!("{} {}", format_siren(&s[..9]), &s[9..]),
        false => s.to_string(),
    }
}

fn meta_description(
    ui: &EntityUi,
    header: &EntityHeaderDto,
    stats: &EntityStatsDto,
    category: &str,
) -> String {
    (ui.meta_description)(
        &header.denomination,
        &category.to_lowercase(),
        &(ui.decisions_referenced)(stats.decision_count),
    )
}

/// JSON-LD schema.org : `Person` pour une personne physique, `Organization`
/// sinon. Un seul `@type`.
fn build_json_ld(header: &EntityHeaderDto, url: &str, category: &str) -> String {
    use serde_json::{json, Map, Value};
    let type_ = if header.nature == "physique" {
        "Person"
    } else {
        "Organization"
    };
    let mut node = Map::new();
    node.insert("@context".into(), json!("https://schema.org"));
    node.insert("@type".into(), json!(type_));
    node.insert("name".into(), json!(header.denomination));
    node.insert("url".into(), json!(url));
    node.insert("identifier".into(), json!(header.uid));
    if let Some(sigle) = &header.sigle {
        node.insert("alternateName".into(), json!(sigle));
    }
    node.insert("description".into(), json!(category));
    serde_json::to_string(&Value::Object(node)).unwrap_or_else(|_| "{}".to_string())
}

// ── En-tête ─────────────────────────────────────────────────────────────────

#[component]
fn EntityHeader(header: EntityHeaderDto, category: &'static str) -> impl IntoView {
    let all = crate::i18n::use_ui();
    let ui = &all.entity;
    let (ns, local) = split_entity_uid(&header.uid);
    let registry = registry_label(ui, ns, local);

    let forme_badge = header.forme.clone().map(neutral_badge);
    let registry_badge = registry.map(|r| {
        view! {
            <span class="inline-flex items-center rounded-full border border-[var(--color-rule)] bg-[var(--color-parchment)] px-2.5 py-0.5 font-mono text-xs text-[var(--color-ink-muted)]">
                {r}
            </span>
        }
        .into_any()
    });
    let state_badge = if header.active {
        view! {
            <span class="inline-flex items-center rounded-full border border-[var(--color-accent)] px-2.5 py-0.5 text-xs text-[var(--color-accent)]">
                {ui.active}
            </span>
        }
        .into_any()
    } else {
        view! {
            <span class="inline-flex items-center rounded-full border border-[var(--color-rule)] px-2.5 py-0.5 text-xs text-[var(--color-ink-subtle)]">
                {all.directory.ceased}
            </span>
        }
        .into_any()
    };

    let sigle = header
        .sigle
        .clone()
        .filter(|s| !s.eq_ignore_ascii_case(&header.denomination))
        .map(|s| {
            view! {
                <p class="text-sm text-[var(--color-ink-subtle)]">{(ui.acronym)(&s)}</p>
            }
        });

    view! {
        <header class="flex flex-col gap-3">
            <p class="text-xs uppercase tracking-[0.2em] text-[var(--color-ink-subtle)]">
                {category}
            </p>
            <h1 class="font-sans text-3xl text-[var(--color-ink)] sm:text-4xl">
                {header.denomination.clone()}
            </h1>
            {sigle}
            <div class="mt-1 flex flex-wrap items-center gap-2">
                {forme_badge}
                {registry_badge}
                {state_badge}
            </div>
        </header>
    }
}

fn neutral_badge(text: String) -> AnyView {
    view! {
        <span class="inline-flex items-center rounded-full border border-[var(--color-rule)] bg-[var(--color-parchment)] px-2.5 py-0.5 text-xs text-[var(--color-ink-muted)]">
            {text}
        </span>
    }
    .into_any()
}

// ── Chronologie des dénominations ─────────────────────────────────────────────

/// Timeline des dénominations (plus récente en tête) — rendue seulement à partir
/// de deux dénominations datées (une seule = déjà l'en-tête).
fn denominations_section(ui: &'static EntityUi, header: &EntityHeaderDto) -> Option<AnyView> {
    if header.denominations.len() < 2 {
        return None;
    }
    let rows = header
        .denominations
        .iter()
        .rev()
        .map(|d| {
            let period = denomination_period(ui, d.date_debut.as_deref(), d.date_fin.as_deref());
            let period_view = period.map(|p| {
                view! { <span class="text-xs text-[var(--color-ink-subtle)]">{p}</span> }
            });
            view! {
                <li class="flex flex-col gap-0.5 border-l border-[var(--color-rule)] py-1 pl-4">
                    <span class="text-sm text-[var(--color-ink)]">{d.denomination.clone()}</span>
                    {period_view}
                </li>
            }
        })
        .collect_view();
    Some(
        view! {
            <section aria-label=ui.denominations class="mt-10">
                <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.denominations}</h2>
                <ol class="mt-4 flex flex-col gap-2">{rows}</ol>
            </section>
        }
        .into_any(),
    )
}

fn denomination_period(ui: &EntityUi, debut: Option<&str>, fin: Option<&str>) -> Option<String> {
    let dates = &crate::i18n::use_ui().dates;
    match (debut, fin) {
        (Some(d), Some(f)) => Some(format!(
            "{} – {}",
            format_iso_date(dates, Some(d)),
            format_iso_date(dates, Some(f))
        )),
        (Some(d), None) => Some((ui.since)(&format_iso_date(dates, Some(d)))),
        (None, Some(f)) => Some((ui.until)(&format_iso_date(dates, Some(f)))),
        (None, None) => None,
    }
}

// ── Contentieux (agrégats) ────────────────────────────────────────────────────

fn contentieux_section(ui: &'static EntityUi, stats: &EntityStatsDto, is_avocat: bool) -> AnyView {
    let (applicant_label, defendant_label) = if is_avocat {
        (ui.for_applicant, ui.for_defendant)
    } else {
        (ui.as_applicant, ui.as_defendant)
    };
    let tiles = view! {
        <div class="grid grid-cols-3 gap-4">
            {stat_tile(ui.decisions, stats.decision_count)}
            {stat_tile(applicant_label, stats.as_applicant)}
            {stat_tile(defendant_label, stats.as_defendant)}
        </div>
    };

    if stats.decision_count == 0 {
        return view! {
            <section aria-label=ui.litigation class="mt-10">
                <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.litigation}</h2>
                {tiles}
                <p class="mt-4 text-sm text-[var(--color-ink-subtle)]">{ui.no_decision}</p>
            </section>
        }
        .into_any();
    }

    let by_jurisdiction = jurisdiction_block(ui, &stats.by_jurisdiction);
    let by_year = year_block(ui, &stats.by_year);

    view! {
        <section aria-label=ui.litigation class="mt-10">
            <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.litigation}</h2>
            {tiles}
            <div class="mt-6 grid grid-cols-1 gap-8 md:grid-cols-2">
                {by_jurisdiction}
                {by_year}
            </div>
        </section>
    }
    .into_any()
}

fn stat_tile(label: &'static str, value: i64) -> AnyView {
    let numbers = &crate::i18n::use_ui().numbers;
    view! {
        <div class="rounded-lg border border-[var(--color-rule)] bg-[var(--color-vellum)]/40 p-4">
            <p class="font-sans text-2xl text-[var(--color-ink)] tabular-nums">
                {group_thousands(numbers, value)}
            </p>
            <p class="mt-1 text-xs uppercase tracking-[0.14em] text-[var(--color-ink-subtle)]">
                {label}
            </p>
        </div>
    }
    .into_any()
}

/// Répartition par juridiction (barres CSS horizontales, décroissant).
/// Libellés abrégés (« CA Agen », « TJ Lille ») — le complet reste en tooltip.
fn jurisdiction_block(ui: &EntityUi, items: &[EntityKeyCountDto]) -> Option<AnyView> {
    if items.is_empty() {
        return None;
    }
    let max = items.iter().map(|i| i.count).max().unwrap_or(1).max(1);
    let rows = items
        .iter()
        .map(|i| bar_row(&abbreviate_jurisdiction(&i.label), &i.label, i.count, max))
        .collect_view();
    Some(sub_block(ui.by_jurisdiction, rows))
}

/// Abréviation conventionnelle d'un libellé de juridiction : famille en sigle
/// (« Cour d'appel d'Agen » → « CA Agen »), hautes juridictions en forme
/// courte usuelle. Libellé inconnu ⇒ inchangé.
fn abbreviate_jurisdiction(label: &str) -> String {
    const EXACT: &[(&str, &str)] = &[
        ("Cour de cassation", "Cass."),
        ("Conseil d'État", "CE"),
        ("Conseil constitutionnel", "Cons. const."),
        ("Cour de justice de l'Union européenne", "CJUE"),
        ("Cour européenne des droits de l'homme", "CEDH"),
        ("Cour nationale du droit d'asile", "CNDA"),
        ("Tribunal des conflits", "T. confl."),
        (
            "Commission nationale de l'informatique et des libertés",
            "CNIL",
        ),
        ("Défenseur des droits", "DDD"),
        ("Autorité de la concurrence", "Aut. conc."),
        ("Conseil de la concurrence", "Cons. conc."),
        ("Autorité des marchés financiers", "AMF"),
        ("Commission d'accès aux documents administratifs", "CADA"),
        ("Cour des comptes", "C. comptes"),
        ("Cour d'appel financière", "CAF"),
        ("Cour de discipline budgétaire et financière", "CDBF"),
        ("Autorité de régulation de la communication audiovisuelle et numérique", "Arcom"),
        ("Conseil supérieur de l'audiovisuel", "CSA"),
        ("Commission de régulation de l'énergie", "CRE"),
        ("Autorité de régulation des communications électroniques, des postes et de la distribution de la presse", "ARCEP"),
        ("Autorité de régulation des télécommunications", "ART"),
        ("Autorité de régulation des transports", "ART"),
        ("Autorité de régulation des activités ferroviaires et routières", "ARAFER"),
        ("Autorité de régulation des activités ferroviaires", "ARAF"),
        ("Autorité de contrôle prudentiel et de résolution", "ACPR"),
        ("Autorité de contrôle prudentiel", "ACP"),
        ("Autorité de contrôle des assurances et des mutuelles", "ACAM"),
        ("Autorité nationale des jeux", "ANJ"),
        ("Autorité de régulation des jeux en ligne", "ARJEL"),
        ("Conseil national de l'enseignement supérieur et de la recherche", "CNESER"),
        ("Conseil supérieur de l'éducation", "CSE"),
        ("Comité européen des droits sociaux", "CEDS"),
    ];
    if let Some((_, court)) = EXACT.iter().find(|(full, _)| *full == label) {
        return (*court).to_string();
    }
    if let Some(instrument) = label.strip_prefix("Commission européenne, ") {
        return format!("Comm. UE, {instrument}");
    }
    const FAMILLES: &[(&str, &str)] = &[
        ("Cour administrative d'appel ", "CAA"),
        ("Cour d'appel ", "CA"),
        ("Tribunal judiciaire ", "TJ"),
        ("Tribunal administratif ", "TA"),
        ("Tribunal de commerce ", "T. com."),
        ("Tribunal des activités économiques ", "TAE"),
        ("Chambre régionale des comptes ", "CRC"),
        ("Chambre territoriale des comptes ", "CTC"),
    ];
    for (famille, sigle) in FAMILLES {
        if let Some(rest) = label.strip_prefix(famille) {
            // Le connecteur saute, sauf article contracté qui se déplie
            // (« du Havre » → « Le Havre », « des Sables… » → « Les Sables… »).
            let ville = if let Some(v) = rest.strip_prefix("de ") {
                v.to_string()
            } else if let Some(v) = rest.strip_prefix("d'") {
                v.to_string()
            } else if let Some(v) = rest.strip_prefix("du ") {
                format!("Le {v}")
            } else if let Some(v) = rest.strip_prefix("des ") {
                format!("Les {v}")
            } else {
                rest.to_string()
            };
            return format!("{sigle} {ville}");
        }
    }
    label.to_string()
}

/// Répartition par année (barres CSS, ordre chronologique).
fn year_block(ui: &EntityUi, items: &[EntityYearCountDto]) -> Option<AnyView> {
    if items.is_empty() {
        return None;
    }
    let max = items.iter().map(|i| i.count).max().unwrap_or(1).max(1);
    let rows = items
        .iter()
        .map(|i| {
            let year = i.year.to_string();
            bar_row(&year, &year, i.count, max)
        })
        .collect_view();
    Some(sub_block(ui.by_year, rows))
}

fn sub_block(title: &'static str, rows: impl IntoView + 'static) -> AnyView {
    view! {
        <div class="flex min-w-0 flex-col gap-2">
            <h3 class="text-xs uppercase tracking-[0.16em] text-[var(--color-ink-subtle)]">
                {title}
            </h3>
            <ul class="flex flex-col gap-1.5">{rows}</ul>
        </div>
    }
    .into_any()
}

/// Une barre : libellé (complet en tooltip), jauge proportionnelle, compteur.
fn bar_row(label: &str, full: &str, count: i64, max: i64) -> AnyView {
    let numbers = &crate::i18n::use_ui().numbers;
    let pct = ((count as f64 / max as f64) * 100.0).round().max(3.0);
    view! {
        <li class="flex items-center gap-3">
            <span
                class="w-36 shrink-0 truncate text-sm text-[var(--color-ink-muted)]"
                title=full.to_string()
            >
                {label.to_string()}
            </span>
            <span class="relative h-2 min-w-0 flex-1 overflow-hidden rounded-full bg-[var(--color-rule)]/40">
                <span
                    class="absolute inset-y-0 left-0 rounded-full bg-[var(--color-accent)]"
                    style=format!("width:{pct}%")
                />
            </span>
            <span class="w-10 shrink-0 text-right text-xs tabular-nums text-[var(--color-ink-subtle)]">
                {group_thousands(numbers, count)}
            </span>
        </li>
    }
    .into_any()
}

// ── Registre et annonces ────────────────────────────────────────────────────

/// Volet streamé : l'identité registre (recherche-entreprises) et les annonces
/// de l'entité, tous fonds confondus. Rien à afficher (namespace sans volet,
/// amont indisponible) → la section n'existe pas dans le flux.
#[component]
fn RegistreSection(registre: Resource<Option<EntityRegistreResponse>>) -> impl IntoView {
    let ui = &crate::i18n::use_ui().entity;
    view! {
        <Suspense fallback=|| ()>
            {move || Suspend::new(async move { registre.await.and_then(|data| registre_view(ui, data)) })}
        </Suspense>
    }
}

fn registre_view(ui: &'static EntityUi, data: EntityRegistreResponse) -> Option<AnyView> {
    if data.entreprise.is_none() && data.journals.is_empty() && data.liens.is_empty() {
        return None;
    }
    let entreprise = data.entreprise.map(|e| entreprise_block(ui, e));
    let liens = liens_block(data.liens);
    // Une seule section « Annonces », toutes origines fusionnées : nos lignes par
    // rôle d'arête et le live DILA par fond, projetés dans le même `JournalHit`.
    let journals = journals_section(ui, data.journals);
    let registre = (entreprise.is_some() || liens.is_some()).then(|| {
        view! {
            <section aria-label=ui.registry class="mt-10">
                <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.registry}</h2>
                {entreprise}
                {liens}
            </section>
        }
    });
    Some(view! { {registre} {journals} }.into_any())
}

/// Identité enrichie + dirigeants + finances (entreprises `siren:`).
fn entreprise_block(ui: &'static EntityUi, e: RegistreEntrepriseDto) -> AnyView {
    let numbers = &crate::i18n::use_ui().numbers;
    let dates = &crate::i18n::use_ui().dates;
    let mut identity: Vec<(&'static str, String)> = Vec::new();
    if let Some(adresse) = e.siege_adresse {
        identity.push((ui.head_office, adresse));
    }
    if let Some(siret) = e.siege_siret {
        identity.push((ui.head_office_siret, format_siret(&siret)));
    }
    if !e.tva.is_empty() {
        identity.push((ui.vat, e.tva.join(", ")));
    }
    if let Some(total) = e.etablissements {
        identity.push((
            ui.establishments,
            (ui.establishments_count)(total, e.etablissements_ouverts),
        ));
    }
    if let Some(naf) = e.activite_naf {
        identity.push((ui.activity, naf));
    }
    if let Some(date) = e.date_creation {
        identity.push((ui.created, format_iso_date(dates, Some(&date))));
    }
    if let Some(effectif) = e.effectif {
        identity.push((ui.workforce, effectif));
    }
    let identity_rows = (!identity.is_empty()).then(|| {
        let rows = identity
            .into_iter()
            .map(|(label, value)| {
                view! {
                    <div class="flex gap-3 text-sm">
                        <dt class="w-28 shrink-0 text-[var(--color-ink-subtle)]">{label}</dt>
                        <dd class="min-w-0 text-[var(--color-ink)]">{value}</dd>
                    </div>
                }
            })
            .collect_view();
        view! { <dl class="mt-4 flex flex-col gap-1.5">{rows}</dl> }
    });

    let dirigeants = (!e.dirigeants.is_empty()).then(|| {
        let rows = e
            .dirigeants
            .into_iter()
            .map(|d| {
                let qualite = d.qualite.map(|q| {
                    view! {
                        <span class="shrink-0 text-xs text-[var(--color-ink-subtle)]">{q}</span>
                    }
                });
                view! {
                    <li class="flex items-baseline justify-between gap-3">
                        <span class="min-w-0 truncate text-sm text-[var(--color-ink)]">
                            {d.nom}
                        </span>
                        {qualite}
                    </li>
                }
            })
            .collect_view();
        view! {
            <div class="mt-6 flex flex-col gap-2">
                <h3 class="text-xs uppercase tracking-[0.16em] text-[var(--color-ink-subtle)]">
                    {ui.officers}
                </h3>
                <ul class="flex flex-col gap-1.5">{rows}</ul>
            </div>
        }
    });

    let finances = (!e.finances.is_empty()).then(|| {
        let rows = e
            .finances
            .into_iter()
            .map(|f| {
                let ca = f
                    .chiffre_affaires
                    .map(|v| (ui.turnover)(&(numbers.euros)(&group_thousands(numbers, v))));
                let resultat = f
                    .resultat_net
                    .map(|v| (ui.net_result)(&(numbers.euros)(&group_thousands(numbers, v))));
                let detail = [ca, resultat]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · ");
                view! {
                    <li class="flex items-baseline justify-between gap-3 text-sm">
                        <span class="text-[var(--color-ink-muted)]">{f.annee}</span>
                        <span class="tabular-nums text-[var(--color-ink)]">{detail}</span>
                    </li>
                }
            })
            .collect_view();
        view! {
            <div class="mt-6 flex flex-col gap-2">
                <h3 class="text-xs uppercase tracking-[0.16em] text-[var(--color-ink-subtle)]">
                    {ui.accounts}
                </h3>
                <ul class="flex flex-col gap-1.5">{rows}</ul>
            </div>
        }
    });

    view! {
        {identity_rows}
        {dirigeants}
        {finances}
    }
    .into_any()
}

/// The entity's notices, one block per group. The group is an edge role for our
/// rows ("Marchés publics en cours"), a fond for the live DILA ("Vie des
/// entreprises", "Journal officiel des associations"). One of our rows leads to its
/// page `/notice/fr/{uid}`; a live row points to the official source, never proxied.
fn journals_section(
    ui: &'static EntityUi,
    groups: Vec<lj_dtos::EntityJournalGroupDto>,
) -> Option<AnyView> {
    if groups.is_empty() {
        return None;
    }
    let blocs = groups
        .into_iter()
        .map(|g| annonce_group_block(ui, g))
        .collect_view();
    Some(
        view! {
            <section aria-label=ui.notices class="mt-10">
                <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.notices}</h2>
                {blocs}
            </section>
        }
        .into_any(),
    )
}

fn annonce_group_block(ui: &EntityUi, g: lj_dtos::EntityJournalGroupDto) -> AnyView {
    let shown = g.items.len() as i64;
    let rows = g.items.into_iter().map(annonce_row).collect_view();
    let more = (g.total > shown).then(|| {
        view! {
            <p class="text-xs text-[var(--color-ink-subtle)]">
                {(ui.notices_total)(g.total)}
            </p>
        }
    });
    view! {
        <div class="mt-6 flex flex-col gap-2">
            <h3 class="text-xs uppercase tracking-[0.16em] text-[var(--color-ink-subtle)]">
                {g.label}
            </h3>
            <ul class="flex flex-col gap-1.5">{rows}</ul>
            {more}
        </div>
    }
    .into_any()
}

/// Une annonce en ligne. La date affichée est celle qui compte pour le fond :
/// l'échéance quand il y en a une (une consultation se lit par sa date limite),
/// la parution sinon.
fn annonce_row(a: lj_dtos::JournalHit) -> AnyView {
    let dates = &crate::i18n::use_ui().dates;
    let date = a
        .echeance
        .as_deref()
        .unwrap_or(&a.date_publication)
        .get(..10)
        .map(|d| format_iso_date(dates, Some(d)))
        .unwrap_or_else(|| "—".to_string());
    let libelle = view! {
        <span class="min-w-0 flex-1 truncate text-sm text-[var(--color-ink)]">{a.titre}</span>
    };
    // Nos lignes ont une fiche chez nous ; les lignes live n'ont que leur source,
    // et un fond sans `url_action` (un JOAFE sans PDF) ne pose pas de lien.
    let cible = if a.fond == lj_vocab::JOURNAL_FOND_MARCHE {
        EitherOf3::A(view! {
            <A
                href=lj_vocab::notice_path("FR", &a.uid)
                attr:class="min-w-0 flex-1 truncate text-sm text-[var(--color-ink)] hover:text-[var(--color-accent)]"
            >
                {libelle}
            </A>
        })
    } else if a.url_action.is_empty() {
        EitherOf3::B(libelle)
    } else {
        EitherOf3::C(view! {
            <a
                href=a.url_action
                target="_blank"
                rel="noopener external"
                class="min-w-0 flex-1 truncate text-sm text-[var(--color-ink)] underline underline-offset-4 hover:text-[var(--color-accent)]"
            >
                {libelle}
            </a>
        })
    };
    view! {
        <li class="flex items-baseline gap-3">
            <span class="w-24 shrink-0 text-xs tabular-nums text-[var(--color-ink-subtle)]">
                {date}
            </span>
            {cible}
        </li>
    }
    .into_any()
}

/// Liens sortants vers les sources officielles (annuaire-entreprises).
fn liens_block(liens: Vec<lj_dtos::RegistreLienDto>) -> Option<AnyView> {
    if liens.is_empty() {
        return None;
    }
    let items = liens
        .into_iter()
        .map(|l| {
            view! {
                <a
                    href=l.url
                    target="_blank"
                    rel="noopener external"
                    class="inline-flex items-center gap-1 rounded-full border border-[var(--color-rule)] bg-[var(--color-parchment)] px-3 py-1 text-xs text-[var(--color-ink-muted)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]"
                >
                    {l.label}
                    <span aria-hidden="true">"↗"</span>
                </a>
            }
        })
        .collect_view();
    Some(view! { <div class="mt-6 flex flex-wrap gap-2">{items}</div> }.into_any())
}

/// The deeds and accounts the company filed, listed from the INPI on the reader's
/// click.
#[component]
fn DocumentsSection(siren: String) -> impl IntoView {
    let state = RwSignal::new(Documents::Idle);
    let siren = StoredValue::new(siren);
    let load = move |_| {
        state.set(Documents::Loading);
        #[cfg(feature = "hydrate")]
        leptos::task::spawn_local(async move {
            let next = match client()
                .fetch_entity_documents("siren", &siren.get_value())
                .await
            {
                Ok(response) => Documents::Loaded(response),
                Err(_) => Documents::Failed,
            };
            state.set(next);
        });
    };
    let inpi = format!(
        "https://data.inpi.fr/entreprises/{}#documents",
        siren.get_value()
    );
    let note = "text-sm text-[var(--color-ink-muted)]";
    let ui = &crate::i18n::use_ui().entity;
    view! {
        <section aria-label=ui.documents class="mt-10">
            <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.documents}</h2>
            {move || match state.get() {
                Documents::Idle => view! {
                    <button
                        type="button"
                        on:click=load
                        class="mt-4 rounded-full border border-[var(--color-rule)] bg-[var(--color-parchment)] px-3 py-1 text-xs text-[var(--color-ink-muted)] hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]"
                    >
                        {ui.show_documents}
                    </button>
                }
                .into_any(),
                Documents::Loading => view! { <p class=format!("mt-4 {note}")>{ui.loading}</p> }.into_any(),
                Documents::Loaded(response) if response.comptes.is_empty() && response.actes.is_empty() => {
                    view! { <p class=format!("mt-4 {note}")>{ui.no_documents}</p> }.into_any()
                }
                Documents::Loaded(response) => view! {
                    {documents_list(ui.annual_accounts, response.comptes)}
                    {documents_list(ui.deeds, response.actes)}
                    <p class="mt-4 text-xs text-[var(--color-ink-subtle)]">{ui.documents_source}</p>
                }
                .into_any(),
                Documents::Failed => view! {
                    <p class=format!("mt-4 {note}")>
                        {ui.documents_unavailable}
                        <a href=inpi.clone() target="_blank" rel="noopener external" class="text-[var(--color-accent)] underline hover:opacity-80">
                            {ui.see_inpi}
                        </a>
                    </p>
                }
                .into_any(),
            }}
        </section>
    }
}

#[derive(Clone)]
#[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
enum Documents {
    Idle,
    Loading,
    Loaded(lj_dtos::EntityDocumentsResponse),
    Failed,
}

fn documents_list(
    title: &'static str,
    documents: Vec<lj_dtos::EntityDocumentDto>,
) -> Option<AnyView> {
    if documents.is_empty() {
        return None;
    }
    let rows = documents
        .into_iter()
        .map(|document| view! { <DocumentRow document=document /> })
        .collect_view();
    Some(
        view! {
            <h3 class="mt-5 text-sm text-[var(--color-ink-muted)]">{title}</h3>
            <ul class="mt-2 flex max-h-96 flex-col gap-1.5 overflow-y-auto">{rows}</ul>
        }
        .into_any(),
    )
}

#[component]
fn DocumentRow(document: lj_dtos::EntityDocumentDto) -> impl IntoView {
    let dates = &crate::i18n::use_ui().dates;
    let filed = format_iso_date(dates, document.filed.as_deref());
    view! {
        <li class="flex gap-3 text-sm">
            <span class="w-28 shrink-0 text-[var(--color-ink-subtle)]">{filed}</span>
            <a
                href=document.url
                target="_blank"
                rel="noopener nofollow"
                class="min-w-0 text-[var(--color-ink)] underline decoration-[var(--color-rule)] hover:text-[var(--color-accent)]"
            >
                {document.label}
            </a>
        </li>
    }
}

// ── Décisions (liste paginée) ──────────────────────────────────────────────────

#[component]
fn DecisionsSection(
    decisions: Resource<EntityDecisionsResult>,
    base_path: String,
    page: Signal<i64>,
) -> impl IntoView {
    let base_path = StoredValue::new(base_path);
    let all = crate::i18n::use_ui();
    let ui = &all.entity;
    view! {
        <section aria-label=ui.decisions class="mt-10">
            <h2 class="font-sans text-base text-[var(--color-ink)]">{ui.decisions}</h2>
            <Suspense fallback=move || {
                view! {
                    <p class="mt-4 text-sm text-[var(--color-ink-subtle)]">{ui.loading_decisions}</p>
                }
            }>
                {move || Suspend::new(async move {
                    let resolved = decisions.await;
                    decisions_view(ui, &all.directory, resolved, &base_path.get_value(), page.get())
                })}
            </Suspense>
        </section>
    }
}

fn decisions_view(
    ui: &'static EntityUi,
    directory: &'static DirectoryUi,
    resolved: EntityDecisionsResult,
    base_path: &str,
    page: i64,
) -> AnyView {
    if let Some(err) = resolved.error {
        return view! {
            <p class="mt-4 text-sm text-[var(--color-ink-subtle)]">
                {(ui.decisions_unavailable)(&err.text(&crate::i18n::use_ui().shell))}
            </p>
        }
        .into_any();
    }
    let Some(response) = resolved.response else {
        return ().into_any();
    };
    if response.items.is_empty() {
        return view! {
            <p class="mt-4 text-sm text-[var(--color-ink-subtle)]">{ui.no_decision_on_page}</p>
        }
        .into_any();
    }
    let total = response.total;
    let total_pages = ((total + PAGE_SIZE - 1) / PAGE_SIZE).max(1);
    // Même carte que les résultats de recherche (`ResultCard`, unité de rendu) :
    // hits `SearchHit` complets, badge de rôle de l'entité par carte, graine de
    // navigation prev/next bornée aux décisions de la page courante.
    let hit_paths: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
        response
            .items
            .iter()
            .map(|i| {
                lj_dtos::decision_path(
                    i.hit.jurisdiction_type,
                    i.hit.jurisdiction_code.as_deref(),
                    &i.hit.id,
                )
            })
            .collect(),
    );
    let cards = response
        .items
        .into_iter()
        .enumerate()
        .map(|(index, item)| decision_result_card(ui, item, index, page, hit_paths.clone()))
        .collect_view();
    let pagination = pagination_view(directory, base_path, page, total_pages);
    view! {
        <ol class="mt-2 flex flex-col">{cards}</ol>
        {pagination}
    }
    .into_any()
}

/// Une décision de la fiche en carte résultat de recherche, coiffée du badge de
/// rôle de l'entité (Demandeur / Défendeur / Conseil).
fn decision_result_card(
    ui: &EntityUi,
    item: EntityDecisionHitDto,
    index: usize,
    page: i64,
    hit_paths: std::sync::Arc<Vec<String>>,
) -> AnyView {
    let role = role_label(ui, item.side.as_deref(), &item.quality).map(str::to_string);
    view! {
        <li class="contents">
            <ResultCard
                hit=item.hit
                index=index
                page=page as u32
                page_size=PAGE_SIZE as u32
                hit_paths=hit_paths
                default_view=Signal::derive(|| CardView::Snippet)
                animate=false
                role_badge=role
            />
        </li>
    }
    .into_any()
}

/// Rôle de l'entité dans la décision : conseil > côté (demandeur/défendeur).
fn role_label(ui: &EntityUi, side: Option<&str>, quality: &str) -> Option<&'static str> {
    if matches!(quality, "law_firm" | "counsel_name") {
        return Some(ui.counsel);
    }
    match side {
        Some("applicant") => Some(ui.applicant),
        Some("defendant") => Some(ui.defendant),
        _ => None,
    }
}

/// Pagination `<A>` (précédent / page courante / suivant) — SSR-friendly, la
/// navigation se fait par `?page=`. Masquée s'il n'y a qu'une page.
fn pagination_view(
    ui: &'static DirectoryUi,
    base_path: &str,
    page: i64,
    total_pages: i64,
) -> Option<AnyView> {
    if total_pages <= 1 {
        return None;
    }
    let page = page.min(total_pages);
    let prev = (page > 1).then(|| {
        view! {
            <A
                href=format!("{base_path}?page={}", page - 1)
                attr:class="inline-flex items-center gap-1 text-sm text-[var(--color-ink)] underline-offset-4 hover:text-[var(--color-accent)] hover:underline"
            >
                <span aria-hidden="true">"←"</span>
                {ui.previous}
            </A>
        }
        .into_any()
    });
    let next = (page < total_pages).then(|| {
        view! {
            <A
                href=format!("{base_path}?page={}", page + 1)
                attr:class="inline-flex items-center gap-1 text-sm text-[var(--color-ink)] underline-offset-4 hover:text-[var(--color-accent)] hover:underline"
            >
                {ui.next}
                <span aria-hidden="true">"→"</span>
            </A>
        }
        .into_any()
    });
    Some(
        view! {
            <nav
                aria-label=ui.pagination
                class="mt-6 flex items-center justify-between border-t border-[var(--color-rule)] pt-4"
            >
                <div class="min-w-0">{prev}</div>
                <span class="text-xs tabular-nums text-[var(--color-ink-subtle)]">
                    {(ui.page_of)(page, total_pages)}
                </span>
                <div class="min-w-0 text-right">{next}</div>
            </nav>
        }
        .into_any(),
    )
}

#[cfg(test)]
mod tests {
    use super::abbreviate_jurisdiction;

    #[test]
    fn abbreviation_juridictions() {
        for (full, court) in [
            ("Cour d'appel d'Agen", "CA Agen"),
            ("Cour d'appel de Besançon", "CA Besançon"),
            ("Cour administrative d'appel de Lyon", "CAA Lyon"),
            (
                "Tribunal judiciaire d'Avesnes-sur-Helpe",
                "TJ Avesnes-sur-Helpe",
            ),
            (
                "Tribunal des activités économiques du Havre",
                "TAE Le Havre",
            ),
            (
                "Tribunal judiciaire des Sables-d'Olonne",
                "TJ Les Sables-d'Olonne",
            ),
            ("Tribunal de commerce de Paris", "T. com. Paris"),
            ("Cour de cassation", "Cass."),
            ("Conseil d'État", "CE"),
            ("Cour européenne des droits de l'homme", "CEDH"),
            ("Tribunal des conflits", "T. confl."),
            (
                "Juridiction inconnue de Trifouillis",
                "Juridiction inconnue de Trifouillis",
            ),
        ] {
            assert_eq!(abbreviate_jurisdiction(full), court, "libellé : {full}");
        }
    }
}
