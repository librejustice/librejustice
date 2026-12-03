//! Corps structuré de la décision (sections + paragraphes) + toolbar flottante
//! de sélection de texte.
use std::ops::Range;

use leptos::prelude::*;
use lj_dtos::DecisionDetail;
use lj_textsearch::highlight::Highlight;

use crate::components::decision::amount_marks::{self, Amount};
use crate::components::decision::selection::{SelState, SelectionToolbar};
use crate::components::decision_bar::use_decision_bar;
use crate::components::search::compact_search::highlight::CitedParagraph;
use crate::pages::decision_page::reference::build_decision_references;
use crate::pages::decision_page::sections::RenderSection;

/// What the search matched in each paragraph of a section, in codepoints.
pub type SectionHits = Vec<Vec<Range<usize>>>;

/// The marks the decision was opened with, section by section: a search's terms, or
/// the amounts a point of the bodily-injury survey was read from.
#[derive(Clone, Copy)]
pub struct OpenedMarks {
    pub hits: Memo<Vec<SectionHits>>,
    /// The rank of the mark the page scrolls to, for the amounts alone.
    pub landing: Memo<Option<usize>>,
}

/// They come after mount, on the client alone: the server renders no mark, and
/// hydration finds the same tree before the marks come.
pub fn use_opened_marks(detail: &DecisionDetail, sections: &[RenderSection]) -> OpenedMarks {
    let path = lj_dtos::decision_path(
        detail.jurisdiction_type,
        detail.jurisdiction_code.as_deref(),
        &detail.id,
    );
    let bar = use_decision_bar();
    let query = Memo::new(move |_| {
        bar.with(|b| {
            b.as_ref()
                .filter(|b| b.path == path)
                .and_then(|b| b.from_search.as_ref()?.highlight.clone())
        })
    });
    let amounts = RwSignal::new(Vec::<Amount>::new());
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let hash = window().location().hash().unwrap_or_default();
        amounts.set(amount_marks::parse(&hash));
    });
    let texts: Vec<Vec<String>> = sections.iter().map(|s| s.paragraphs.clone()).collect();
    let hits = Memo::new(move |_| {
        let highlight = query.get().map(|q| Highlight::parse(&q));
        let amounts = amounts.get();
        if highlight.is_none() && amounts.is_empty() {
            return Vec::new();
        }
        texts
            .iter()
            .map(|section| {
                section
                    .iter()
                    .map(|p| {
                        let mut ranges = highlight.as_ref().map(|h| h.marks(p)).unwrap_or_default();
                        ranges.extend(amount_marks::marks(p, &amounts));
                        merged(ranges)
                    })
                    .collect()
            })
            .collect()
    });
    let ids: Vec<String> = sections.iter().map(|s| s.id.clone()).collect();
    let landing = Memo::new(move |_| {
        if amounts.read().is_empty() {
            return None;
        }
        hits.with(|h| amount_marks::landing(&ids, h))
    });
    OpenedMarks { hits, landing }
}

fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

#[component]
pub fn DecisionBody(
    detail: DecisionDetail,
    sections: Vec<RenderSection>,
    marks: OpenedMarks,
) -> impl IntoView {
    let OpenedMarks { hits, landing } = marks;
    let has_paragraphs = sections.iter().any(|s| !s.paragraphs.is_empty());

    if !has_paragraphs {
        return view! {
            <p class="text-sm italic text-[var(--color-ink-subtle)]">
                {crate::i18n::use_ui().decision.full_text_missing}
            </p>
        }
        .into_any();
    }

    let references = StoredValue::new(build_decision_references(&detail));
    // Date de lecture propagée aux hover cards d'articles : elles servent la
    // version en vigueur à la date de la décision.
    let at_date = detail.date_lecture.clone();
    let article_ref = NodeRef::<leptos::html::Article>::new();
    let selection_state: RwSignal<Option<SelState>> = RwSignal::new(None);

    #[cfg(feature = "hydrate")]
    crate::components::decision::selection::watch_selection(article_ref, selection_state);
    #[cfg(feature = "hydrate")]
    scroll_to_landing(article_ref, landing);
    #[cfg(not(feature = "hydrate"))]
    let _ = landing;

    let lang = detail.lang.clone();
    let dir = crate::components::ui::text_direction(lang.as_deref());
    let sections = StoredValue::new(sections);
    let body = move || {
        let mut hits = hits.get().into_iter();
        sections.with_value(|sections| {
            sections
                .iter()
                .map(|section| {
                    let at_date = at_date.clone();
                    let mut paragraph_hits = hits.next().unwrap_or_default().into_iter();
                    let paragraphs_view = section
                        .paragraphs
                        .iter()
                        .zip(&section.paragraph_spans)
                        .map(|(p, spans)| {
                            view! {
                                <CitedParagraph
                                    text=p.clone()
                                    spans=spans.clone()
                                    at_date=at_date.clone()
                                    hits=paragraph_hits.next().unwrap_or_default()
                                />
                            }
                        })
                        .collect_view();
                    // One wordless break, on the first moyens section alone: the court
                    // heads its own later branches.
                    let rule = (section.id == "moyens").then(|| {
                        view! {
                            <div class="mt-10 mb-6 h-px bg-[var(--color-rule)]" aria-hidden="true" />
                        }
                    });
                    // Cible d'ancre : `scroll-mt-20` (scroll-margin-top 80px) décale
                    // l'atterrissage du jump natif #hash sous la top-bar sticky.
                    view! {
                        <section aria-label=section.title.clone()>
                            <div id=section.id.clone() class="scroll-mt-20" aria-hidden="true" />
                            {rule}
                            {paragraphs_view}
                        </section>
                    }
                })
                .collect_view()
        })
    };

    view! {
        <article node_ref=article_ref lang=lang dir=dir class="prose-decision">
            {body}
        </article>
        <Show when=move || selection_state.get().is_some()>
            {move || {
                let state = selection_state.get().expect("présence garantie par `when`");
                view! {
                    <SelectionToolbar
                        state=state
                        reference=Some(references.get_value().full)
                        selection_state=selection_state
                    />
                }
            }}
        </Show>
    }
    .into_any()
}

/// Brings the landing mark to the middle of the screen once, when its marks are drawn.
#[cfg(feature = "hydrate")]
fn scroll_to_landing(article: NodeRef<leptos::html::Article>, landing: Memo<Option<usize>>) {
    let done = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(rank) = landing.get() else {
            return;
        };
        if done.get_value() {
            return;
        }
        done.set_value(true);
        request_animation_frame(move || {
            let Some(article) = article.get_untracked() else {
                return;
            };
            let marks = article.get_elements_by_tag_name("mark");
            let mark = (0..marks.length())
                .filter_map(|i| marks.item(i))
                .filter(|m| m.has_attribute("data-hit"))
                .nth(rank);
            if let Some(mark) = mark {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Center);
                mark.scroll_into_view_with_scroll_into_view_options(&options);
            }
        });
    });
}
