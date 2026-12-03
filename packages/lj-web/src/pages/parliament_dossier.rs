//! A legislative dossier at `/norm/fr/{slug}`: its facts, its procedure by stage, its documents.

use leptos::prelude::*;
use leptos_meta::{Meta, Title};
use leptos_router::components::A;
use lj_dtos::{LinkedTextRef, ParliamentDossier, ParliamentStep};

use crate::components::search::journal_results::numeric_date;
use crate::i18n::DatesUi;
use crate::pages::journals_page::Fait;

#[component]
pub fn ParliamentDossierView(dossier: ParliamentDossier) -> impl IntoView {
    let ui = &crate::i18n::use_ui().norm;
    let dates: &'static DatesUi = &crate::i18n::use_ui().dates;
    let summary = crate::i18n::use_ui().decision.summary;
    let canonical = lj_vocab::norm_path("FR", &dossier.slug);
    let description = format!(
        "{} : {}. {}.",
        dossier.kind_label, dossier.title, dossier.state_label
    );
    let day = move |d: &str| numeric_date(dates, d).unwrap_or_else(|| d.to_string());
    let state = match dossier.closed.as_deref() {
        Some(closed) => (ui.state_on)(&dossier.state_label, &day(closed)),
        None => dossier.state_label.clone(),
    };
    let filed = dossier.opened.as_deref().map(|d| match &dossier.opened_in {
        Some(chamber) => format!("{}, {chamber}", day(d)),
        None => day(d),
    });
    let stages = dossier
        .stages
        .into_iter()
        .map(|stage| {
            view! {
                <section class="flex flex-col gap-1">
                    <h2 class="font-sans text-lg text-[var(--color-ink)]">{stage.label}</h2>
                    {stage.people.map(|p| view! {
                        <p class="text-[13px] text-[var(--color-ink-muted)]">{p}</p>
                    })}
                    <ol class="mt-2 flex flex-col gap-3 border-l-2 border-[var(--color-rule)] pl-[18px]">
                        {stage.steps.into_iter().map(|s| line(s, dates)).collect_view()}
                    </ol>
                </section>
            }
        })
        .collect_view();
    let documents = (!dossier.documents.is_empty()).then(|| {
        let rows = dossier
            .documents
            .into_iter()
            .map(|d| {
                line(
                    ParliamentStep {
                        date: d.date.clone(),
                        until: None,
                        documents: vec![d],
                        note: None,
                    },
                    dates,
                )
            })
            .collect_view();
        view! {
            <section class="flex flex-col gap-1">
                <h2 class="font-sans text-lg text-[var(--color-ink)]">{ui.dossier_documents}</h2>
                <ol class="mt-2 flex flex-col gap-3 border-l-2 border-[var(--color-rule)] pl-[18px]">
                    {rows}
                </ol>
            </section>
        }
    });

    view! {
        <Title text=format!("{} : {} - LibreJustice", ui.fact_dossier, dossier.title) />
        <Meta name="description" content=description />
        <crate::seo::Canonical href=canonical />

        <div class="mx-auto flex w-full max-w-3xl flex-1 flex-col gap-8 px-4 py-12 sm:px-6 lg:px-8">
            <header class="flex flex-col gap-3">
                <p class="text-sm text-[var(--color-ink-muted)]">{ui.fact_dossier}</p>
                <h1 class="font-sans text-2xl text-[var(--color-ink)]">{dossier.title.clone()}</h1>
            </header>

            <section
                aria-label=summary
                class="rounded-lg border border-[var(--color-rule)] bg-[var(--color-vellum)]/40 p-6"
            >
                <h2 class="font-sans text-base text-[var(--color-ink)]">{summary}</h2>
                <dl class="mt-4 grid grid-cols-1 gap-x-8 gap-y-3 sm:grid-cols-2">
                    <Fait terme=ui.fact_nature valeur=dossier.kind_label />
                    <Fait terme=ui.fact_state valeur=state />
                    {filed.map(|f| view! { <Fait terme=ui.fact_filed valeur=f /> })}
                    {dossier.period.map(|p| view! { <Fait terme=ui.fact_period valeur=p /> })}
                    {dossier.law.map(|law| view! {
                        <div class="sm:col-span-2">
                            {match law.href {
                                Some(href) => view! { <Fait terme=ui.fact_law valeur=law.label lien=href /> }.into_any(),
                                None => view! { <Fait terme=ui.fact_law valeur=law.label /> }.into_any(),
                            }}
                        </div>
                    })}
                </dl>
            </section>

            {stages}
            {documents}
        </div>
    }
}

/// A line of the procedure: its day or months, its documents joined, what it says beside them.
fn line(step: ParliamentStep, dates: &'static DatesUi) -> impl IntoView {
    let when = match (step.date.as_deref(), step.until.as_deref()) {
        (Some(from), Some(to)) => months(dates, from, to),
        (Some(d), None) => numeric_date(dates, d),
        _ => None,
    };
    let has_documents = !step.documents.is_empty();
    let documents = step
        .documents
        .into_iter()
        .enumerate()
        .map(|(i, d)| view! { {(i > 0).then_some(" et ")}{link(d)} })
        .collect_view();
    let note = step.note.map(|n| match has_documents {
        true => view! {
            <span class="text-[13px] text-[var(--color-ink-muted)]">{format!(" ({n})")}</span>
        }
        .into_any(),
        false => n.into_any(),
    });
    view! {
        <li class="relative flex flex-wrap gap-x-3 text-[15px] leading-normal text-[var(--color-ink)] before:absolute before:-left-[24px] before:top-[7px] before:size-2 before:rounded-full before:bg-[var(--color-bordeaux)]">
            <span class="min-w-[112px] text-[13px] tabular-nums leading-6 text-[var(--color-ink-muted)]">{when}</span>
            <span class="min-w-0 flex-1">{documents}{note}</span>
        </li>
    }
}

/// `juin 2026`, `févr.-mars 2025`, `déc. 2025-janv. 2026`.
fn months(dates: &DatesUi, from: &str, to: &str) -> Option<String> {
    let ((y1, m1), (y2, m2)) = (month(dates, from)?, month(dates, to)?);
    Some(match (y1 == y2, m1 == m2) {
        (true, true) => format!("{m1} {y1}"),
        (true, false) => format!("{m1}-{m2} {y1}"),
        _ => format!("{m1} {y1}-{m2} {y2}"),
    })
}

/// An ISO day's year and short month name.
fn month<'a>(dates: &DatesUi, day: &'a str) -> Option<(&'a str, &'static str)> {
    let m: usize = day.get(5..7)?.parse().ok()?;
    Some((day.get(..4)?, *dates.months_short.get(m.checked_sub(1)?)?))
}

fn link(d: LinkedTextRef) -> AnyView {
    match d.href {
        Some(href) => view! {
            <A href=href attr:class="underline underline-offset-4 hover:text-[var(--color-accent)]">
                {d.label}
            </A>
        }
        .into_any(),
        None => d.label.into_any(),
    }
}
