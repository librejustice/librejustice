//! Page `/norm/{juris}/{code}` (LawCodePage, SEO-critique). Sommaire d'un texte :
//! en-tête (titre, nature, méta), rail « Plan du texte » ancré sur les divisions de
//! premier niveau, puis — selon la taille servie par l'API — vue-lecture intégrale
//! (textes courts : BOFiP, décrets, arrêtés…) ou recherche bornée + table des
//! matières arborescente (chevrons, compteurs d'articles, vue-lecture par
//! division). Sommaire bloquant SSR (SEO dans le document initial), JSON-LD
//! `Legislation`.
//!
//! Gabarit trois colonnes commun aux pages document, monté par [`DecisionLayout`] :
//! gauche = le plan et la dimension temporelle, centre = le texte et son sommaire,
//! droite = les articles les plus cités du code.

use leptos::either::Either;
use leptos::prelude::*;
use leptos_meta::{Meta, Title};
use leptos_router::components::A;
use lj_dtos::{LawCodeSummary, LawSectionResponse, TocEntry, INLINE_READING_MAX};

use crate::components::decision::DecisionLayout;
use crate::components::layout::{CONTENT_COL, GRID_3COL, SHELL};
use crate::components::own_page_description;
use crate::components::ui::{Look, ProvenanceBlock};
use crate::helpers::{format_article_num, format_iso_date, group_thousands};
use crate::pages::journals_page::Fait;
use crate::pages::law_page::data::{
    chrono_date, code_param, fetch_norm_root, fetch_toc, sendable, NormRoot, PageError, TocResult,
};
use crate::pages::law_page::top_cited::top_cited_block;
use crate::pages::law_page::{rail_block, rail_item, redirection_permanente, ChronoDatePicker};
use crate::seo::law::code_canonical_url;
use crate::seo::og_image;

#[component]
pub fn LawCodePage() -> impl IntoView {
    // La page pose sa propre description (parfois depuis un `<Suspense>`) : on la
    // déclare ici, synchroniquement.
    own_page_description();

    let code = code_param();
    let lang = crate::i18n::use_reader_lang().get();
    let summary = Resource::new_blocking(
        move || code.get(),
        move |(juris, code)| sendable(fetch_norm_root(juris, code, lang)),
    );
    // Table des matières non bloquante (streamée via `<Suspense>`) : hors du chemin
    // critique du rendu SEO, qui n'attend que le sommaire. Datée par `?date=`
    // (Chronolégi).
    let date = chrono_date();
    let toc = Resource::new(
        move || (code.get(), date.get()),
        |((juris, code), date)| sendable(fetch_toc(juris, code, date)),
    );

    view! {
        <Suspense fallback=CodeSkeleton>
            {move || Suspend::new(async move {
                match summary.await {
                    Ok(NormRoot::Parliament(page)) => {
                        set_cache_control(200);
                        Either::Left(Either::Right(match *page {
                            lj_dtos::ParliamentPage::Document(doc) => Either::Left(view! {
                                <crate::pages::parliament_document::ParliamentDocumentView doc=doc />
                            }),
                            lj_dtos::ParliamentPage::Dossier(dossier) => Either::Right(view! {
                                <crate::pages::parliament_dossier::ParliamentDossierView dossier=dossier />
                            }),
                        }))
                    }
                    Ok(NormRoot::Text(summary)) => {
                        // Slug renommé : l'API a rendu le code sous son slug
                        // d'aujourd'hui, l'URL doit suivre.
                        let cible = lj_vocab::norm_path(&summary.jurisdiction, &summary.code);
                        let (juris, slug) = code.get_untracked();
                        if (juris, slug) != (lj_vocab::url_segment(&summary.jurisdiction), summary.code.clone()) {
                            redirection_permanente(&cible);
                        }
                        set_cache_control(200);
                        Either::Left(Either::Left(view! { <LawCodeLoaded summary=*summary toc=toc /> }))
                    }
                    Err(err) => {
                        set_cache_control(err.status);
                        Either::Right(view! { <CodeError err=err /> })
                    }
                }
            })}
        </Suspense>
    }
}

#[cfg(feature = "ssr")]
fn set_cache_control(status: u16) {
    use axum::http::{header::CACHE_CONTROL, HeaderValue, StatusCode};
    let value = match status {
        200 => "public, max-age=0, s-maxage=604800, stale-while-revalidate=86400",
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
fn set_cache_control(_status: u16) {}

#[component]
fn CodeError(err: PageError) -> impl IntoView {
    if err.status == 404 {
        crate::pages::not_found::signaler_lien_mort();
    }
    let shell = &crate::i18n::use_ui().shell;
    let eyebrow = if err.status == 404 {
        shell.not_found
    } else {
        shell.error
    };
    let title = crate::i18n::use_ui().norm.code_not_found_title;
    view! {
        <Title text=title />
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
fn CodeSkeleton() -> impl IntoView {
    use crate::components::ui::Skeleton;
    view! {
        <div class=format!("{SHELL} flex-1")>
            <div class=GRID_3COL>
                <div class="hidden lg:block"></div>
                <div class=CONTENT_COL>
                    <Skeleton class="h-4 w-1/6" />
                    <Skeleton class="h-10 w-1/2" />
                    <Skeleton class="h-4 w-1/3" />
                    <Skeleton class="mt-4 h-11 w-full max-w-2xl" />
                </div>
            </div>
        </div>
    }
}

#[component]
fn LawCodeLoaded(summary: LawCodeSummary, toc: Resource<TocResult>) -> impl IntoView {
    let numbers = &crate::i18n::use_ui().numbers;
    let title = summary.titre.clone();
    let code = summary.code.clone();
    let text = lj_vocab::norm_path(&summary.jurisdiction, &summary.code);
    let juris = summary.jurisdiction.clone();
    let has_articles = summary.article_count > 0;
    let commentaires = summary.commentaires.clone();
    // Corps monolithique : un texte peut porter un corps, des articles, ou les deux
    // (préambule BOFiP).
    let body = summary.body.clone().filter(|b| !b.trim().is_empty());
    let lang = summary.lang.clone();
    let dir = crate::components::ui::text_direction(lang.as_deref());
    let publication = summary.publication.clone().unwrap_or_default();
    let noindex = summary.titre.contains(lj_vocab::PROTECTED_ACCESS_MARKER)
        || (!has_articles && body.is_none());
    let ui = &crate::i18n::use_ui().norm;
    let dates = &crate::i18n::use_ui().dates;
    let description = if has_articles {
        (ui.code_description)(&summary.titre, summary.article_count)
    } else {
        let excerpt: String = body
            .as_deref()
            .unwrap_or_default()
            .chars()
            .take(180)
            .collect();
        format!("{} — {excerpt}", summary.titre)
    };
    let url = code_canonical_url(&summary.jurisdiction, &summary.code);
    #[cfg(feature = "hydrate")]
    {
        let document = url.clone();
        Effect::new(move |_| crate::reads::report(lj_dtos::ReadKind::Text, &document));
    }
    let page_title = format!("{title} - LibreJustice");

    let json = serde_json::json!({
        "@context": "https://schema.org",
        "@type": "Legislation",
        "name": summary.titre,
        "url": url,
        "inLanguage": "fr",
        "legislationType": summary.nature,
        "jurisdiction": lj_vocab::url_segment(&summary.jurisdiction).to_uppercase(),
        "legislationIdentifier": summary.legitext,
    });
    let jsonld = serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string());
    let breadcrumb = summary.fond.as_deref().map(|fond| {
        let label = summary
            .fond_label
            .clone()
            .unwrap_or_else(|| fond.to_string());
        let year = (fond != "codes").then(|| match summary.fond_year {
            Some(y) => ((ui.year_n)(y), y.to_string()),
            None => (ui.undated.to_string(), "sans-date".to_string()),
        });
        let index = crate::site::web_url(&format!(
            "/norm-index/{}",
            lj_vocab::url_segment(&summary.jurisdiction)
        ));
        let mut items = vec![
            (crate::i18n::use_ui().shell.home, crate::site::web_url("/")),
            (ui.norms, index.clone()),
            (label.as_str(), format!("{index}/{fond}")),
        ];
        if let Some((ylabel, token)) = &year {
            items.push((ylabel.as_str(), format!("{index}/{fond}/{token}")));
        }
        items.push((summary.titre.as_str(), url.clone()));
        crate::pages::juridictions_page::breadcrumb_jsonld(&items)
    });

    // Provenance: a LEGI or JORF text is DILA's and carries its identifier; a curated text
    // (another country's, translated) leads to the general sources page.
    let is_legi = summary.legitext.starts_with("LEGITEXT");
    let is_jorf = summary.legitext.starts_with("JORFTEXT");
    let (source_href, source_label) = match (is_legi, is_jorf) {
        (true, _) => ("/sources#dila", ui.source_legi),
        (_, true) => ("/sources#dila", ui.source_jorf),
        _ => ("/sources", ui.data_sources),
    };
    let signature_date = summary
        .date_texte
        .as_deref()
        .map(|d| format_iso_date(dates, Some(d)));
    let modif_date = summary
        .derniere_modification
        .as_deref()
        .map(|d| format_iso_date(dates, Some(d)));
    let jorf_url = is_jorf.then(|| {
        format!(
            "https://www.legifrance.gouv.fr/jorf/id/{}",
            summary.legitext
        )
    });
    let summary_label = crate::i18n::use_ui().decision.summary;
    let notice = summary.notice.clone();
    let prov = &crate::i18n::use_ui().provenance;
    let provenance: Vec<(&'static str, String, Look)> = [
        Some((prov.source, source_label.to_string(), Look::Source)),
        (is_legi || is_jorf).then(|| (prov.identifier, summary.legitext.clone(), Look::Code)),
        summary.nor.clone().map(|n| ("NOR", n, Look::Code)),
        jorf_url.map(|u| (prov.official_page, u, Look::Text)),
        Some((prov.permalink, url.clone(), Look::Text)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let article_count = summary.article_count;
    let dossiers = summary.dossiers.clone();
    // Built twice: open in the left rail on desktop, folded under the title on mobile so
    // the text starts on the first screen.
    let facts = move |folded: bool| {
        let grid = if folded { "grid-cols-2" } else { "grid-cols-1" };
        let body = view! {
            <dl class=format!("mt-4 grid gap-x-8 gap-y-3 {grid}")>
                {has_articles.then(|| view! {
                    <Fait
                        terme=ui.fact_articles
                        valeur=group_thousands(numbers, article_count)
                    />
                })}
                {signature_date.clone().map(|d| view! { <Fait terme=ui.fact_text_date valeur=d /> })}
                {notice.clone().map(|n| view! {
                    <Fait
                        terme=ui.fact_published
                        valeur=(ui.journal_name)(&n.label).to_string()
                        lien=n.href.unwrap_or_default()
                    />
                })}
                {modif_date.clone().map(|d| view! { <Fait terme=ui.fact_last_modified valeur=d /> })}
                {dossiers.clone().into_iter().map(|d| view! {
                    <div class="col-span-full">
                        <Fait terme=ui.fact_dossier valeur=d.label lien=d.href.unwrap_or_default() />
                    </div>
                }).collect_view()}
            </dl>
        };
        if folded {
            view! {
                <details class="rounded-lg border border-[var(--color-rule)] bg-[var(--color-vellum)]/40 px-6 py-4">
                    <summary class="flex cursor-pointer list-none items-center gap-2.5 [&::-webkit-details-marker]:hidden">
                        <svg
                            aria-hidden="true"
                            viewBox="0 0 12 12"
                            class="toc-chevron h-3 w-3 shrink-0 text-[var(--color-ink-subtle)] transition-transform"
                        >
                            <path
                                d="M4 2l4 4-4 4"
                                fill="none"
                                stroke="currentColor"
                                stroke-width="1.5"
                                stroke-linecap="round"
                                stroke-linejoin="round"
                            />
                        </svg>
                        <h2 class="font-sans text-base text-[var(--color-ink)]">{summary_label}</h2>
                    </summary>
                    {body}
                </details>
            }
            .into_any()
        } else {
            view! {
                <section
                    aria-label=summary_label
                    class="rounded-lg border border-[var(--color-rule)] bg-[var(--color-vellum)]/40 p-6"
                >
                    <h2 class="font-sans text-base text-[var(--color-ink)]">{summary_label}</h2>
                    {body}
                </section>
            }
            .into_any()
        }
    };
    let companions = summary.companions.clone();
    let see_also = (!companions.is_empty()).then(|| {
        let links = companions
            .into_iter()
            .map(|c| {
                view! {
                    <A
                        href=c.href.unwrap_or_default()
                        attr:class="underline-offset-4 hover:text-[var(--color-accent)] hover:underline"
                    >
                        {c.label}
                    </A>
                }
            })
            .collect_view();
        view! {
            <p class="flex flex-wrap items-baseline gap-x-3 gap-y-1 text-sm text-[var(--color-ink-muted)]">
                <span class="text-xs uppercase tracking-[0.18em] text-[var(--color-ink-subtle)]">
                    {crate::i18n::use_ui().search.see_also}
                </span>
                {links}
            </p>
        }
    });
    let upcoming = summary
        .upcoming_versions
        .first()
        .map(|d| crate::pages::law_page::upcoming_banner(ui.text_will_change, d));
    // État de diffusion : les circulaires abrogées restent lisibles, le bandeau
    // signale l'abrogation.
    let abroge = (summary.status.as_deref() == Some("ABROGE")).then(|| {
        view! {
            <p class="mt-1 w-fit rounded-md border border-[var(--color-rule)] bg-[var(--color-vellum)]/60 px-3 py-1.5 text-sm text-[var(--color-ink-muted)]">
                {ui.text_repealed}
            </p>
        }
    });
    let scope_badge = summary.scope.clone().map(|label| {
        view! {
            <span class="w-fit rounded-full border border-[var(--color-rule)] px-2.5 py-0.5 text-xs normal-case tracking-normal text-[var(--color-ink-muted)]">
                {label}
            </span>
        }
    });
    // Corps monolithique : rendu en flux (retours à la ligne préservés), coiffé d'un
    // intertitre quand le texte a aussi des articles.
    let body_section = body.map(|b| {
        let heading = has_articles.then(|| {
            view! {
                <h2 class="text-xs uppercase tracking-[0.18em] text-[var(--color-ink-subtle)]">
                    {ui.text_heading}
                </h2>
            }
        });
        view! {
            <section class="flex min-w-0 flex-col gap-3">
                {heading}
                <div
                    lang=lang.clone()
                    dir=dir
                    class="whitespace-pre-line text-base leading-relaxed text-[var(--color-ink)]"
                >
                    {crate::components::search::compact_search::highlight::plain_text(b)}
                </div>
            </section>
        }
    });

    view! {
        <Title text=page_title />
        <Meta name="description" content=description.clone() />
        <Meta property="og:type" content="website" />
        <Meta property="og:site_name" content="LibreJustice" />
        <Meta property="og:title" content=title.clone() />
        <Meta property="og:description" content=description.clone() />
        <Meta property="og:url" content=url.clone() />
        <Meta
            property="og:locale"
            content=crate::i18n::use_og_locale()
        />
        <Meta property="og:image" content=og_image() />
        {noindex.then(|| view! { <Meta name="robots" content="noindex" /> })}
        <crate::seo::Canonical href=url />
        <leptos_meta::Script type_="application/ld+json">{jsonld}</leptos_meta::Script>
        {breadcrumb
            .map(|bc| view! { <leptos_meta::Script type_="application/ld+json">{bc}</leptos_meta::Script> })}

        <DecisionLayout
            toc=view! {
                <div class="flex flex-col gap-6">
                    {facts(false)}
                    {has_articles.then(|| view! {
                        <ChronoDatePicker base=text.clone() date=chrono_date() />
                        <CodePlanRail toc=toc />
                    })}
                </div>
            }
                .into_any()
            main=view! {
                <div class="flex flex-col gap-8">
                    <header class="flex flex-col gap-3">
                        // Nature en libellé lisible : les textes curés portent un type technique à
                        // underscores (« CODE_PROCEDURE_CIVILE »).
                        <p class="flex flex-wrap items-center gap-2 text-xs uppercase tracking-[0.2em] text-[var(--color-ink-subtle)]">
                            <span>{summary.nature.replace('_', " ")}</span>
                            {scope_badge}
                        </p>
                        <h1 class="font-sans text-3xl text-[var(--color-ink)] sm:text-4xl">
                            {title}
                        </h1>
                        {see_also}
                        {upcoming}
                        {abroge}
                        {publication_note(publication.corrigendum.clone())}
                        {publication_note(publication.repeal.clone())}
                    </header>

                    <div class="flex flex-col gap-8 lg:hidden">
                        {facts(true)}
                        {has_articles.then(|| view! {
                            <ChronoDatePicker base=text.clone() date=chrono_date() />
                        })}
                    </div>
                    {publication_block(ui.pub_notice, publication.notice.clone())}
                    {publication_block(ui.pub_summary, publication.summary.clone())}
                    {publication_block(ui.pub_visas, publication.visas.clone())}
                    {body_section}
                    {has_articles.then(|| view! {
                        <CodeTocSection
                            toc=toc
                            code=code.clone()
                            text=text.clone()
                            juris=juris.clone()
                            lang=lang.clone()
                        />
                    })}
                    {publication_block(ui.pub_signatories, publication.signatories.clone())}
                    {publication_block(ui.pub_preparatory, publication.preparatory_work.clone())}
                    <crate::components::decision::DecisionCommentaires commentaires=commentaires />
                    <ProvenanceBlock rows=provenance source_href=Some(source_href.to_string()) />
                </div>
            }
                .into_any()
            similar=view! {
                // Piste droite : les articles du texte que la jurisprudence travaille le plus.
                <aside
                    aria-label=ui.most_cited
                    class="flex flex-col gap-6 lg:sticky lg:top-20 lg:self-start"
                >
                    {top_cited_block(summary.top_cited)}
                </aside>
            }
                .into_any()
        />
    }
}

/// A block the JO printed around a text's articles, under its heading.
pub(crate) fn publication_block(heading: &'static str, text: Option<String>) -> Option<AnyView> {
    let text = text.filter(|t| !t.trim().is_empty())?;
    Some(
        view! {
            <section class="flex min-w-0 flex-col gap-3">
                <h2 class="text-xs uppercase tracking-[0.18em] text-[var(--color-ink-subtle)]">
                    {heading}
                </h2>
                <div class="whitespace-pre-line text-base leading-relaxed text-[var(--color-ink)]">
                    {crate::components::search::compact_search::highlight::plain_text(text)}
                </div>
            </section>
        }
        .into_any(),
    )
}

/// A one-line note the JO attached to a text: a corrigendum, a repeal.
pub(crate) fn publication_note(text: Option<String>) -> Option<AnyView> {
    let text = text.filter(|t| !t.trim().is_empty())?;
    Some(
        view! {
            <p class="mt-1 w-fit rounded-md border border-[var(--color-rule)] bg-[var(--color-vellum)]/60 px-3 py-1.5 text-sm text-[var(--color-ink-muted)]">
                {text}
            </p>
        }
        .into_any(),
    )
}

/// Recherche bornée à ce code : formulaire GET nu vers `/{juris}/norm-search?q=…&code={slug}`,
/// la page textes lit `code` et borne le moteur au texte.
#[component]
fn CodeSearchForm(code: String) -> impl IntoView {
    use crate::components::search::compact_search::SearchIcon;
    let action = crate::jurisdiction::use_reader_scope().href("/norm-search");
    let ui = crate::i18n::use_ui();
    view! {
        <form action=action method="get" role="search" class="flex w-full max-w-2xl items-center gap-2">
            <input type="hidden" name="code" value=code />
            <div class="group flex h-11 w-full min-w-0 flex-1 items-center gap-2 rounded-md border border-[var(--color-rule)] bg-[var(--color-parchment)] px-3 transition-colors has-[:focus-visible]:border-[var(--color-ink)]">
                <span class="text-[var(--color-ink-subtle)]" aria-hidden="true">
                    <SearchIcon />
                </span>
                <input
                    name="q"
                    size="1"
                    aria-label=ui.norm.search_in_code
                    placeholder=ui.norm.search_in_code_placeholder
                    autocomplete="off"
                    class="h-full min-w-0 flex-1 bg-transparent text-[var(--color-ink)] outline-none placeholder:text-[var(--color-ink-subtle)]"
                />
            </div>
            <button
                type="submit"
                class="inline-flex h-11 shrink-0 items-center justify-center whitespace-nowrap rounded-md border border-[var(--color-rule)] bg-[var(--color-ink)] px-4 text-sm font-medium text-[var(--color-parchment)] transition-colors hover:bg-[var(--color-ink-muted)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-ring)]"
            >
                {ui.search.search}
            </button>
        </form>
    }
}

/// Table des matières du code (streamée). Erreur ⇒ message discret ; vide ⇒
/// section masquée. L'arbre est reconstruit depuis `title_path` (segments séparés
/// par « > ») : divisions repliables (`<details>`), articles en feuilles.
#[component]
fn CodeTocSection(
    toc: Resource<TocResult>,
    code: String,
    text: String,
    juris: String,
    lang: Option<String>,
) -> impl IntoView {
    let code = StoredValue::new(code);
    let text = StoredValue::new(text);
    let juris = StoredValue::new(juris);
    let lang = StoredValue::new(lang);
    let date = chrono_date();
    let ui = &crate::i18n::use_ui().norm;
    view! {
        <Suspense fallback=move || {
            view! {
                <p class="text-sm text-[var(--color-ink-subtle)]">{ui.loading_toc}</p>
            }
        }>
            {move || Suspend::new(async move {
                let resolved = toc.await;
                toc_view(
                    resolved,
                    code.get_value(),
                    text.get_value(),
                    juris.get_value(),
                    lang.get_value(),
                    date.get(),
                    ui,
                )
            })}
        </Suspense>
    }
}

fn toc_view(
    resolved: TocResult,
    code: String,
    text: String,
    juris: String,
    lang: Option<String>,
    date: Option<String>,
    ui: &'static crate::i18n::NormUi,
) -> AnyView {
    if let Some(err) = resolved.error {
        return view! {
            <p class="text-sm text-[var(--color-ink-subtle)]">
                {(ui.toc_unavailable)(&err.text(&crate::i18n::use_ui().shell))}
            </p>
        }
        .into_any();
    }
    // Vue-lecture intégrale (textes courts) : les articles se lisent à la suite sur la
    // page. Intertitres ancrés `#{path}` (le rail « Plan du texte » y pointe).
    if !resolved.reading.is_empty() {
        let items: Vec<AnyView> = resolved
            .reading
            .into_iter()
            .map(|item| {
                crate::pages::law_section_page::section_item_view(
                    item,
                    &text,
                    date.as_deref(),
                    lang.as_deref(),
                )
            })
            .collect();
        return view! {
            <section aria-label=ui.full_text class="flex min-w-0 max-w-3xl flex-col">
                {items}
            </section>
        }
        .into_any();
    }
    // Arbre structurel réel daté : sections ancrées (`#{path}`), vue-lecture par
    // division. Prime sur la reconstruction par `title_path`.
    if !resolved.tree.is_empty() {
        let (views, _) =
            render_real_level(&resolved.tree, 0, 1, &code, &text, &juris, date.as_deref());
        return with_code_search(&code, toc_section(views));
    }
    if resolved.entries.is_empty() {
        return ().into_any();
    }
    let tree = build_toc_tree(resolved.entries);
    let toc = toc_section(vec![render_nodes(&tree, &text, 0, date.as_deref())]);
    with_code_search(&code, toc)
}

/// Coiffe la table des matières du formulaire de recherche bornée au texte, rendu
/// avec elle (même Suspense).
fn with_code_search(code: &str, toc: AnyView) -> AnyView {
    view! {
        <div class="flex min-w-0 flex-col gap-8">
            <CodeSearchForm code=code.to_string() />
            {toc}
        </div>
    }
    .into_any()
}

/// Rail « Plan du texte » de la gouttière gauche, streamé et sticky sur desktop.
/// La colonne gauche parente (`hidden lg:block`, toujours présente) stabilise la
/// grille pendant le streaming et garde l'en-tête aligné même quand le rail est
/// absent. Le rail vit sous `lg` uniquement (aucun rail en mobile).
#[component]
fn CodePlanRail(toc: Resource<TocResult>) -> impl IntoView {
    // Pas de wrapper `hidden lg:block` ici : la colonne gauche parente le porte déjà,
    // et fournit le bloc englobant étiré dont le rail sticky a besoin.
    view! {
        <Suspense>
            {move || Suspend::new(async move {
                let resolved = toc.await;
                plan_rail_view(&resolved)
            })}
        </Suspense>
    }
}

/// Contenu du rail : seulement quand l'arbre réel est disponible (`plan_rail`
/// masque déjà les textes à moins de deux divisions). Rien sinon.
fn plan_rail_view(resolved: &TocResult) -> Option<AnyView> {
    if resolved.error.is_some() || resolved.tree.is_empty() {
        return None;
    }
    plan_rail(&resolved.tree)
}

fn toc_section(views: Vec<AnyView>) -> AnyView {
    let ui = &crate::i18n::use_ui().norm;
    view! {
        <section aria-label=ui.toc class="flex min-w-0 flex-col gap-3">
            <h2 class="text-xs uppercase tracking-[0.18em] text-[var(--color-ink-subtle)]">
                {ui.toc}
            </h2>
            <div class="flex flex-col">{views}</div>
        </section>
    }
    .into_any()
}

/// Rail « Plan du texte » (sticky, desktop) : les divisions de premier niveau,
/// ancrées `#{path}`. Masqué s'il n'y a pas au moins deux divisions.
fn plan_rail(items: &[lj_dtos::TocNode]) -> Option<AnyView> {
    let entries: Vec<AnyView> = items
        .iter()
        .filter(|n| n.depth == 1 && n.kind == "section")
        .filter_map(|n| {
            let href = format!("#{}", n.path.as_ref()?);
            let body = view! {
                <a
                    href=href
                    class="block text-sm leading-snug text-[var(--color-accent)] no-underline hover:underline"
                >
                    {n.label.clone()}
                </a>
            }
            .into_any();
            Some(rail_item(false, body))
        })
        .collect();
    if entries.len() < 2 {
        return None;
    }
    Some(
        view! {
            <nav aria-label=crate::i18n::use_ui().norm.text_plan class="hidden lg:sticky lg:top-20 lg:block lg:self-start">
                {rail_block(crate::i18n::use_ui().norm.text_plan, entries)}
            </nav>
        }
        .into_any(),
    )
}

/// Context for materialising a division in place (reading accordion): what is
/// needed to fetch its reading view (`/internal/norm/{code}/section/{path}`) at the
/// consultation date. `path` is only read by the fetch and the fragment alignment,
/// client side only.
#[derive(Clone)]
#[cfg_attr(not(feature = "hydrate"), allow(dead_code))]
struct InlineRead {
    code: String,
    text: String,
    juris: String,
    path: String,
    date: Option<String>,
}

/// A table of contents division as `<details>`: custom chevron, label, article
/// counter, a "Lire" link to the reading view. Every level arrives unfolded: the
/// whole table reads without a click, the "Plan" rail serves as navigation. `top`
/// (first level): separator rule, larger type.
///
/// `inline` (divisions ≤ [`INLINE_READING_MAX`] articles): the "Lire" link
/// materialises the reading view in place; the chips fade, a second click
/// ("Sommaire") brings them back. Progressive enhancement: without JS the link
/// navigates to the section page (canonical URL); a modified click likewise.
/// Landing on `#{path}`: the native scroll is completed by materialising the
/// pointed division.
fn section_details(
    label: String,
    top: bool,
    article_count: usize,
    id: Option<String>,
    lire: Option<String>,
    inline: Option<InlineRead>,
    children: Vec<AnyView>,
) -> AnyView {
    let numbers = &crate::i18n::use_ui().numbers;
    let (details_cls, summary_cls, label_cls, chevron_top) = if top {
        (
            "scroll-mt-24 border-t border-[var(--color-rule)] py-1 first:border-t-0",
            "flex cursor-pointer list-none items-start gap-2.5 rounded-md px-2 py-3 transition-colors hover:bg-[var(--color-vellum)]/50 [&::-webkit-details-marker]:hidden",
            "min-w-0 flex-1 font-sans text-base font-medium leading-snug text-[var(--color-ink)]",
            "mt-[5px]",
        )
    } else {
        (
            "scroll-mt-24",
            "flex cursor-pointer list-none items-start gap-2.5 rounded-md px-2 py-2 transition-colors hover:bg-[var(--color-vellum)]/50 [&::-webkit-details-marker]:hidden",
            "min-w-0 flex-1 text-sm font-medium leading-snug text-[var(--color-ink)]",
            "mt-1",
        )
    };
    let count = (article_count > 0).then(|| {
        view! {
            <span class="mt-0.5 shrink-0 text-xs tabular-nums text-[var(--color-ink-subtle)]">
                {(crate::i18n::use_ui().norm.n_art)(&group_thousands(numbers, article_count as i64))}
            </span>
        }
    });
    // Accordéon : la vue-lecture fetchée remplace les chips tant que la division est
    // dépliée en lecture.
    let open_reading = RwSignal::new(false);
    let reading = RwSignal::new(None::<LawSectionResponse>);
    // Fetch en vol : un seul départ ; remis à faux sur échec (retente ensuite).
    let loading = StoredValue::new(false);
    let items_ctx = inline.clone();
    // Arrivée sur `#{path}` (lien copié, rail « Plan ») : matérialise la division
    // pointée en plus du scroll natif du navigateur.
    #[cfg(feature = "hydrate")]
    if let Some(ctx) = inline.clone() {
        Effect::new(move |_| {
            let hash = window().location().hash().unwrap_or_default();
            if hash.trim_start_matches('#') == ctx.path {
                materialize(ctx.clone(), open_reading, reading, loading);
            }
        });
    }
    let lire = match (lire, inline) {
        (Some(href), Some(ctx)) => {
            Some(inline_read_control(href, ctx, open_reading, reading, loading))
        }
        (Some(href), None) => Some(
            view! {
                <A
                    href=href
                    attr:class="mt-0.5 shrink-0 text-xs text-[var(--color-accent)] no-underline hover:underline"
                >
                    {crate::i18n::use_ui().norm.read}
                </A>
            }
            .into_any(),
        ),
        (None, _) => None,
    };
    let reading_view = items_ctx.map(|ctx| {
        move || {
            open_reading.get().then(|| {
                let content: AnyView = match reading.get() {
                    Some(section) => section
                        .items
                        .into_iter()
                        .map(|it| {
                            crate::pages::law_section_page::section_item_view(
                                it,
                                &ctx.text,
                                ctx.date.as_deref(),
                                section.lang.as_deref(),
                            )
                        })
                        .collect::<Vec<_>>()
                        .into_any(),
                    None => view! {
                        <p class="py-3 pl-2 text-sm text-[var(--color-ink-subtle)]">
                            {crate::i18n::use_ui().norm.loading}
                        </p>
                    }
                    .into_any(),
                };
                view! {
                    <div class="ml-[14px] flex flex-col border-l border-[var(--color-rule)] pb-2 pl-4">
                        {content}
                    </div>
                }
            })
        }
    });
    view! {
        <details open=true id=id.unwrap_or_default() class=details_cls>
            <summary class=summary_cls>
                <svg
                    aria-hidden="true"
                    viewBox="0 0 12 12"
                    class=format!("toc-chevron h-3 w-3 shrink-0 text-[var(--color-ink-subtle)] transition-transform {chevron_top}")
                >
                    <path
                        d="M4 2l4 4-4 4"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="1.5"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                    />
                </svg>
                <span class=label_cls>{label}</span>
                {count}
                {lire}
            </summary>
            <div
                class="ml-[14px] flex flex-col border-l border-[var(--color-rule)] pb-2 pl-4"
                class:hidden=move || open_reading.get()
            >
                {children}
            </div>
            {reading_view}
        </details>
    }
    .into_any()
}

/// Matérialise une division : ouvre la lecture et fetch la vue-lecture au
/// premier dépliage (payload gardé en mémoire). Échec réseau : referme, le
/// prochain déclencheur retente.
#[cfg(feature = "hydrate")]
fn materialize(
    ctx: InlineRead,
    open_reading: RwSignal<bool>,
    reading: RwSignal<Option<LawSectionResponse>>,
    loading: StoredValue<bool>,
) {
    open_reading.set(true);
    if reading.get_untracked().is_some() || loading.get_value() {
        return;
    }
    loading.set_value(true);
    leptos::task::spawn_local(async move {
        let client = crate::api::client::ApiClient::from_context();
        match client
            .fetch_law_section(&ctx.code, &ctx.path, ctx.date.as_deref(), &ctx.juris)
            .await
        {
            // Bornée par le serveur : les corps ne sont pas là, les chips
            // disent déjà la même chose. La page section reste la lecture.
            Ok(resp) if resp.omitted.is_some() => open_reading.set(false),
            Ok(resp) => reading.set(Some(resp)),
            Err(_) => {
                loading.set_value(false);
                open_reading.set(false);
            }
        }
    });
}

/// Lien « Lire » d'une division lisible sur place : au clic simple, toggle de
/// matérialisation, fragment aligné `#{path}` sans entrée d'historique ; ouvert, le
/// lien devient « Sommaire » (le chevron de la ligne, lui, plie le sous-arbre).
/// Clic modifié ou sans JS : navigation vers la page section.
fn inline_read_control(
    href: String,
    ctx: InlineRead,
    open_reading: RwSignal<bool>,
    reading: RwSignal<Option<LawSectionResponse>>,
    loading: StoredValue<bool>,
) -> AnyView {
    #[cfg(feature = "hydrate")]
    let on_click = {
        let ctx = StoredValue::new(ctx);
        move |ev: leptos::ev::MouseEvent| {
            if ev.ctrl_key() || ev.meta_key() || ev.shift_key() || ev.alt_key() {
                return;
            }
            // Annule la navigation ET le toggle du `<details>` parent (le `preventDefault`
            // couvre l'action par défaut du `<summary>`).
            ev.prevent_default();
            if open_reading.get_untracked() {
                open_reading.set(false);
                return;
            }
            sync_hash(&ctx.get_value().path);
            materialize(ctx.get_value(), open_reading, reading, loading);
        }
    };
    #[cfg(not(feature = "hydrate"))]
    let on_click = {
        let _ = (ctx, reading, loading);
        move |_: leptos::ev::MouseEvent| {}
    };
    let ui = &crate::i18n::use_ui().norm;
    let label = move || {
        if open_reading.get() {
            ui.contents
        } else {
            ui.read
        }
    };
    view! {
        <a
            href=href
            on:click=on_click
            class="mt-0.5 shrink-0 text-xs text-[var(--color-accent)] no-underline hover:underline"
        >
            {label}
        </a>
    }
    .into_any()
}

/// Aligne le fragment de l'URL sur la division matérialisée (`#{path}`) ,
/// `replaceState` : pas d'entrée d'historique, pas de saut de scroll.
#[cfg(feature = "hydrate")]
fn sync_hash(path: &str) {
    if let Ok(history) = window().history() {
        let _ = history.replace_state_with_url(
            &wasm_bindgen::JsValue::NULL,
            "",
            Some(&format!("#{path}")),
        );
    }
}

/// Nombre d'articles du sous-arbre qui commence à `after` (liste aplatie par
/// `depth`) : les items de profondeur strictement supérieure à `depth`.
fn subtree_article_count(items: &[lj_dtos::TocNode], after: usize, depth: i32) -> usize {
    items[after..]
        .iter()
        .take_while(|n| n.depth > depth)
        .filter(|n| n.kind == "article")
        .count()
}

/// Rend un niveau de l'arbre structurel réel (liste aplatie par `depth`) à partir
/// de l'index `i` : articles consécutifs en flux, sections en `<details>` ancrés
/// (`id = path`) avec lien « Lire » vers la vue-lecture. Renvoie `(vues, index du
/// premier item hors de ce niveau)`.
fn render_real_level(
    items: &[lj_dtos::TocNode],
    mut i: usize,
    depth: i32,
    code: &str,
    text: &str,
    juris: &str,
    date: Option<&str>,
) -> (Vec<AnyView>, usize) {
    let mut views: Vec<AnyView> = Vec::new();
    let mut run: Vec<&lj_dtos::TocNode> = Vec::new();
    while i < items.len() && items[i].depth == depth {
        let item = &items[i];
        if item.kind == "article" {
            run.push(item);
            i += 1;
            continue;
        }
        if !run.is_empty() {
            views.push(real_article_flow(std::mem::take(&mut run), text, date));
        }
        let article_count = subtree_article_count(items, i + 1, depth);
        let (children, next) = render_real_level(items, i + 1, depth + 1, code, text, juris, date);
        let path = item.path.clone();
        let lire = path.as_ref().map(|path| match date {
            Some(d) => format!("{text}/{path}?date={d}"),
            None => format!("{text}/{path}"),
        });
        // Division lisible sur place : même borne que la vue-lecture intégrale des textes
        // courts.
        let inline = path
            .clone()
            .filter(|_| article_count > 0 && article_count <= INLINE_READING_MAX)
            .map(|path| InlineRead {
                code: code.to_string(),
                text: text.to_string(),
                juris: juris.to_string(),
                path,
                date: date.map(str::to_string),
            });
        views.push(section_details(
            item.label.clone(),
            depth == 1,
            article_count,
            path,
            lire,
            inline,
            children,
        ));
        i = next;
    }
    if !run.is_empty() {
        views.push(real_article_flow(run, text, date));
    }
    (views, i)
}

/// Flux d'articles consécutifs d'une division de l'arbre réel : chips liées
/// sur la clé canonique, articles abrogés barrés.
fn real_article_flow(items: Vec<&lj_dtos::TocNode>, text: &str, date: Option<&str>) -> AnyView {
    let links = items
        .into_iter()
        .map(|item| {
            let num_key = item.num_key.clone().unwrap_or_default();
            let label = format_article_num(&item.label);
            article_chip(text, num_key, label, item.etat != "VIGUEUR", date)
        })
        .collect_view();
    view! { <div class="flex flex-wrap gap-1.5 py-2 pl-2">{links}</div> }.into_any()
}

/// Chip d'article du sommaire : numéro en petite pastille bordée, abrogé barré.
/// Hover card d'article : le texte se lit au survol, sans naviguer. `<a>` natif
/// plutôt que le `<A>` routeur : un gros code en aligne des milliers, on épargne le
/// tracking de route par lien.
fn article_chip(
    text: &str,
    num_key: String,
    label: String,
    abrogated: bool,
    date: Option<&str>,
) -> AnyView {
    use crate::components::hover_preview::{preview_kind, HoverPreview};
    let cls = if abrogated {
        "rounded-md border border-[var(--color-rule)] px-2 py-1 text-[13px] leading-none tabular-nums text-[var(--color-ink-subtle)] line-through no-underline transition-colors hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]"
    } else {
        "rounded-md border border-[var(--color-rule)] px-2 py-1 text-[13px] leading-none tabular-nums text-[var(--color-ink-muted)] no-underline transition-colors hover:border-[var(--color-accent)] hover:text-[var(--color-accent)]"
    };
    // Chronolégi : le lien et la hover card portent la date de consultation.
    let href = match date {
        Some(d) => format!("{text}/{num_key}/{d}"),
        None => format!("{text}/{num_key}"),
    };
    let lien = view! {
        <a href=href.clone() class=cls>
            {label}
        </a>
    };
    match preview_kind(&href, None) {
        Some(kind) => view! { <HoverPreview kind=kind>{lien}</HoverPreview> }.into_any(),
        None => lien.into_any(),
    }
}

/// Nœud de l'arbre de sommaire : une division (titre + enfants) ou un article.
#[derive(Debug, PartialEq, Eq)]
enum TocNode {
    Division {
        title: String,
        children: Vec<TocNode>,
    },
    Article(TocEntry),
}

/// Reconstruit l'arbre depuis les `title_path` (« A > B > C »). Les articles sans
/// chemin sont rattachés à la racine, dans l'ordre d'arrivée (qui suit l'ordre de
/// position du code).
fn build_toc_tree(entries: Vec<TocEntry>) -> Vec<TocNode> {
    let mut roots: Vec<TocNode> = Vec::new();
    for entry in entries {
        let segments: Vec<String> = entry
            .title_path
            .as_deref()
            .map(|p| {
                p.split(" > ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        insert_entry(&mut roots, &segments, entry);
    }
    roots
}

/// Insère un article sous le chemin de divisions `segments`, créant les divisions
/// manquantes. Chemin vide ⇒ article en racine. Une division existante de même
/// titre est réutilisée où qu'elle soit parmi ses sœurs (pas seulement la dernière
/// insérée) : les articles d'une même division n'arrivent pas forcément groupés
/// (`position` NULL ⇒ tri `num_key` qui entrelace les divisions).
fn insert_entry(level: &mut Vec<TocNode>, segments: &[String], entry: TocEntry) {
    let Some((head, rest)) = segments.split_first() else {
        level.push(TocNode::Article(entry));
        return;
    };
    if let Some(TocNode::Division { children, .. }) = level
        .iter_mut()
        .find(|n| matches!(n, TocNode::Division { title, .. } if title == head))
    {
        insert_entry(children, rest, entry);
        return;
    }
    let mut children = Vec::new();
    insert_entry(&mut children, rest, entry);
    level.push(TocNode::Division {
        title: head.clone(),
        children,
    });
}

/// Nombre d'articles (récursif) d'une liste de nœuds du sommaire `title_path`.
fn division_article_count(nodes: &[TocNode]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            TocNode::Article(_) => 1,
            TocNode::Division { children, .. } => division_article_count(children),
        })
        .sum()
}

/// Rend une liste de nœuds : divisions repliables, articles en feuilles. Les
/// divisions racines (parties) sont dépliées d'office. Les articles consécutifs
/// d'une même division coulent en chips.
fn render_nodes(nodes: &[TocNode], text: &str, depth: usize, date: Option<&str>) -> AnyView {
    let mut views: Vec<AnyView> = Vec::new();
    let mut run: Vec<&TocEntry> = Vec::new();
    for node in nodes {
        match node {
            TocNode::Article(entry) => run.push(entry),
            TocNode::Division { title, children } => {
                if !run.is_empty() {
                    views.push(article_flow(std::mem::take(&mut run), text, date));
                }
                let inner = vec![render_nodes(children, text, depth + 1, date)];
                views.push(section_details(
                    title.clone(),
                    depth == 0,
                    division_article_count(children),
                    None,
                    None,
                    // `title_path` table of contents: no path, no reading view.
                    None,
                    inner,
                ));
            }
        }
    }
    if !run.is_empty() {
        views.push(article_flow(run, text, date));
    }
    view! { {views} }.into_any()
}

/// Flux d'articles d'une division : chips liées, séparées par l'espace.
fn article_flow(entries: Vec<&TocEntry>, text: &str, date: Option<&str>) -> AnyView {
    let links = entries
        .into_iter()
        .map(|entry| {
            // Chip sur la clé canonique (`numKey`), résolue en lookup exact.
            let label = format_article_num(&entry.num);
            article_chip(
                text,
                entry.num_key.clone(),
                label,
                entry.status != "VIGUEUR" || entry.expired,
                date,
            )
        })
        .collect_view();
    view! { <div class="flex flex-wrap gap-1.5 py-2 pl-2">{links}</div> }.into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn art(num: &str, path: Option<&str>) -> TocEntry {
        TocEntry {
            num: num.to_string(),
            num_key: num.to_string(),
            title_path: path.map(str::to_string),
            status: "VIGUEUR".to_string(),
            expired: false,
        }
    }

    fn div(title: &str, children: Vec<TocNode>) -> TocNode {
        TocNode::Division {
            title: title.to_string(),
            children,
        }
    }

    /// Articles d'une même division arrivant **non contigus** (cas `position` NULL, tri
    /// `num_key` lexical entrelaçant les divisions) : l'arbre doit les regrouper sous
    /// une division unique.
    #[test]
    fn groups_non_contiguous_divisions() {
        let entries = vec![
            art("1", Some("Livre I > Titre I")),
            art("100", Some("Livre II")),
            art("2", Some("Livre I > Titre I")),
            art("10", Some("Livre I > Titre II")),
        ];
        let tree = build_toc_tree(entries);
        assert_eq!(
            tree,
            vec![
                div(
                    "Livre I",
                    vec![
                        div(
                            "Titre I",
                            vec![
                                TocNode::Article(art("1", Some("Livre I > Titre I"))),
                                TocNode::Article(art("2", Some("Livre I > Titre I")))
                            ]
                        ),
                        div(
                            "Titre II",
                            vec![TocNode::Article(art("10", Some("Livre I > Titre II")))]
                        ),
                    ],
                ),
                div(
                    "Livre II",
                    vec![TocNode::Article(art("100", Some("Livre II")))]
                ),
            ]
        );
    }

    /// Articles sans chemin (cas `title_path` NULL, codes étrangers ordonnés par
    /// `position`) restent à la racine, dans l'ordre d'arrivée.
    #[test]
    fn pathless_articles_stay_at_root() {
        let entries = vec![art("1", None), art("2", None)];
        let tree = build_toc_tree(entries);
        assert_eq!(
            tree,
            vec![
                TocNode::Article(art("1", None)),
                TocNode::Article(art("2", None)),
            ]
        );
    }
}
