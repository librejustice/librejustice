use std::ops::Range;

use leptos::prelude::*;
use lj_dtos::JurisdictionType;

use super::badge::{badge_classes, BadgeTone};
use crate::i18n::DecisionUi;

/// Names who wrote the summary.
#[component]
pub fn SummaryBadge(
    jurisdiction_type: JurisdictionType,
    court: bool,
    #[prop(optional, into)] class: String,
) -> impl IntoView {
    let (label, title) = author(&crate::i18n::use_ui().decision, jurisdiction_type, court);
    view! {
        <span
            class=badge_classes(BadgeTone::Outline, &format!("cursor-help {class}"))
            title=title
        >
            {label}
        </span>
    }
}

/// The label and the tooltip of the badge: each court publishes under its own name.
fn author(
    ui: &'static DecisionUi,
    jurisdiction_type: JurisdictionType,
    court: bool,
) -> (&'static str, &'static str) {
    if !court {
        return (ui.ai_summary, ui.ai_summary_title);
    }
    match jurisdiction_type {
        JurisdictionType::Ce
        | JurisdictionType::Caa
        | JurisdictionType::Ta
        | JurisdictionType::Tc => (ui.analysis, ui.analysis_title),
        JurisdictionType::Cedh => (ui.legal_summary, ui.legal_summary_title),
        _ => (ui.headnote, ui.headnote_title),
    }
}

/// Past this many characters a summary shows its head, and a « … » unfolds the rest in place.
pub const SUMMARY_FOLD_AT: usize = 700;

/// A fold hides at least this many words, or the summary shows whole.
const SUMMARY_FOLD_MIN_HIDDEN_WORDS: usize = 20;

/// The words of `text` within `max` characters, `None` when it fits or when fewer than
/// [`SUMMARY_FOLD_MIN_HIDDEN_WORDS`] words would be hidden.
fn folded_head(text: &str, max: usize) -> Option<String> {
    let cut = text.char_indices().nth(max)?.0;
    let head = text[..cut]
        .rfind(char::is_whitespace)
        .map_or(&text[..cut], |at| &text[..at]);
    let hidden = text[head.len()..].split_whitespace().count();
    (hidden >= SUMMARY_FOLD_MIN_HIDDEN_WORDS)
        .then(|| head.trim_end_matches([',', ';', ':', ' ']).to_string())
}

/// A summary past [`SUMMARY_FOLD_AT`] characters, folded on its head.
#[component]
pub fn SummaryFold(
    text: String,
    class: &'static str,
    #[prop(optional)] node_ref: NodeRef<leptos::html::P>,
    #[prop(default = None)] lang: Option<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    let dir = super::text_direction(lang.as_deref());
    let head = folded_head(&text, SUMMARY_FOLD_AT);
    let folds = head.is_some();
    let open = RwSignal::new(false);
    let read_whole = crate::i18n::use_ui().decision.read_whole_summary;
    let shown = move || match (&head, open.get()) {
        (Some(head), false) => head.clone(),
        _ => text.clone(),
    };
    let more = move || {
        (folds && !open.get()).then(|| {
            view! {
                " "
                <button
                    type="button"
                    aria-expanded="false"
                    aria-label=read_whole
                    title=read_whole
                    on:click=move |_| open.set(true)
                    class="cursor-pointer font-semibold text-[var(--color-accent)] transition-colors hover:text-[var(--color-ink)]"
                >
                    "…"
                </button>
            }
        })
    };
    view! {
        <p node_ref=node_ref lang=lang dir=dir class=class>
            {children.map(|c| c())}
            {move || pieces_view(&shown())}
            {more}
        </p>
    }
}

/// A piece of a summary as shown. The CEDH registry marks a footnote with one to three
/// asterisks after a word, opens each note's line with its mark, and rules a `***` line.
#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Words(&'a str),
    Mark(&'a str),
    Rule,
    Note(&'a str, &'a str),
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut inline = false;
    for line in text.split('\n') {
        let marks = line.len() - line.trim_start_matches('*').len();
        let rest = &line[marks..];
        if line.trim_end() == "***" {
            out.push(Piece::Rule);
            inline = false;
        } else if (1..=3).contains(&marks) && rest.starts_with(' ') {
            out.push(Piece::Note(&line[..marks], rest.trim_start()));
            inline = false;
        } else {
            if inline {
                out.push(Piece::Words("\n"));
            }
            marked(line, &mut out);
            inline = true;
        }
    }
    out
}

/// The words of `line`, a run of one to three asterisks between a word and what is
/// not one standing as a mark.
fn marked<'a>(line: &'a str, out: &mut Vec<Piece<'a>>) {
    let (mut from, mut at) = (0, 0);
    while let Some(start) = line[at..].find('*').map(|i| at + i) {
        let end = start + line[start..].bytes().take_while(|&b| b == b'*').count();
        let after_word = line[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let before_word = line[end..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric);
        if end - start <= 3 && after_word && !before_word {
            if from < start {
                out.push(Piece::Words(&line[from..start]));
            }
            out.push(Piece::Mark(&line[start..end]));
            from = end;
        }
        at = end;
    }
    if from < line.len() {
        out.push(Piece::Words(&line[from..]));
    }
}

fn pieces_view(text: &str) -> impl IntoView {
    pieces(text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Words(words) => words.to_owned().into_any(),
            Piece::Mark(mark) => view! { <sup>{mark.to_owned()}</sup> }.into_any(),
            Piece::Rule => view! {
                <span role="separator" class="my-3 block border-t border-[var(--color-rule)]"></span>
            }
            .into_any(),
            Piece::Note(mark, note) => view! {
                <span class="mt-1 block text-xs">
                    <sup>{mark.to_owned()}</sup>
                    " "
                    {note.to_owned()}
                </span>
            }
            .into_any(),
        })
        .collect_view()
}

/// A summary as a page shows it, and whether the court wrote it.
#[derive(Clone)]
pub struct ShownSummary {
    pub text: String,
    pub court: bool,
}

impl ShownSummary {
    /// The text without the registry's marks, rule and notes, where there is no room for them.
    pub fn plain(&self) -> String {
        let mut out = String::with_capacity(self.text.len());
        for piece in pieces(&self.text) {
            match piece {
                Piece::Words(words) => out.push_str(words),
                Piece::Mark(_) => {}
                Piece::Rule | Piece::Note(..) => {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
            }
        }
        out
    }
}

/// A court's summary is shown as its words alone. The Cour de cassation and the Conseil
/// d'Etat open theirs on the rule, so the model's is shown there without its opening.
pub fn shown_summary(
    jurisdiction_type: JurisdictionType,
    text: &str,
    quote: Option<&Range<usize>>,
    body: Option<&Range<usize>>,
) -> ShownSummary {
    let supreme = matches!(
        jurisdiction_type,
        JurisdictionType::Cc | JurisdictionType::Ce
    );
    match (quote, body) {
        (Some(quote), _) => ShownSummary {
            text: lj_dtos::court_words(text, quote),
            court: true,
        },
        (None, Some(body)) if supreme => ShownSummary {
            text: text.chars().skip(body.start).collect(),
            court: false,
        },
        _ => ShownSummary {
            text: text.to_owned(),
            court: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_folds_on_its_last_whole_word_and_only_to_hide_enough_words() {
        let tail = " mot".repeat(SUMMARY_FOLD_MIN_HIDDEN_WORDS - 3);
        let text = format!("La faute grave, prive de préavis.{tail}");
        assert_eq!(folded_head("La faute grave prive de préavis.", 40), None);
        assert_eq!(folded_head(&text, 17).as_deref(), Some("La faute grave"));
        assert_eq!(folded_head(&text, 22), None);
    }

    #[test]
    fn the_registry_s_footnote_marks_notes_and_rule_are_pieces_and_other_asterisks_words() {
        use Piece::*;
        let text = "publiques en vertu de la loi*. La CJUE, 2008***, dit\n***\nEn conclusion\n\n* En vertu de l'article 5.\n** Directive 95/46/CE.\nRédigé par le greffe.";
        assert_eq!(
            pieces(text),
            [
                Words("publiques en vertu de la loi"),
                Mark("*"),
                Words(". La CJUE, 2008"),
                Mark("***"),
                Words(", dit"),
                Rule,
                Words("En conclusion"),
                Words("\n"),
                Note("*", "En vertu de l'article 5."),
                Note("**", "Directive 95/46/CE."),
                Words("Rédigé par le greffe."),
            ]
        );
        for words in ["**Verdeckt:** Weil", "5*3 = 15", "a **** b", "*"] {
            assert_eq!(pieces(words), [Words(words)], "{words}");
        }
    }

    #[test]
    fn a_plain_summary_drops_the_registry_s_marks_rule_and_notes_and_keeps_any_other_text() {
        let plain = |text: &str| {
            ShownSummary {
                text: text.into(),
                court: true,
            }
            .plain()
        };
        assert_eq!(
            plain("la loi*. En 2008***, dit\n***\nEn conclusion\n* En vertu de l'article 5.\n** Directive 95/46/CE.\nRédigé par le greffe."),
            "la loi. En 2008, dit\nEn conclusion\nRédigé par le greffe."
        );
        let other = "**Verdeckt:** Weil\n\n- un point\n5*3";
        assert_eq!(plain(other), other);
    }

    #[test]
    fn a_court_summary_is_shown_as_its_words_and_a_supreme_court_s_without_its_opening() {
        let text = "Un salarié conteste son licenciement. La faute grave prive de préavis. Rejet.";
        let shown = |jt, quote: Option<Range<usize>>, body: Option<Range<usize>>| {
            let s = shown_summary(jt, text, quote.as_ref(), body.as_ref());
            (s.text, s.court)
        };
        assert_eq!(
            shown(JurisdictionType::Cc, None, Some(38..70)),
            ("La faute grave prive de préavis. Rejet.".into(), false)
        );
        assert_eq!(
            shown(JurisdictionType::Ce, Some(38..70), Some(38..70)),
            ("La faute grave prive de préavis.".into(), true)
        );
        assert_eq!(
            shown(JurisdictionType::Ca, None, Some(38..70)),
            (text.into(), false)
        );
        assert_eq!(
            shown(JurisdictionType::Cjue, Some(0..77), Some(0..77)),
            (text.into(), true)
        );
    }
}
