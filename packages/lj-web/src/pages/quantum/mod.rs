//! The bodily-injury survey: its address for the permanent functional deficit, one address
//! under it for each other head of damage.

mod model;
mod stats;

use leptos::either::{Either, EitherOf3};
use leptos::prelude::*;
use leptos_meta::{Meta, Title};
use leptos_router::components::A;
use leptos_router::hooks::use_params_map;
use lj_dtos::{QuantumHeadResponse, QUANTUM_HEADS};

use crate::api::{ApiClient, Failure};
use crate::components::own_page_description;
use crate::components::ui::pill::pill_classes;
use crate::components::ui::{DropdownSelect, SelectOption};
use crate::helpers::group_thousands;
use crate::i18n::{use_reader_lang, use_ui, AxisCopy, QuantumUi};
use crate::pages::juridictions_page::{set_cache_control, HubError, HubSkeleton};
use crate::pages::law_page::data::{sendable, PageError};
use crate::pages::NotFound;

use model::{Dim, Filters, Layout, Slot, LEVELS, REGIMES, SLOTS};
use stats::{Group, Summary};

pub const PAGE_PATH: &str = "/fr/quantum";

/// The address of a head's view.
pub fn head_path(poste: &str) -> String {
    match poste {
        "DFP" => PAGE_PATH.to_string(),
        p => format!("{PAGE_PATH}/{}", p.to_ascii_lowercase()),
    }
}

/// The head a view's address names: none for the DFP, its code in lower case otherwise.
fn head_of(segment: Option<&str>) -> Option<String> {
    let poste = match segment {
        None => return Some("DFP".to_string()),
        Some(s) if s.bytes().all(|b| b.is_ascii_lowercase()) => s.to_ascii_uppercase(),
        Some(_) => return None,
    };
    (poste != "DFP" && QUANTUM_HEADS.contains(&poste.as_str())).then_some(poste)
}

#[component]
pub fn QuantumPage() -> impl IntoView {
    own_page_description();
    let params = use_params_map();
    let head = Resource::new_blocking(
        move || params.get().get("poste"),
        |segment| {
            sendable(async move {
                let Some(poste) = head_of(segment.as_deref()) else {
                    return Err(PageError {
                        status: 404,
                        failure: Failure::Said(String::new()),
                    });
                };
                ApiClient::from_context()
                    .fetch_quantum_head(&poste)
                    .await
                    .map_err(PageError::from)
            })
        },
    );

    view! {
        <Suspense fallback=HubSkeleton>
            {move || Suspend::new(async move {
                match head.await {
                    Ok(head) => {
                        crate::pages::cache_public_5_min();
                        EitherOf3::A(view! { <QuantumLoaded head=head /> })
                    }
                    Err(err) if err.status == 404 => EitherOf3::B(view! { <NotFound /> }),
                    Err(err) => {
                        set_cache_control(err.status);
                        EitherOf3::C(view! { <HubError err=err /> })
                    }
                }
            })}
        </Suspense>
    }
}

#[component]
fn QuantumLoaded(head: QuantumHeadResponse) -> impl IntoView {
    let all = use_ui();
    let ui = &all.quantum;
    let lang = use_reader_lang();
    let poste = head.poste.clone();
    let copy = (ui.head)(&poste);
    let (dims, first_axis, first_colour) = model::choices(&poste);
    let url = crate::site::web_url(&head_path(&poste));
    let title = format!("{} · {}", copy.label, ui.title);

    let axis = RwSignal::new(first_axis);
    let colour = RwSignal::new(first_colour);
    let filters = RwSignal::new(Filters::all(&head));
    let width = RwSignal::new(1100.0_f64);
    let hovered = RwSignal::new(None::<Hover>);
    let present_levels: Vec<&'static str> = LEVELS
        .into_iter()
        .filter(|l| head.decisions.iter().any(|d| d.level == *l))
        .collect();
    let (first_year, last_year) = (head.first_year, head.last_year);
    let n = |v: u32| group_thousands(&all.numbers, i64::from(v));
    let figures = [
        (n(head.total_rows), ui.sums),
        (n(head.total_decisions), ui.decisions),
        ((ui.span)(first_year, last_year), ui.years),
        (QUANTUM_HEADS.len().to_string(), ui.heads),
    ];
    let tabs = head
        .heads
        .iter()
        .map(|count| {
            view! {
                <HeadTab
                    label=(ui.head)(&count.poste).label
                    rows=count.rows
                    href=lang.path(&head_path(&count.poste))
                    selected=count.poste == poste
                />
            }
        })
        .collect_view();
    let head = StoredValue::new(head);

    let shown = Memo::new(move |_| head.with_value(|h| model::shown(h, &filters.read())));
    let layout = Memo::new(move |_| {
        head.with_value(|h| model::layout(h, &shown.read(), axis.get(), colour.get(), width.get()))
    });

    let figure = NodeRef::<leptos::html::Div>::new();
    #[cfg(feature = "hydrate")]
    {
        let measure = move || {
            if let Some(Some(el)) = figure.try_get_untracked() {
                let w = f64::from(el.client_width());
                if w > 0.0 {
                    width.try_set(w.min(1100.0));
                }
            }
        };
        Effect::new(move |_| {
            if figure.get().is_some() {
                measure();
            }
        });
        let handle = window_event_listener(leptos::ev::resize, move |_| measure());
        on_cleanup(move || handle.remove());
    }

    view! {
        <Title text=title />
        <Meta name="description" content=ui.description />
        <crate::seo::Canonical href=url />

        <div class="mx-auto flex w-full max-w-6xl flex-1 flex-col px-4 py-10 sm:px-6 lg:px-8">
            <header class="flex flex-col gap-3">
                <p class="text-xs uppercase tracking-[0.2em] text-[var(--color-ink-subtle)]">{ui.eyebrow}</p>
                <h1 class="max-w-3xl text-balance font-sans text-3xl tracking-[-0.015em] text-[var(--color-ink)] sm:text-4xl">
                    {ui.heading}
                </h1>
                <p class="max-w-3xl text-[var(--color-ink-muted)]">{ui.lead}</p>
                <dl class="mt-3 flex flex-wrap gap-x-10 gap-y-3">
                    {figures
                        .into_iter()
                        .map(|(value, label)| view! { <Figure value=value label=label /> })
                        .collect_view()}
                </dl>
                <details class="mt-2 max-w-3xl text-sm text-[var(--color-ink-muted)]">
                    <summary class="cursor-pointer text-[var(--color-accent)]">{ui.method_summary}</summary>
                    {ui.method.iter().map(|p| view! { <p class="mt-2">{*p}</p> }).collect_view()}
                </details>
            </header>

            <nav class="mt-8 flex flex-wrap gap-x-1 border-b border-[var(--color-rule)]" aria-label=ui.heads>
                {tabs}
            </nav>

            <Controls
                dims=dims
                axis=axis
                colour=colour
                filters=filters
                levels=present_levels
                first_year=first_year
                last_year=last_year
            />

            <div node_ref=figure class="relative mt-5 w-full min-w-0">
                <Legend layout=layout colour=colour last_year=last_year />
                <Chart layout=layout head=head hovered=hovered axis_title=copy.axis axis=axis />
                <Tip head=head hovered=hovered />
                <p class="mt-2 text-sm text-[var(--color-ink-muted)]">
                    {move || {
                        let named = dim_named(ui, axis.get());
                        (ui.coverage)(shown.read().len() as u32, layout.read().placed, named)
                    }}
                </p>
            </div>

            <Distribution head=head shown=shown axis=axis />
        </div>
    }
}

#[component]
fn HeadTab(label: &'static str, rows: u32, href: String, selected: bool) -> impl IntoView {
    let numbers = &use_ui().numbers;
    let class = if selected {
        "-mb-px border-b-2 border-[var(--color-accent)] px-3 py-2.5 text-sm text-[var(--color-ink)]"
    } else {
        "-mb-px border-b-2 border-transparent px-3 py-2.5 text-sm text-[var(--color-ink-muted)] hover:text-[var(--color-ink)]"
    };
    view! {
        <A href=href attr:class=class attr:aria-current=selected.then_some("page")>
            {label}
            <span class="ml-1.5 text-[var(--color-ink-subtle)]">{group_thousands(numbers, i64::from(rows))}</span>
        </A>
    }
}

#[component]
fn Figure(value: String, label: &'static str) -> impl IntoView {
    view! {
        <div class="flex flex-col-reverse">
            <dt class="text-sm text-[var(--color-ink-subtle)]">{label}</dt>
            <dd class="text-2xl tracking-[-0.015em] text-[var(--color-ink)]">{value}</dd>
        </div>
    }
}

fn number_copy(ui: &'static QuantumUi, dim: Dim) -> Option<&'static AxisCopy> {
    match dim {
        Dim::Age => Some(&ui.age),
        Dim::Rate => Some(&ui.rate),
        Dim::Cotation => Some(&ui.cotation),
        Dim::Year => Some(&ui.year),
        _ => None,
    }
}

fn dim_label(ui: &'static QuantumUi, dim: Dim) -> &'static str {
    match dim {
        Dim::Sex => ui.sex_label,
        Dim::Regime => ui.regime_label,
        Dim::Level => ui.level_label,
        Dim::Order => ui.order_label,
        d => {
            number_copy(ui, d)
                .expect("every other variable is a number")
                .label
        }
    }
}

/// The variable in a sentence; a court and its order are always written.
fn dim_named(ui: &'static QuantumUi, dim: Dim) -> &'static str {
    match dim {
        Dim::Sex => ui.sex_named,
        Dim::Regime => ui.regime_named,
        d => number_copy(ui, d).map_or("", |c| c.named),
    }
}

fn dim_missing(ui: &'static QuantumUi, dim: Dim) -> &'static str {
    match dim {
        Dim::Sex => ui.sex_missing,
        Dim::Regime => ui.regime_missing,
        d => number_copy(ui, d).map_or(ui.unwritten, |c| c.missing),
    }
}

/// A group's name from its key: a band or a value of a number, a category, `short`
/// for a column of the chart.
fn group_label(ui: &'static QuantumUi, dim: Dim, key: i32, short: bool) -> String {
    let k = key as usize;
    match dim {
        Dim::Sex if key == 0 => ui.women.to_string(),
        Dim::Sex => ui.men.to_string(),
        Dim::Regime => match REGIMES.get(k) {
            None => ui.others.to_string(),
            Some(_) if short => ui.regime_short[k].to_string(),
            Some(r) => (ui.regime_name)(r).to_string(),
        },
        Dim::Level => {
            let (name, abbreviation) = (ui.level)(LEVELS[k]);
            if short { abbreviation } else { name }.to_string()
        }
        Dim::Order => ui.orders[k].to_string(),
        d => (number_copy(ui, d)
            .expect("every other variable is a number")
            .group)(key),
    }
}

/// A slot's name in the legend: a band of a number, a category, the rest, not written.
fn slot_label(ui: &'static QuantumUi, dim: Dim, slot: Slot, last_year: i16) -> String {
    match (dim, slot) {
        (_, Slot::Other) => ui.others.to_string(),
        (d, Slot::Unwritten) if d.numeric() => dim_missing(ui, d).to_string(),
        (_, Slot::Unwritten) => ui.unwritten.to_string(),
        (Dim::Rate, Slot::Category(i)) => ui.rate_bands[i].to_string(),
        (Dim::Age, Slot::Category(i)) => ui.age_bands[i].to_string(),
        (Dim::Cotation, Slot::Category(i)) => ui.cotation_bands[i].to_string(),
        (Dim::Year, Slot::Category(0)) => (ui.up_to_year)(last_year - 3),
        (Dim::Year, Slot::Category(i)) => (last_year - 3 + i as i16).to_string(),
        (d, Slot::Category(i)) => group_label(ui, d, i as i32, false),
    }
}

const SLOT_COLOURS: [&str; 5] = [
    "var(--color-series-1)",
    "var(--color-series-2)",
    "var(--color-series-3)",
    "var(--color-series-4)",
    "var(--color-series-other)",
];

const REGIME_CHOICES: [&str; 10] = [
    "badinter",
    "droit_commun",
    "faute_inexcusable",
    "medicale_faute",
    "medicale_solidarite",
    "nosocomiale",
    "fgti",
    "fiva",
    "civen",
    "gav",
];

#[component]
fn Controls(
    dims: &'static [Dim],
    axis: RwSignal<Dim>,
    colour: RwSignal<Dim>,
    filters: RwSignal<Filters>,
    levels: Vec<&'static str>,
    first_year: i16,
    last_year: i16,
) -> impl IntoView {
    let ui = &use_ui().quantum;
    let option = |value: &str, label: &str| SelectOption {
        value: value.to_string(),
        label: label.to_string(),
    };
    let dim_options: Vec<SelectOption> = dims
        .iter()
        .map(|d| option(d.code(), dim_label(ui, *d)))
        .collect();
    let colour_options = dim_options.clone();
    let years: Vec<SelectOption> = (first_year..=last_year)
        .map(|y| option(&y.to_string(), &y.to_string()))
        .collect();
    let years_from = years.clone();
    let regime_options: Vec<SelectOption> = std::iter::once(option("", ui.all))
        .chain(
            REGIME_CHOICES
                .iter()
                .map(|r| option(r, (ui.regime_name)(r))),
        )
        .chain(std::iter::once(option("-", ui.unwritten)))
        .collect();
    let sex_options = vec![
        option("", ui.all),
        option("F", ui.women),
        option("M", ui.men),
        option("-", ui.unwritten),
    ];

    let set_axis = Callback::new(move |code: String| {
        if let Some(&picked) = dims.iter().find(|d| d.code() == code) {
            let kept = model::partner(dims, picked, colour.get_untracked(), axis.get_untracked());
            colour.set(kept);
            axis.set(picked);
        }
    });
    let set_colour = Callback::new(move |code: String| {
        if let Some(&picked) = dims.iter().find(|d| d.code() == code) {
            let kept = model::partner(dims, picked, axis.get_untracked(), colour.get_untracked());
            axis.set(kept);
            colour.set(picked);
        }
    });
    let set_from = Callback::new(move |y: String| {
        if let Ok(y) = y.parse() {
            filters.update(|f| f.from = y);
        }
    });
    let set_to = Callback::new(move |y: String| {
        if let Ok(y) = y.parse() {
            filters.update(|f| f.to = y);
        }
    });
    let set_regime = Callback::new(move |r: String| filters.update(|f| f.regime = r));
    let set_sex = Callback::new(move |s: String| filters.update(|f| f.sex = s));

    view! {
        <div class="mt-5 flex flex-wrap items-end gap-x-5 gap-y-3 border-b border-[var(--color-rule)] pb-4">
            <Control label=ui.x_axis>
                <DropdownSelect
                    value=Signal::derive(move || axis.get().code().to_string())
                    on_change=set_axis
                    options=Signal::stored(dim_options)
                    aria_label=ui.x_axis
                />
            </Control>
            <Control label=ui.colour>
                <DropdownSelect
                    value=Signal::derive(move || colour.get().code().to_string())
                    on_change=set_colour
                    options=Signal::stored(colour_options)
                    aria_label=ui.colour
                />
            </Control>
            <Control label=ui.from>
                <DropdownSelect
                    value=Signal::derive(move || filters.read().from.to_string())
                    on_change=set_from
                    options=Signal::stored(years_from)
                    aria_label=ui.from
                />
            </Control>
            <Control label=ui.to>
                <DropdownSelect
                    value=Signal::derive(move || filters.read().to.to_string())
                    on_change=set_to
                    options=Signal::stored(years)
                    aria_label=ui.to
                />
            </Control>
            <Control label=ui.regime>
                <DropdownSelect
                    value=Signal::derive(move || filters.read().regime.clone())
                    on_change=set_regime
                    options=Signal::stored(regime_options)
                    aria_label=ui.regime
                />
            </Control>
            <Control label=ui.sex>
                <DropdownSelect
                    value=Signal::derive(move || filters.read().sex.clone())
                    on_change=set_sex
                    options=Signal::stored(sex_options)
                    aria_label=ui.sex
                />
            </Control>
            <Control label=ui.courts>
                <div class="flex flex-wrap gap-1.5">
                    {levels
                        .into_iter()
                        .map(|level| view! { <LevelChip level=level filters=filters /> })
                        .collect_view()}
                </div>
            </Control>
        </div>
    }
}

#[component]
fn Control(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <div class="flex min-w-0 flex-col gap-1">
            <span class="text-xs text-[var(--color-ink-subtle)]">{label}</span>
            {children()}
        </div>
    }
}

#[component]
fn LevelChip(level: &'static str, filters: RwSignal<Filters>) -> impl IntoView {
    let (name, short) = (use_ui().quantum.level)(level);
    let on = move || filters.read().levels.contains(&level);
    view! {
        <button
            type="button"
            title=name
            aria-pressed=move || on().to_string()
            class=move || pill_classes(on(), "h-7 px-2.5")
            on:click=move |_| {
                filters
                    .update(|f| match f.levels.iter().position(|l| *l == level) {
                        Some(i) => {
                            f.levels.remove(i);
                        }
                        None => f.levels.push(level),
                    })
            }
        >
            {short}
        </button>
    }
}

#[component]
fn Legend(layout: Memo<Layout>, colour: RwSignal<Dim>, last_year: i16) -> impl IntoView {
    let ui = &use_ui().quantum;
    view! {
        <div class="mb-2 flex flex-wrap items-center gap-x-5 gap-y-1.5 text-sm text-[var(--color-ink-muted)]">
            {move || {
                let counts = layout.read().counts;
                let colour = colour.get();
                (0..SLOTS)
                    .filter(|i| counts[*i] > 0)
                    .map(|i| {
                        let slot = match i {
                            4 => Slot::Other,
                            5 => Slot::Unwritten,
                            c => Slot::Category(c),
                        };
                        let label = slot_label(ui, colour, slot, last_year);
                        view! { <LegendKey series=slot label=label count=counts[i] /> }
                    })
                    .collect_view()
            }}
            <span class="flex flex-wrap gap-x-4 gap-y-1 text-[var(--color-ink-subtle)] sm:ml-auto">
                <span class="inline-flex items-center gap-1.5">
                    <i class="inline-block h-0 w-3.5 border-t-[2.4px] border-[var(--color-ink)]"></i>
                    {ui.median}
                </span>
                <span class="inline-flex items-center gap-1.5">
                    <i class="inline-block h-2.5 w-2.5 rounded-[2px] border border-[var(--color-ink)] bg-[color-mix(in_oklch,var(--color-ink)_10%,transparent)]"></i>
                    {ui.half}
                </span>
                <span class="inline-flex items-center gap-1.5">
                    <i class="inline-block h-3 w-0 border-l-[1.2px] border-[var(--color-ink)]"></i>
                    {ui.eight_in_ten}
                </span>
            </span>
        </div>
    }
}

#[component]
fn LegendKey(series: Slot, label: String, count: u32) -> impl IntoView {
    let numbers = &use_ui().numbers;
    let (class, style) = match series {
        Slot::Unwritten => (
            "inline-block h-2.5 w-2.5 rounded-full border-[1.5px] border-[var(--color-ink-subtle)]",
            String::new(),
        ),
        s => (
            "inline-block h-2.5 w-2.5 rounded-full",
            format!("background:{}", SLOT_COLOURS[s.index()]),
        ),
    };
    view! {
        <span class="inline-flex items-center gap-1.5">
            <i class=class style=style></i>
            {label}
            <span class="text-[var(--color-ink-subtle)]">{group_thousands(numbers, i64::from(count))}</span>
        </span>
    }
}

/// The point under the pointer, and where its card stands in the figure, in CSS pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Hover {
    point: usize,
    left: f64,
    top: f64,
}

#[component]
fn Chart(
    layout: Memo<Layout>,
    head: StoredValue<QuantumHeadResponse>,
    hovered: RwSignal<Option<Hover>>,
    axis_title: &'static str,
    axis: RwSignal<Dim>,
) -> impl IntoView {
    let ui = &use_ui().quantum;
    let svg = NodeRef::<leptos::svg::Svg>::new();

    #[cfg(feature = "hydrate")]
    let pointer = move |x: i32, y: i32| -> Option<Hover> {
        let el = svg.get_untracked()?;
        let rect = el.get_bounding_client_rect();
        let l = layout.read_untracked();
        let scale = l.width / rect.width();
        let (px, py) = (
            (f64::from(x) - rect.left()) * scale,
            (f64::from(y) - rect.top()) * scale,
        );
        let point = model::nearest(&l, px, py, 24.0 * scale)?;
        let parent = el.parent_element()?.get_bounding_client_rect();
        let (left, top) = (f64::from(x) - parent.left(), f64::from(y) - parent.top());
        let left = if left + 300.0 > parent.width() {
            (left - 300.0).max(0.0)
        } else {
            left + 16.0
        };
        Some(Hover {
            point,
            left,
            top: top + 12.0,
        })
    };
    let on_move = move |ev: leptos::ev::PointerEvent| {
        #[cfg(feature = "hydrate")]
        hovered.set(pointer(ev.client_x(), ev.client_y()));
        #[cfg(not(feature = "hydrate"))]
        let _ = ev;
    };
    let on_click = move |ev: leptos::ev::MouseEvent| {
        #[cfg(feature = "hydrate")]
        {
            let Some(hover) = pointer(ev.client_x(), ev.client_y()) else {
                hovered.set(None);
                return;
            };
            if hovered.get_untracked().map(|h| h.point) != Some(hover.point) {
                hovered.set(Some(hover));
                return;
            }
            let href = head.with_value(|h| decision_href(h, &h.points[hover.point]));
            if let (Some(window), Some(href)) = (web_sys::window(), href) {
                let _ = window.open_with_url_and_target_and_features(&href, "_blank", "noopener");
            }
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = (ev, head);
    };

    view! {
        <svg
            node_ref=svg
            class="block h-auto w-full touch-pan-y select-none"
            role="img"
            aria-label=ui.chart_title
            viewBox=move || layout.with(|l| format!("0 0 {} {}", l.width, l.height))
            on:pointermove=on_move
            on:pointerleave=move |_| hovered.set(None)
            on:click=on_click
        >
            {move || layout.with(|l| view! { <Plot layout=l.clone() axis_title=axis_title axis=axis.get() /> })}
            {move || {
                let at = hovered.get().and_then(|h| {
                    layout.with(|l| l.points.iter().find(|p| p.2 == h.point).map(|p| (p.0, p.1)))
                });
                let (cx, cy) = at.unwrap_or((-20.0, -20.0));
                view! { <circle cx=cx cy=cy r="6" fill="none" stroke="var(--color-ink)" stroke-width="2" /> }
            }}
        </svg>
    }
}

#[component]
fn Plot(layout: Layout, axis_title: &'static str, axis: Dim) -> impl IntoView {
    let ui = &use_ui().quantum;
    let tick = |v: f64| match number_copy(ui, axis) {
        Some(copy) => (copy.tick)(v),
        None => group_label(ui, axis, v as i32, true),
    };
    let l = &layout;
    let grid_right = l.strip.map_or(l.right, |(x0, w)| x0 + w);
    let grid = l
        .y_ticks
        .iter()
        .map(|t| {
            let major = t.value.log10().fract().abs() < 1e-9;
            view! { <YTick y=t.at left=l.left right=grid_right label=(ui.euros)(t.value) major=major /> }
        })
        .collect_view();
    let x_ticks = l
        .x_ticks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let y = l.bottom
                + if l.staggered && i % 2 == 1 {
                    30.0
                } else {
                    18.0
                };
            view! { <XTick x=t.at y=y label=tick(t.value) /> }
        })
        .collect_view();
    let strip = l.strip.map(|(x0, w)| {
        view! {
            <rect x=x0 y=l.top width=w height=l.bottom - l.top rx="4" fill="var(--color-vellum)" />
            <XTick x=x0 + w / 2.0 y=l.bottom + 18.0 label=ui.unwritten.to_string() />
        }
    });
    let dots = (0..SLOTS)
        .rev()
        .map(|i| view! { <Dots d=l.paths[i].clone() series=i /> })
        .collect_view();
    let boxes = l
        .boxes
        .iter()
        .map(|b| view! { <QuantileBox mark=b.clone() /> })
        .collect_view();
    view! {
        <g>
            {grid}
            {strip}
            {x_ticks}
            <text x="0" y="11" font-size="11" fill="var(--color-ink-muted)">{axis_title}</text>
            <text x=(l.left + l.right) / 2.0 y=l.height - 6.0 text-anchor="middle" font-size="11" fill="var(--color-ink-muted)">
                {dim_label(ui, axis)}
            </text>
            {dots}
            {boxes}
        </g>
    }
}

#[component]
fn YTick(y: f64, left: f64, right: f64, label: String, major: bool) -> impl IntoView {
    view! {
        <line
            x1=left
            x2=right
            y1=y
            y2=y
            stroke="var(--color-rule)"
            stroke-width=if major { "1" } else { "0.5" }
            stroke-dasharray=if major { "none" } else { "2 3" }
        />
        <text x=left - 8.0 y=y + 4.0 text-anchor="end" font-size="11" fill="var(--color-ink-subtle)">{label}</text>
    }
}

#[component]
fn XTick(x: f64, y: f64, label: String) -> impl IntoView {
    view! {
        <text x=x y=y text-anchor="middle" font-size="11" fill="var(--color-ink-subtle)">{label}</text>
    }
}

/// Every point of a slot in one path: a dot is a zero-length segment with a round cap.
#[component]
fn Dots(d: String, series: usize) -> impl IntoView {
    match series {
        s if s == SLOTS - 1 => Either::Left(view! {
            <path d=d.clone() fill="none" stroke="var(--color-ink-subtle)" stroke-opacity="0.6" stroke-width="5.2" stroke-linecap="round" />
            <path d=d fill="none" stroke="var(--color-parchment)" stroke-width="2.6" stroke-linecap="round" />
        }),
        s => Either::Right(view! {
            <path d=d fill="none" stroke=SLOT_COLOURS[s] stroke-opacity="0.5" stroke-width="5.2" stroke-linecap="round" />
        }),
    }
}

#[component]
fn QuantileBox(mark: model::BoxMark) -> impl IntoView {
    let b = mark;
    view! {
        <line x1=b.x x2=b.x y1=b.d1 y2=b.d9 stroke="var(--color-ink)" stroke-width="1.2" stroke-opacity="0.7" />
        <rect
            x=b.x - b.width / 2.0
            y=b.q3
            width=b.width
            height=(b.q1 - b.q3).max(1.0)
            rx="2"
            fill="var(--color-ink)"
            fill-opacity="0.1"
            stroke="var(--color-ink)"
            stroke-opacity="0.75"
        />
        <line
            x1=b.x - b.width / 2.0 - 3.0
            x2=b.x + b.width / 2.0 + 3.0
            y1=b.median
            y2=b.median
            stroke="var(--color-ink)"
            stroke-width="2.4"
        />
    }
}

#[cfg(feature = "hydrate")]
fn decision_href(head: &QuantumHeadResponse, p: &lj_dtos::QuantumPoint) -> Option<String> {
    let d = &head.decisions[p.decision as usize];
    let kind = lj_dtos::JurisdictionType::from_code(&d.level.to_ascii_uppercase())?;
    let written = std::iter::once(p.value).chain(p.amount).chain(p.monthly);
    Some(format!(
        "{}{}",
        lj_dtos::decision_path(kind, None, &d.id),
        crate::components::decision::amount_marks::fragment(written)
    ))
}

#[component]
fn Tip(head: StoredValue<QuantumHeadResponse>, hovered: RwSignal<Option<Hover>>) -> impl IntoView {
    view! {
        <div
            class="pointer-events-none absolute z-10 w-[min(18rem,calc(100%-1rem))] rounded-md border border-[var(--color-rule)] bg-[var(--color-parchment)] px-3 py-2 text-sm shadow-lg"
            style=move || match hovered.get() {
                Some(h) => format!("left:{:.0}px;top:{:.0}px", h.left, h.top),
                None => "display:none".to_string(),
            }
        >
            {move || hovered.get().map(|h| head.with_value(|head| view! { <TipBody head=head.clone() point=h.point /> }))}
        </div>
    }
}

#[component]
fn TipBody(head: QuantumHeadResponse, point: usize) -> impl IntoView {
    let all = use_ui();
    let ui = &all.quantum;
    let p = &head.points[point];
    let d = &head.decisions[p.decision as usize];
    let copy = (ui.head)(&head.poste);
    let unwritten = ui.unwritten;
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    if let (Some(amount), "DFP") = (p.amount, head.poste.as_str()) {
        rows.push((ui.awarded, (ui.euros)(amount)));
    }
    if matches!(head.poste.as_str(), "SE" | "PEP" | "PET") {
        let cotation = p
            .cotation
            .map(|c| (ui.cotation.group)(stats::cotation_half(c)));
        rows.push((
            ui.tip_cotation,
            cotation.unwrap_or_else(|| unwritten.to_string()),
        ));
    }
    rows.push((
        ui.tip_rate,
        p.rate.map_or_else(|| unwritten.to_string(), ui.rate.tick),
    ));
    rows.push((
        ui.tip_age,
        p.age.map_or_else(|| unwritten.to_string(), ui.age_years),
    ));
    let sex = match p.sex.as_deref() {
        Some("F") => ui.woman,
        Some("M") => ui.man,
        _ => unwritten,
    };
    rows.push((ui.tip_sex, sex.to_string()));
    let regimes = match p.regimes.is_empty() {
        true => unwritten.to_string(),
        false => p
            .regimes
            .iter()
            .map(|r| (ui.regime_name)(r))
            .collect::<Vec<_>>()
            .join(", "),
    };
    rows.push((ui.tip_regime, regimes));
    rows.push((ui.tip_reading, (ui.reading)(p.reading).to_string()));
    let monthly = p.monthly.map(|m| (ui.per_month)(&(ui.euros)(m)));
    let court = format!(
        "{}, {}",
        d.court,
        crate::helpers::format_date(&all.dates, &d.date)
    );
    view! {
        <p class="text-base tracking-[-0.01em] text-[var(--color-ink)]">
            {(ui.euros)(p.value)}
            " "
            <span class="text-xs text-[var(--color-ink-subtle)]">{copy.unit}</span>
        </p>
        <p class="mb-1 text-[var(--color-ink-muted)]">{court}</p>
        <dl class="grid grid-cols-[auto_1fr] gap-x-3">
            {rows.into_iter().map(|(k, v)| view! { <TipRow key=k value=v /> }).collect_view()}
        </dl>
        {monthly.map(|m| view! { <p class="mt-1 text-xs text-[var(--color-ink-subtle)]">{m}</p> })}
        <p class="mt-1.5 text-[var(--color-accent)]">{ui.open_decision}</p>
    }
}

#[component]
fn TipRow(key: &'static str, value: String) -> impl IntoView {
    view! {
        <dt class="text-[var(--color-ink-subtle)]">{key}</dt>
        <dd>{value}</dd>
    }
}

const CELL: &str = "px-2 py-1.5 text-right whitespace-nowrap";

#[component]
fn Distribution(
    head: StoredValue<QuantumHeadResponse>,
    shown: Memo<Vec<usize>>,
    axis: RwSignal<Dim>,
) -> impl IntoView {
    let ui = &use_ui().quantum;
    let header = |i: usize| view! { <th class=format!("{CELL} font-normal")>{ui.columns[i]}</th> };
    view! {
        <section class="mt-10">
            <h2 class="text-xl tracking-[-0.015em] text-[var(--color-ink)]">
                {move || (ui.table_title)(dim_label(ui, axis.get()))}
            </h2>
            <p class="mt-1 mb-4 max-w-3xl text-sm text-[var(--color-ink-muted)]">{ui.table_intro}</p>
            {move || {
                let axis = axis.get();
                head.with_value(|h| {
                    let shown = shown.read();
                    let groups = model::groups(h, &shown, axis)
                        .into_iter()
                        .map(|g| {
                            let label = g.key.map_or_else(
                                || dim_missing(ui, axis).to_string(),
                                |k| group_label(ui, axis, k, false),
                            );
                            (label, g)
                        })
                        .collect::<Vec<_>>();
                    let total = model::overall(h, &shown);
                    let rows = groups
                        .iter()
                        .map(|(label, g)| {
                            view! { <DistRow label=label.clone() group=g.clone() unwritten=g.key.is_none() strong=false /> }
                        })
                        .collect_view();
                    let cards = groups
                        .into_iter()
                        .map(|(label, g)| {
                            let unwritten = g.key.is_none();
                            view! { <DistCard label=label group=g unwritten=unwritten strong=false /> }
                        })
                        .collect_view();
                    view! {
                        <div class="hidden overflow-x-auto md:block">
                            <table class="w-full border-collapse text-sm tabular-nums">
                                <thead class="text-xs text-[var(--color-ink-subtle)]">
                                    <tr class="border-b border-[var(--color-rule)]">
                                        <th class="px-2 py-1.5 text-left font-normal">{dim_label(ui, axis)}</th>
                                        {header(0)}
                                        {header(1)}
                                        {header(2)}
                                        {header(3)}
                                        {header(4)}
                                        {header(5)}
                                        {header(6)}
                                        {header(7)}
                                    </tr>
                                </thead>
                                <tbody>{rows}</tbody>
                                <tfoot class="border-t border-[var(--color-rule)]">
                                    <DistRow label=ui.whole_selection.to_string() group=total.clone() unwritten=false strong=true />
                                </tfoot>
                            </table>
                        </div>
                        <div class="md:hidden">
                            {cards}
                            <DistCard label=ui.whole_selection.to_string() group=total unwritten=false strong=true />
                        </div>
                    }
                })
            }}
        </section>
    }
}

#[component]
fn DistRow(label: String, group: Group, unwritten: bool, strong: bool) -> impl IntoView {
    let all = use_ui();
    let ui = &all.quantum;
    let n = group_thousands(&all.numbers, group.values.len() as i64);
    let row_class = match unwritten {
        true => "border-b border-[var(--color-vellum)] italic text-[var(--color-ink-muted)]",
        false => "border-b border-[var(--color-vellum)]",
    };
    let label_class = if strong {
        "px-2 py-1.5 text-[var(--color-ink)]"
    } else {
        "px-2 py-1.5"
    };
    let e = ui.euros;
    let body = match group.summary() {
        Some(Summary {
            min,
            d1,
            q1,
            median,
            q3,
            d9,
            max,
        }) => Either::Left(view! {
            <td class=CELL>{e(min)}</td>
            <td class=CELL>{e(d1)}</td>
            <td class=CELL>{e(q1)}</td>
            <td class=format!("{CELL} text-[var(--color-ink)]")>{e(median)}</td>
            <td class=CELL>{e(q3)}</td>
            <td class=CELL>{e(d9)}</td>
            <td class=CELL>{e(max)}</td>
        }),
        None => {
            let values = group
                .values
                .iter()
                .map(|v| e(*v))
                .collect::<Vec<_>>()
                .join(", ");
            Either::Right(view! {
                <td class="px-2 py-1.5 text-left text-[var(--color-ink-subtle)]" colspan="7">
                    {(ui.few)(group.values.len(), &values)}
                </td>
            })
        }
    };
    view! {
        <tr class=row_class>
            <td class=label_class>{label}</td>
            <td class=format!("{CELL} text-[var(--color-ink-subtle)]")>{n}</td>
            {body}
        </tr>
    }
}

/// A group as a card, for a screen too narrow for the eight columns of the table.
#[component]
fn DistCard(label: String, group: Group, unwritten: bool, strong: bool) -> impl IntoView {
    let all = use_ui();
    let ui = &all.quantum;
    let n = group_thousands(&all.numbers, group.values.len() as i64);
    let class = match (unwritten, strong) {
        (true, _) => {
            "border-b border-[var(--color-vellum)] py-3 italic text-[var(--color-ink-muted)]"
        }
        (_, true) => "border-t border-[var(--color-rule)] py-3 text-[var(--color-ink)]",
        _ => "border-b border-[var(--color-vellum)] py-3",
    };
    let e = ui.euros;
    let body = match group.summary() {
        Some(Summary {
            min,
            d1,
            q1,
            median,
            q3,
            d9,
            max,
        }) => Either::Left(view! {
            <Stat key=ui.columns[1] value=e(min) strong=false />
            <Stat key=ui.columns[2] value=e(d1) strong=false />
            <Stat key=ui.columns[3] value=e(q1) strong=false />
            <Stat key=ui.columns[4] value=e(median) strong=true />
            <Stat key=ui.columns[5] value=e(q3) strong=false />
            <Stat key=ui.columns[6] value=e(d9) strong=false />
            <Stat key=ui.columns[7] value=e(max) strong=false />
        }),
        None => {
            let values = group
                .values
                .iter()
                .map(|v| e(*v))
                .collect::<Vec<_>>()
                .join(", ");
            Either::Right(view! {
                <div class="col-span-3 self-end text-[var(--color-ink-subtle)]">
                    {(ui.few)(group.values.len(), &values)}
                </div>
            })
        }
    };
    view! {
        <div class=class>
            <p class="text-sm text-[var(--color-ink)]">{label}</p>
            <dl class="mt-1.5 grid grid-cols-4 gap-x-3 gap-y-2 text-sm tabular-nums">
                <Stat key=ui.columns[0] value=n strong=false />
                {body}
            </dl>
        </div>
    }
}

#[component]
fn Stat(key: &'static str, value: String, strong: bool) -> impl IntoView {
    let class = if strong {
        "text-[var(--color-ink)]"
    } else {
        ""
    };
    view! {
        <div>
            <dt class="text-[11px] leading-tight text-[var(--color-ink-subtle)] not-italic">{key}</dt>
            <dd class=class>{value}</dd>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_has_one_address() {
        assert_eq!(head_of(None).as_deref(), Some("DFP"));
        assert_eq!(head_of(Some("se")).as_deref(), Some("SE"));
        assert_eq!(head_of(Some("dfp")), None);
        assert_eq!(head_of(Some("SE")), None);
        assert_eq!(head_of(Some("ip")), None);
        for poste in QUANTUM_HEADS {
            let path = head_path(poste);
            let segment = path
                .strip_prefix(PAGE_PATH)
                .and_then(|s| s.strip_prefix('/'));
            assert_eq!(head_of(segment).as_deref(), Some(poste));
        }
    }
}
