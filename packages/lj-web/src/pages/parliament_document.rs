//! A parliamentary document at `/norm/fr/{slug}`: its facts, then its passages, each at `#p{rank}`.

use leptos::prelude::*;
use leptos_meta::{Meta, Title};
use lj_dtos::ParliamentDocument;

use crate::components::search::journal_results::numeric_date;
use crate::pages::journals_page::Fait;

#[component]
pub fn ParliamentDocumentView(doc: ParliamentDocument) -> impl IntoView {
    let ui = &crate::i18n::use_ui().norm;
    let dates = &crate::i18n::use_ui().dates;
    let summary = crate::i18n::use_ui().decision.summary;
    let canonical = lj_vocab::norm_path("FR", &doc.slug);
    let description = doc.analysis.clone().unwrap_or_else(|| doc.title.clone());
    let mut heading: Option<String> = None;
    let passages = doc
        .passages
        .into_iter()
        .map(|p| {
            let opens = p.heading.is_some() && p.heading != heading;
            if opens {
                heading = p.heading.clone();
            }
            let body = if p.text.is_empty() {
                ().into_any()
            } else if p.speakers.is_empty() {
                view! {
                    <div class="whitespace-pre-line text-base leading-relaxed text-[var(--color-ink)]">
                        {p.text}
                    </div>
                }
                .into_any()
            } else {
                speeches(&p.text, &p.speakers)
                    .into_iter()
                    .map(|speech| view! {
                        <div class="flex flex-col gap-1">
                            {speech.speaker.map(|name| view! {
                                <p class="font-sans text-sm">
                                    <span class="font-semibold text-[var(--color-ink)]">{name}</span>
                                    {speech.quality.map(|q| view! {
                                        <span class="text-[var(--color-ink-muted)]">{format!(", {q}")}</span>
                                    })}
                                </p>
                            })}
                            <div class="whitespace-pre-line text-base leading-relaxed text-[var(--color-ink)]">
                                {speech.text}
                            </div>
                        </div>
                    })
                    .collect_view()
                    .into_any()
            };
            view! {
                <section id=format!("p{}", p.rank) class="flex min-w-0 scroll-mt-20 flex-col gap-4">
                    {opens.then(|| heading_view(p.heading.clone().unwrap_or_default(), p.depth))}
                    {p.label.map(|label| view! {
                        <h3 class="font-sans text-sm text-[var(--color-ink-muted)]">{label}</h3>
                    })}
                    {body}
                </section>
            }
        })
        .collect_view();

    view! {
        <Title text=format!("{} - LibreJustice", doc.title) />
        <Meta name="description" content=description />
        <crate::seo::Canonical href=canonical />

        <div class="mx-auto flex w-full max-w-3xl flex-1 flex-col gap-8 px-4 py-12 sm:px-6 lg:px-8">
            <header class="flex flex-col gap-3">
                <p class="text-sm text-[var(--color-ink-muted)]">{doc.chamber_name.clone()}</p>
                <h1 class="font-sans text-2xl text-[var(--color-ink)]">{doc.title.clone()}</h1>
            </header>

            <section
                aria-label=summary
                class="rounded-lg border border-[var(--color-rule)] bg-[var(--color-vellum)]/40 p-6"
            >
            <h2 class="font-sans text-base text-[var(--color-ink)]">{summary}</h2>
            <dl class="mt-4 grid grid-cols-1 gap-x-8 gap-y-3 sm:grid-cols-2">
                <Fait terme=ui.fact_nature valeur=doc.kind_label />
                <Fait terme=ui.fact_issuer valeur=doc.chamber_name />
                {doc
                    .dated
                    .as_deref()
                    .and_then(|d| numeric_date(dates, d))
                    .map(|d| view! { <Fait terme=ui.fact_text_date valeur=d /> })}
                {(!doc.authors.is_empty()).then(|| view! {
                    <Fait terme=ui.fact_authors valeur=doc.authors.join(" ; ") />
                })}
                {doc.fate.map(|f| view! { <Fait terme=ui.fact_fate valeur=f /> })}
                {doc.dossier.map(|d| match d.href {
                    Some(href) => view! { <Fait terme=ui.fact_dossier valeur=d.label lien=href /> }.into_any(),
                    None => view! { <Fait terme=ui.fact_dossier valeur=d.label /> }.into_any(),
                })}
            </dl>
            </section>

            <div class="flex flex-col gap-4">{passages}</div>

            <ul class="flex flex-col gap-2 text-sm">
                {doc.law.map(|law| view! {
                    <li>
                        {ui.law_of_dossier}
                        <a href=law.href.unwrap_or_default() class="underline underline-offset-4">{law.label}</a>
                    </li>
                })}
                {doc.source_url.map(|href| view! {
                    <li>
                        <a href=href rel="noopener" class="underline underline-offset-4">{ui.see_official}</a>
                    </li>
                })}
            </ul>
        </div>
    }
}

/// A heading sized by its depth; one the chamber prints in capitals is set a step smaller, spaced.
fn heading_view(heading: String, depth: u8) -> impl IntoView {
    let capitals = !heading.chars().any(char::is_lowercase);
    let size = match (depth, capitals) {
        (1, false) => "mt-6 text-lg",
        (1, true) | (2, false) => "mt-4 text-base font-semibold",
        (2, true) | (3, false) => "mt-3 text-base",
        _ => "mt-2 text-sm font-semibold",
    };
    let spacing = if capitals { " tracking-wide" } else { "" };
    let class = format!("font-sans text-[var(--color-ink)] {size}{spacing}");
    match depth {
        1 => view! { <h2 class=class>{heading}</h2> }.into_any(),
        2 => view! { <h3 class=class>{heading}</h3> }.into_any(),
        3 => view! { <h4 class=class>{heading}</h4> }.into_any(),
        _ => view! { <h5 class=class>{heading}</h5> }.into_any(),
    }
}

/// One speech of a sitting: its speaker and the quality the record prints, none for the lines
/// before the first speaker.
#[derive(Debug, PartialEq)]
struct Speech {
    speaker: Option<String>,
    quality: Option<String>,
    text: String,
}

/// A sitting's text cut at each line that opens with a listed speaker.
fn speeches(text: &str, speakers: &[String]) -> Vec<Speech> {
    let mut out: Vec<Speech> = Vec::new();
    for line in text.lines() {
        match (
            speakers.iter().find_map(|s| opening(line, s)),
            out.last_mut(),
        ) {
            (Some(speech), _) => out.push(speech),
            (None, Some(speech)) => {
                speech.text.push('\n');
                speech.text.push_str(line);
            }
            (None, None) => out.push(Speech {
                speaker: None,
                quality: None,
                text: line.to_string(),
            }),
        }
    }
    out
}

/// `line` as `name. text` or `name, quality. text`, a space allowed before the point or the comma.
fn opening(line: &str, name: &str) -> Option<Speech> {
    let rest = line.strip_prefix(name)?.trim_start_matches(' ');
    let (quality, text) = match rest.strip_prefix('.') {
        Some(text) => (None, text.trim_start()),
        None => {
            let rest = rest.strip_prefix(',')?;
            let end = rest.find(". ").filter(|&i| i <= 250)?;
            (Some(rest[..end].trim().to_string()), &rest[end + 2..])
        }
    };
    Some(Speech {
        speaker: Some(name.to_string()),
        quality,
        text: text.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sitting_is_cut_at_each_listed_speaker_with_the_quality_it_prints() {
        let speakers = [
            "M. le président".to_string(),
            "M. Laurent Panifous".to_string(),
        ];
        let text = "Ouverture.\nM. le président. La parole est au ministre.\nM. Laurent Panifous , ministre délégué. Merci.\nJe poursuis.\nM. le présidente. Rien.";
        let speech = |speaker: Option<&str>, quality: Option<&str>, text: &str| Speech {
            speaker: speaker.map(str::to_string),
            quality: quality.map(str::to_string),
            text: text.to_string(),
        };
        assert_eq!(
            speeches(text, &speakers),
            [
                speech(None, None, "Ouverture."),
                speech(Some("M. le président"), None, "La parole est au ministre."),
                speech(
                    Some("M. Laurent Panifous"),
                    Some("ministre délégué"),
                    "Merci.\nJe poursuis.\nM. le présidente. Rien."
                ),
            ]
        );
    }
}
