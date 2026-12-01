//! An instruction applied to an article's wording.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::act::{Edge, Occurrence, Op, Target};
use crate::refs::{Rank, Unit};
use crate::simplify::simplify;
use crate::wording::{label_of, labelled_span, phrases, Label, Wording};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    NoUnit(String),
    NoWords(String),
    NotWording,
    Ambiguous(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Span {
    Paras(Range<usize>),
    Phrase { para: usize, range: Range<usize> },
}

fn rank_index(rank: Rank, len: usize) -> Option<usize> {
    match rank {
        Rank::Nth(n) if n >= 1 && (n as usize) <= len => Some(n as usize - 1),
        Rank::FromEnd(k) if (k as usize) < len => Some(len - 1 - k as usize),
        _ => None,
    }
}

fn resolve(w: &Wording, path: &[Unit]) -> Result<Span, Failure> {
    let mut scope = 0..w.paras.len();
    for (k, unit) in path.iter().enumerate() {
        let missing = || Failure::NoUnit(format!("{unit:?}"));
        scope = match unit {
            Unit::Part(p) => {
                labelled_span(&w.paras, scope, &Label::Part(p.clone())).ok_or_else(missing)?
            }
            Unit::Item(n) => {
                labelled_span(&w.paras, scope, &Label::Item(n.clone())).ok_or_else(missing)?
            }
            Unit::Letter(l) => {
                labelled_span(&w.paras, scope, &Label::Letter(l.clone())).ok_or_else(missing)?
            }
            Unit::Alinea(r) => {
                let i = rank_index(*r, scope.len()).ok_or_else(missing)?;
                scope.start + i..scope.start + i + 1
            }
            Unit::Phrase(r) => {
                if k + 1 != path.len() {
                    return Err(Failure::Ambiguous("a unit inside a phrase".into()));
                }
                if scope.len() != 1 {
                    return Err(Failure::Ambiguous("a phrase of several alinéas".into()));
                }
                let para = scope.start;
                let ps = phrases(&w.paras[para]);
                let i = rank_index(*r, ps.len()).ok_or_else(missing)?;
                return Ok(Span::Phrase {
                    para,
                    range: ps[i].clone(),
                });
            }
        };
    }
    Ok(Span::Paras(scope))
}

/// An item that runs to the end of its parent over unlabelled alinéas: what
/// follows it may close the parent rather than continue the item.
fn open_ended_item(w: &Wording, path: &[Unit]) -> bool {
    let Some((last, parent)) = path.split_last() else {
        return false;
    };
    if !matches!(last, Unit::Item(_) | Unit::Letter(_)) {
        return false;
    }
    match (resolve(w, parent), resolve(w, path)) {
        (Ok(Span::Paras(scope)), Ok(Span::Paras(r))) => {
            r.end == scope.end
                && r.len() > 1
                && w.paras[r.start + 1..r.end].iter().any(|p| {
                    label_of(p).is_none()
                        && !p.starts_with(['-', '\u{2013}', '\u{2014}', '\u{2022}'])
                })
        }
        _ => false,
    }
}

/// Where an act's earlier instructions changed how many alinéas an article
/// holds: the first alinéa that differs, counted from either end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shift {
    from_start: usize,
    from_end: usize,
}

impl Shift {
    fn between(before: &Wording, after: &Wording) -> Option<Shift> {
        let (a, b) = (&before.paras, &after.paras);
        if a.len() == b.len() {
            return None;
        }
        Some(Shift {
            from_start: a.iter().zip(b).take_while(|(p, q)| p == q).count(),
            from_end: a
                .iter()
                .rev()
                .zip(b.iter().rev())
                .take_while(|(p, q)| p == q)
                .count(),
        })
    }

    fn and(self, other: Option<Shift>) -> Shift {
        match other {
            Some(o) => Shift {
                from_start: self.from_start.min(o.from_start),
                from_end: self.from_end.min(o.from_end),
            },
            None => self,
        }
    }
}

/// An alinéa named by its rank past the alinéas the act added or removed:
/// the rank may count them or not.
fn counted_across(w: &Wording, path: &[Unit], s: Shift) -> bool {
    let len = w.paras.len();
    let changed = s.from_start..len.saturating_sub(s.from_end).max(s.from_start);
    path.iter().enumerate().any(|(k, unit)| {
        let Unit::Alinea(rank) = unit else {
            return false;
        };
        let Ok(Span::Paras(scope)) = resolve(w, &path[..k]) else {
            return false;
        };
        if changed.end < scope.start || changed.start > scope.end {
            return false;
        }
        match *rank {
            Rank::Nth(n) => changed.start < scope.start + n as usize,
            Rank::FromEnd(back) => changed.end + back as usize >= scope.end,
        }
    })
}

/// `apply` to an article an act has already amended, `shift` holding what its
/// earlier instructions did to the article's alinéas.
pub fn apply_in_act(
    w: &Wording,
    target: &Target,
    op: &Op,
    shift: &mut Option<Shift>,
) -> Result<Wording, Failure> {
    if let Some(s) = *shift {
        if target.paths.iter().any(|p| counted_across(w, p, s)) {
            return Err(Failure::Ambiguous(
                "an alinéa counted past alinéas the act added or removed".into(),
            ));
        }
    }
    let out = apply(w, target, op)?;
    if let Some(s) = Shift::between(w, &out) {
        *shift = Some(s.and(*shift));
    }
    Ok(out)
}

pub fn apply(w: &Wording, target: &Target, op: &Op) -> Result<Wording, Failure> {
    if let Op::ReplacePassages(pairs) = op {
        return pairs
            .iter()
            .try_fold(w.clone(), |w, (old, new)| replace_passage(&w, old, new));
    }
    if matches!(op, Op::InsertParasAfter(_) | Op::InsertLabelled(_))
        && target.paths.iter().any(|p| open_ended_item(w, p))
    {
        return Err(Failure::Ambiguous(
            "an item whose end the wording does not mark".into(),
        ));
    }
    if target.paths.is_empty() {
        return apply_span(w, Span::Paras(0..w.paras.len()), target, op, true);
    }
    let mut spans: Vec<Span> = target
        .paths
        .iter()
        .map(|p| resolve(w, p))
        .collect::<Result<_, _>>()?;
    if let (Op::Rewrite(paras), true) = (op, spans.len() > 1) {
        let mut order: Vec<(usize, &String)> = Vec::new();
        for (s, p) in spans.iter().zip(paras) {
            match s {
                Span::Paras(r) if r.len() == 1 && paras.len() == spans.len() => {
                    order.push((r.start, p))
                }
                _ => return Err(Failure::Ambiguous("several units rewritten".into())),
            }
        }
        order.sort_by_key(|(i, _)| *i);
        let mut out = w.clone();
        for (i, p) in order {
            out.paras[i] = p.clone();
        }
        return Ok(out);
    }
    spans.sort_by_key(|s| match s {
        Span::Paras(r) => (r.start, 0),
        Span::Phrase { para, range } => (*para, range.start),
    });
    let mut out = w.clone();
    for span in spans.into_iter().rev() {
        out = apply_span(&out, span, target, op, false)?;
    }
    Ok(out)
}

/// The alinéas that read as the old passage, letters and digits alone
/// compared, give way to the new one; the passage stands once in the wording.
fn replace_passage(w: &Wording, old: &[String], new: &[String]) -> Result<Wording, Failure> {
    let key = |s: &str| -> String {
        simplify(s)
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()
    };
    let want: String = old.iter().map(|p| key(p)).collect();
    if want.is_empty() {
        return Err(Failure::NoWords("an old passage of no words".into()));
    }
    let keys: Vec<String> = w.paras.iter().map(|p| key(p)).collect();
    let mut hits = Vec::new();
    for start in 0..keys.len() {
        let mut got = String::new();
        for (end, k) in keys.iter().enumerate().skip(start) {
            got.push_str(k);
            if got.len() >= want.len() {
                if got == want {
                    hits.push(start..end + 1);
                }
                break;
            }
        }
    }
    match hits.as_slice() {
        [r] => {
            let mut out = w.clone();
            out.paras.splice(r.clone(), new.iter().cloned());
            Ok(out)
        }
        [] => match (old, new) {
            ([o], [n]) => replace_once(w, o, n),
            _ => Err(Failure::NoWords(
                "the old passage is not in the article".into(),
            )),
        },
        _ => Err(Failure::Ambiguous(
            "the old passage stands more than once".into(),
        )),
    }
}

/// Words within one alinéa, where they stand once in the whole wording.
fn replace_once(w: &Wording, old: &str, new: &str) -> Result<Wording, Failure> {
    let spots: Vec<(usize, usize)> = w
        .paras
        .iter()
        .enumerate()
        .flat_map(|(k, p)| occurrences(p, old).into_iter().map(move |at| (k, at)))
        .collect();
    match spots.as_slice() {
        [(k, at)] => {
            let mut out = w.clone();
            out.paras[*k] = splice(&out.paras[*k], *at, old.len(), new);
            Ok(out)
        }
        [] => Err(Failure::NoWords(
            "the old passage is not in the article".into(),
        )),
        _ => Err(Failure::Ambiguous(
            "the old passage stands more than once".into(),
        )),
    }
}

fn apply_span(
    w: &Wording,
    span: Span,
    target: &Target,
    op: &Op,
    whole: bool,
) -> Result<Wording, Failure> {
    let (edge, occurrence) = (target.edge, target.occurrence);
    let mut out = w.clone();
    match (op, span) {
        (Op::Rewrite(paras), Span::Paras(r)) => {
            out.paras.splice(r, paras.iter().cloned());
        }
        (Op::Rewrite(paras), Span::Phrase { para, range }) => {
            out.paras[para].replace_range(range, &paras.join(" "));
        }
        (Op::Delete, Span::Paras(r)) => {
            out.paras.drain(r);
        }
        (Op::Delete, Span::Phrase { para, range }) => {
            out.paras[para].replace_range(range, "");
            out.paras[para] = tidy(&out.paras[para]);
            if out.paras[para].is_empty() {
                out.paras.remove(para);
            }
        }
        (Op::Replace { old, .. } | Op::DeleteWords(old), span)
            if matches!(occurrence, Some(Occurrence::At(_))) =>
        {
            let new = match op {
                Op::Replace { new, .. } => new.as_str(),
                _ => "",
            };
            edit_at(&mut out, &span, old, occurrence, |s, at| {
                replace_spots(s, old, new, vec![at]).map(Option::unwrap_or_default)
            })?
        }
        (Op::Replace { old, new }, span) => {
            edit_words(&mut out, span, edge, |s, e| replace_in(s, old, new, e))?
        }
        (Op::DeleteWords(old), span) => {
            edit_words(&mut out, span, edge, |s, e| replace_in(s, old, "", e))?
        }
        (
            Op::InsertWords {
                after,
                before,
                words,
            },
            span,
        ) if occurrence.is_some() && (after.is_some() || before.is_some()) => {
            let (anchor, is_after) = match (after, before) {
                (Some(a), _) => (a, true),
                (None, Some(b)) => (b, false),
                (None, None) => unreachable!(),
            };
            match occurrence {
                Some(Occurrence::Every) => edit_words(&mut out, span, edge, |s, _| {
                    Ok(insert_every(s, anchor, words, is_after))
                })?,
                _ => edit_at(&mut out, &span, anchor, occurrence, |s, at| {
                    Ok(insert_spot(s, at, anchor.len(), words, is_after))
                })?,
            }
        }
        (
            Op::InsertWords {
                after: Some(a),
                words,
                ..
            },
            span,
        ) => {
            if edge.is_none() {
                stands_once(&out, &span, a, "the words the insertion follows")?;
            }
            edit_words(&mut out, span, edge, |s, _| {
                Ok(insert_at(s, a, words, true))
            })?
        }
        (
            Op::InsertWords {
                before: Some(b),
                words,
                ..
            },
            span,
        ) => {
            if edge.is_none() {
                stands_once(&out, &span, b, "the words the insertion precedes")?;
            }
            edit_words(&mut out, span, edge, |s, _| {
                Ok(insert_at(s, b, words, false))
            })?
        }
        (Op::InsertWords { words, .. }, Span::Paras(r)) => {
            let first = out
                .paras
                .get_mut(r.start)
                .ok_or(Failure::NoUnit("start".into()))?;
            let at = label_of(first).map_or(0, |(_, at)| at);
            first.insert_str(at, &format!("{words} "));
        }
        (Op::RewriteEnd { after, words }, span) => {
            stands_once(&out, &span, after, "the words the end follows")?;
            edit_words(&mut out, span, None, |s, _| {
                Ok(rewrite_end(s, after, words))
            })?
        }
        (Op::AppendWords(words), span) => {
            let (para, end) = last_of(&out, &span)?;
            append_words(&mut out.paras[para], end, words);
        }
        (Op::AppendPhrases(text), span) => {
            let (para, end) = last_of(&out, &span)?;
            out.paras[para].insert_str(end, &format!(" {text}"));
        }
        (Op::InsertPhraseAfter(text), Span::Phrase { para, range }) => {
            out.paras[para].insert_str(range.end, &format!(" {text}"));
        }
        (Op::InsertParasAfter(paras), Span::Paras(r)) => {
            let at = if whole { out.paras.len() } else { r.end };
            out.paras.splice(at..at, paras.iter().cloned());
        }
        (Op::InsertParasBefore(paras), Span::Paras(r)) => {
            out.paras.splice(r.start..r.start, paras.iter().cloned());
        }
        (Op::InsertLabelled(paras), Span::Paras(r)) => {
            let label = paras
                .first()
                .and_then(|p| label_of(p))
                .map(|(l, _)| l)
                .ok_or(Failure::Ambiguous(
                    "an inserted unit without its label".into(),
                ))?;
            let at = labelled_position(&out.paras, r, &label)?;
            out.paras.splice(at..at, paras.iter().cloned());
        }
        (Op::CreateArticle(_) | Op::RepealArticle | Op::RepealText, _) => {
            return Err(Failure::NotWording)
        }
        (op, span) => return Err(Failure::Ambiguous(format!("{op:?} on {span:?}"))),
    }
    Ok(out)
}

fn last_of(w: &Wording, span: &Span) -> Result<(usize, usize), Failure> {
    match span {
        Span::Paras(r) if !r.is_empty() => Ok((r.end - 1, w.paras[r.end - 1].len())),
        Span::Phrase { para, range } => Ok((*para, range.end)),
        _ => Err(Failure::NoUnit("an empty unit".into())),
    }
}

/// Words completing a unit go before its closing punctuation.
fn append_words(s: &mut String, end: usize, words: &str) {
    let trimmed = s[..end].trim_end();
    let closing = trimmed
        .chars()
        .last()
        .filter(|c| matches!(c, '.' | ';' | ':' | ','));
    let at = match closing {
        Some(c) if !words.ends_with(['.', ';', ':']) => trimmed.len() - c.len_utf8(),
        _ => trimmed.len(),
    };
    let glue = if words.starts_with([',', '.', ';', ':', ')']) {
        ""
    } else {
        " "
    };
    s.insert_str(at, &format!("{glue}{words}"));
}

fn edit_words(
    w: &mut Wording,
    span: Span,
    edge: Option<Edge>,
    f: impl Fn(&str, Option<Edge>) -> Result<Option<String>, Failure>,
) -> Result<(), Failure> {
    match span {
        Span::Paras(r) => {
            let paras: Vec<usize> = match edge {
                Some(Edge::End) => r.clone().rev().take(1).collect(),
                Some(Edge::Start) => r.clone().take(1).collect(),
                None => r.clone().collect(),
            };
            let mut hit = false;
            for i in paras {
                if let Some(s) = f(&w.paras[i], edge)? {
                    w.paras[i] = s;
                    hit = true;
                }
            }
            if !hit {
                return Err(Failure::NoWords("words not in the unit".into()));
            }
            w.paras.retain(|p| !p.is_empty());
        }
        Span::Phrase { para, range } => {
            let new = f(&w.paras[para][range.clone()], edge)?
                .ok_or(Failure::NoWords("words not in the phrase".into()))?;
            w.paras[para].replace_range(range, &new);
        }
    }
    Ok(())
}

/// Words an edit is placed by, which the instruction does not tell apart when the unit holds them twice.
fn stands_once(w: &Wording, span: &Span, words: &str, what: &str) -> Result<(), Failure> {
    let found: usize = match span {
        Span::Paras(r) => w.paras[r.clone()]
            .iter()
            .map(|s| occurrences(s, words).len())
            .sum(),
        Span::Phrase { para, range } => occurrences(&w.paras[*para][range.clone()], words).len(),
    };
    match found > 1 {
        true => Err(Failure::Ambiguous(what.into())),
        false => Ok(()),
    }
}

/// Where `words` stand in `s` as whole words: « organisme » is not found in
/// « organismes », nor « article 1 » in « article 12 ».
fn occurrences(s: &str, words: &str) -> Vec<usize> {
    let opens = words.starts_with(char::is_alphanumeric);
    let closes = words.ends_with(char::is_alphanumeric);
    s.match_indices(words)
        .map(|(i, _)| i)
        .filter(|&i| {
            (!opens || !s[..i].ends_with(char::is_alphanumeric))
                && (!closes || !s[i + words.len()..].starts_with(char::is_alphanumeric))
        })
        .collect()
}

/// `new` in place of `len` bytes at `at`, a space kept between two words.
fn splice(s: &str, at: usize, len: usize, new: &str) -> String {
    let (mut before, after) = (&s[..at], &s[at + len..]);
    if new.starts_with([',', '.', ';', ')']) {
        before = before.trim_end();
    }
    let word = |a: bool, b: bool| if a && b { " " } else { "" };
    let lead = word(
        before.ends_with(char::is_alphanumeric),
        new.starts_with(char::is_alphanumeric),
    );
    let trail = word(
        new.ends_with(char::is_alphanumeric),
        after.starts_with(char::is_alphanumeric),
    );
    format!("{before}{lead}{new}{trail}{after}")
}

fn replace_in(
    s: &str,
    old: &str,
    new: &str,
    edge: Option<Edge>,
) -> Result<Option<String>, Failure> {
    if old.is_empty() {
        return Ok(None);
    }
    let found = occurrences(s, old);
    let chosen: Vec<usize> = match edge {
        Some(Edge::End) => found.last().copied().into_iter().collect(),
        Some(Edge::Start) => found.first().copied().into_iter().collect(),
        None => found,
    };
    replace_spots(s, old, new, chosen)
}

/// `old` replaced by `new` at each offset `chosen`.
fn replace_spots(
    s: &str,
    old: &str,
    new: &str,
    chosen: Vec<usize>,
) -> Result<Option<String>, Failure> {
    if chosen.is_empty() {
        return Ok(None);
    }
    if chosen.iter().any(|&at| {
        let next = if new.is_empty() {
            s[at + old.len()..].trim_start()
        } else {
            new
        };
        breaks_elision(&s[..at], next)
    }) {
        return Err(Failure::Ambiguous(
            "words an elided article or a full one stands before".into(),
        ));
    }
    let opens = chosen.first() == Some(&0);
    let mut replaced = s.to_string();
    for at in chosen.into_iter().rev() {
        replaced = splice(&replaced, at, old.len(), new);
    }
    if !new.is_empty() {
        return Ok(Some(replaced));
    }
    let mut out = tidy(&replaced);
    if opens {
        out = capitalise(&out);
    }
    Ok(Some(out))
}

/// « l'agent » becoming « l'directeur », or « le directeur » « le agent »: the
/// article before the words would need a form only the base text settles.
fn breaks_elision(before: &str, next: &str) -> bool {
    static ELIDED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[^\p{L}])(?:l|d|qu|jusqu|lorsqu|puisqu)'$").unwrap()
    });
    static FULL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[^\p{L}])(?:le|la|de|que|jusque|lorsque|puisque) $").unwrap()
    });
    let Some(first) = next.chars().next().filter(|c| c.is_alphabetic()) else {
        return false;
    };
    let vowel = "aeiouyàâäéèêëîïôöùûüœAEIOUYÀÂÉÈÊÎÔÛŒ".contains(first);
    let h = matches!(first, 'h' | 'H');
    (ELIDED.is_match(before) && !vowel) || (FULL.is_match(before) && (vowel || h))
}

/// The words a deletion leaves at the head of a unit open it in upper case.
fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_lowercase() => f.to_uppercase().chain(c).collect(),
        _ => s.to_string(),
    }
}

/// The unit's end, from after the words `anchor`, worded anew.
/// The unit's end after `anchor` worded anew; struck out, the unit keeps its
/// closing stop.
fn rewrite_end(s: &str, anchor: &str, words: &str) -> Option<String> {
    let at = *occurrences(s, anchor).first()?;
    let end = at + anchor.len();
    if words.is_empty() {
        let close = s
            .trim_end()
            .chars()
            .last()
            .filter(|c| matches!(c, '.' | ';' | ':'));
        return Some(format!(
            "{}{}",
            s[..end].trim_end(),
            close.map(String::from).unwrap_or_default()
        ));
    }
    Some(splice(s, end, s.len() - end, words))
}

fn insert_at(s: &str, anchor: &str, words: &str, after: bool) -> Option<String> {
    if anchor.is_empty() {
        return None;
    }
    let at = *occurrences(s, anchor).first()?;
    Some(insert_spot(s, at, anchor.len(), words, after))
}

fn insert_every(s: &str, anchor: &str, words: &str, after: bool) -> Option<String> {
    let found = if anchor.is_empty() {
        Vec::new()
    } else {
        occurrences(s, anchor)
    };
    if found.is_empty() {
        return None;
    }
    Some(found.into_iter().rev().fold(s.to_string(), |acc, at| {
        insert_spot(&acc, at, anchor.len(), words, after)
    }))
}

/// `words` put after or before the `len` bytes standing at `at`.
fn insert_spot(s: &str, at: usize, len: usize, words: &str, after: bool) -> String {
    if after {
        let end = at + len;
        let sep = if words.starts_with([',', '.', ';', ':', ')']) {
            ""
        } else {
            " "
        };
        format!("{}{}{}{}", &s[..end], sep, words, &s[end..])
    } else {
        format!("{}{} {}", &s[..at], words, &s[at..])
    }
}

/// The occurrence of `words` the instruction ranks across the span, edited in place.
fn edit_at(
    w: &mut Wording,
    span: &Span,
    words: &str,
    occurrence: Option<Occurrence>,
    f: impl Fn(&str, usize) -> Result<String, Failure>,
) -> Result<(), Failure> {
    let Some(Occurrence::At(rank)) = occurrence else {
        return Err(Failure::Ambiguous("an occurrence not ranked".into()));
    };
    let spots: Vec<(usize, usize)> = match span {
        Span::Paras(r) => r
            .clone()
            .flat_map(|i| {
                occurrences(&w.paras[i], words)
                    .into_iter()
                    .map(move |at| (i, at))
            })
            .collect(),
        Span::Phrase { para, range } => occurrences(&w.paras[*para][range.clone()], words)
            .into_iter()
            .map(|at| (*para, range.start + at))
            .collect(),
    };
    let i = match rank {
        Rank::Nth(n) => (n as usize).checked_sub(1),
        Rank::FromEnd(k) => spots.len().checked_sub(k as usize + 1),
    };
    let (para, at) = *i
        .and_then(|i| spots.get(i))
        .ok_or(Failure::NoWords("the occurrence named".into()))?;
    w.paras[para] = f(&w.paras[para], at)?;
    w.paras.retain(|p| !p.is_empty());
    Ok(())
}

fn tidy(s: &str) -> String {
    let mut out = crate::wording::collapse_spaces(s);
    for (a, b) in [
        (" ,", ","),
        (" .", "."),
        (" ;", ";"),
        ("( ", "("),
        (" )", ")"),
        (",,", ","),
    ] {
        out = out.replace(a, b);
    }
    out.trim().to_string()
}

fn label_order(l: &Label) -> Option<(u32, u32)> {
    let name = match l {
        Label::Item(n) | Label::Letter(n) | Label::Part(n) | Label::Section(n) => n,
    };
    let mut it = name.split(' ');
    let head = it.next()?;
    let base = match l {
        Label::Item(_) => head.parse().ok()?,
        Label::Letter(_) | Label::Section(_) => head.chars().next()? as u32,
        Label::Part(_) => roman_value(head)?,
    };
    let suffix = match it.next() {
        None => 0,
        Some("bis") => 2,
        Some("ter") => 3,
        Some("quater") => 4,
        Some(_) => 5,
    };
    Some((base, suffix))
}

fn labelled_position(
    paras: &[String],
    scope: Range<usize>,
    label: &Label,
) -> Result<usize, Failure> {
    let want = label_order(label).ok_or(Failure::Ambiguous("a label without order".into()))?;
    let mut last_same: Option<usize> = None;
    for i in scope.clone() {
        let Some((l, _)) = label_of(&paras[i]) else {
            continue;
        };
        if std::mem::discriminant(&l) != std::mem::discriminant(label) {
            continue;
        }
        match label_order(&l) {
            Some(o) if o > want => return Ok(i),
            Some(o) if o == want => {
                return Err(Failure::Ambiguous("the label is already there".into()))
            }
            _ => last_same = Some(i),
        }
    }
    let after = last_same.ok_or(Failure::NoUnit("no unit of that kind".into()))?;
    let own = label_of(&paras[after])
        .map(|(l, _)| l)
        .ok_or(Failure::NoUnit("label".into()))?;
    Ok(labelled_span(paras, after..scope.end, &own).map_or(after + 1, |s| s.end))
}

fn roman_value(s: &str) -> Option<u32> {
    let digits: Vec<i64> = s
        .chars()
        .map(|c| match c {
            'I' => Some(1),
            'V' => Some(5),
            'X' => Some(10),
            'L' => Some(50),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let mut total = 0i64;
    for (k, d) in digits.iter().enumerate() {
        if digits.get(k + 1).is_some_and(|n| n > d) {
            total -= d;
        } else {
            total += d;
        }
    }
    u32::try_from(total).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::{read_act, ActArticle};

    fn run(state: &str, act: &str) -> Result<String, Failure> {
        let ins = read_act(
            "",
            &[ActArticle {
                num: "1",
                text: act,
            }],
        );
        let mut w = Wording::parse(state);
        let mut shift = None;
        for i in &ins {
            w = apply_in_act(&w, &i.target, i.op.as_ref().unwrap(), &mut shift)?;
        }
        Ok(w.render())
    }

    #[test]
    fn replaces_words_everywhere_in_the_unit() {
        let got = run(
            "La permanence du service de la justice est assurée.\nLe service de la justice est gratuit.",
            "A l'article L. 1, les mots : « service de la justice » sont remplacés par les mots : « service public de la justice ».",
        );
        assert_eq!(
            got.unwrap(),
            "La permanence du service public de la justice est assurée.\nLe service public de la justice est gratuit."
        );
    }

    #[test]
    fn inserts_after_an_alinea_and_deletes_an_item() {
        let state = "Il est composé :\n1° Du préfet ;\n2° Du maire ;\n3° Du juge.\nIl se réunit.";
        let got = run(
            state,
            "L'article 3 est ainsi modifié :\na) Après le premier alinéa, il est inséré un alinéa ainsi rédigé :\n« Il est présidé par le juge. » ;\nb) Le 2° est abrogé ;",
        );
        assert_eq!(got.unwrap(), "Il est composé :\nIl est présidé par le juge.\n1° Du préfet ;\n3° Du juge.\nIl se réunit.");
    }

    #[test]
    fn completes_an_alinea_before_its_full_stop() {
        let got = run(
            "Il comprend des membres.",
            "Le premier alinéa de l'article 2 est complété par les mots : « élus ».",
        );
        assert_eq!(got.unwrap(), "Il comprend des membres élus.");
        let got = run(
            "Il comprend des membres.",
            "L'article 2 est complété par une phrase ainsi rédigée : « Ils sont élus. »",
        );
        assert_eq!(got.unwrap(), "Il comprend des membres. Ils sont élus.");
    }

    #[test]
    fn rewrites_a_phrase_and_restores_an_item_in_order() {
        let got = run(
            "Il siège à Paris. Il juge en premier ressort.",
            "La seconde phrase de l'article 4 est ainsi rédigée : « Il juge en dernier ressort. »",
        );
        assert_eq!(
            got.unwrap(),
            "Il siège à Paris. Il juge en dernier ressort."
        );
        let got = run(
            "Il comprend :\n7° Le maire ;\n9° Le juge.",
            "A l'article 5, il est rétabli un 8° ainsi rédigé :\n« 8° Le préfet ; »",
        );
        assert_eq!(
            got.unwrap(),
            "Il comprend :\n7° Le maire ;\n8° Le préfet ;\n9° Le juge."
        );
    }

    #[test]
    fn words_are_whole_words_and_keep_their_spaces() {
        let got = run(
            "Les organismes et l'organisme agréé.",
            "A l'article 7, après le mot : « organisme », sont ajoutés les mots : « , groupement » ;",
        );
        assert_eq!(
            got.unwrap(),
            "Les organismes et l'organisme, groupement agréé."
        );
        let got = run(
            "Si la durée du contrat, renouvellement inclus, est de quatorze jours.",
            "A l'article L. 1251-36, les mots : «, renouvellement inclus » sont remplacés par les mots : « incluant son renouvellement ».",
        );
        assert_eq!(
            got.unwrap(),
            "Si la durée du contrat incluant son renouvellement, est de quatorze jours."
        );
        let got = run(
            "Il siège.\nLe préfet et le maire votent.",
            "Au second alinéa de l'article 5, les mots : « et le maire » sont supprimés.",
        );
        assert_eq!(got.unwrap(), "Il siège.\nLe préfet votent.");
    }

    #[test]
    fn an_item_running_to_the_end_of_its_article_takes_nothing_after_it() {
        let got = run(
            "Il comprend :\n1° Le maire ;\n2° Le juge.\nIl se réunit.",
            "A l'article 5, après le 2°, il est ajouté un 3° ainsi rédigé :\n« 3° Le préfet. »",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
        let got = run(
            "Il comprend :\n1° Le maire ;\n2° Le juge :\n- titulaire ;\n- suppléant.",
            "A l'article 5, après le 2°, il est ajouté un 3° ainsi rédigé :\n« 3° Le préfet. »",
        );
        assert_eq!(
            got.unwrap(),
            "Il comprend :\n1° Le maire ;\n2° Le juge :\n- titulaire ;\n- suppléant.\n3° Le préfet."
        );
    }

    #[test]
    fn a_unit_named_after_the_article_and_its_text() {
        let got = run(
            "Il comprend :\n1° Le maire ;\n2° Le maire adjoint.",
            "A l'article 3 du code général des collectivités territoriales, au 2°, le mot : « maire » est remplacé par le mot : « préfet ».",
        );
        assert_eq!(
            got.unwrap(),
            "Il comprend :\n1° Le maire ;\n2° Le préfet adjoint."
        );
    }

    #[test]
    fn the_end_after_words_and_a_head_left_by_a_deletion() {
        let got = run(
            "Le juge peut désigner un parent pour le représenter, conformément aux règles de la famille et du droit.",
            "A l'article 113, après le mot : « famille », la fin est ainsi rédigée : « ou de l'habilitation familiale. »",
        );
        assert_eq!(
            got.unwrap(),
            "Le juge peut désigner un parent pour le représenter, conformément aux règles de la famille ou de l'habilitation familiale."
        );
        let got = run(
            "Il recourt à la méthode prévue à l'article 3.",
            "A l'article 4, après le mot : « à », la fin est ainsi rédigée : « la méthode équivalente. »",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
        let got = run(
            "Lorsqu'il est tenu par un adhérent, ce document comporte l'identité.",
            "Au début de l'article 102, les mots : « Lorsqu'il est tenu par un adhérent, » sont supprimés.",
        );
        assert_eq!(got.unwrap(), "Ce document comporte l'identité.");
        let got = run(
            "Les cotisations et contributions dues.",
            "A l'article L. 133-5-10, les mots : « et contributions » sont remplacés par les mots : « , les contributions et la retenue » ;",
        );
        assert_eq!(
            got.unwrap(),
            "Les cotisations, les contributions et la retenue dues."
        );
    }

    #[test]
    fn the_end_struck_out_after_words() {
        let got = run(
            "Le préfet saisit l'établissement de santé ou établissement médico-social dans le cadre du plan. Il statue.",
            "A l'article 4, après le mot : « médico-social », la fin de la première phrase est supprimée.",
        );
        assert_eq!(
            got,
            Ok("Le préfet saisit l'établissement de santé ou établissement médico-social. Il statue.".into())
        );
        let got = run(
            "Le comité se réunit à la fin de l'année.",
            "A la fin de l'article 4, les mots : « de l'année » sont remplacés par les mots : « du semestre ».",
        );
        assert_eq!(got, Ok("Le comité se réunit à la fin du semestre.".into()));
    }

    #[test]
    fn words_placed_by_words_the_unit_holds_twice_stop_unless_the_occurrence_is_named() {
        let got = run(
            "Les autorisations devenues caduques en vertu de l'article 3 et celles devenues caduques avant lui.",
            "A l'article 4, après les mots : « devenues caduques », sont insérés les mots : « ou résiliées ».",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
        let got = run(
            "Les établissements de crédit déclarent. Les établissements de crédit paient.",
            "A l'article 4, après chaque occurrence des mots : « établissements de crédit », sont insérés les mots : « et les sociétés de financement ».",
        );
        assert_eq!(got, Ok("Les établissements de crédit et les sociétés de financement déclarent. Les établissements de crédit et les sociétés de financement paient.".into()));
        let got = run(
            "Les modalités de calcul et les modalités de versement.",
            "A l'article 4, après la deuxième occurrence du mot : « modalités » sont ajoutés les mots : « d'affectation ou ».",
        );
        assert_eq!(
            got,
            Ok("Les modalités de calcul et les modalités d'affectation ou de versement.".into())
        );
        let got = run(
            "Le décret fixe le décret.",
            "A l'article 4, la dernière occurrence du mot : « décret » est remplacée par le mot : « règlement ».",
        );
        assert_eq!(got, Ok("Le décret fixe le règlement.".into()));
    }

    #[test]
    fn words_whose_article_would_change_form_stop() {
        let got = run(
            "Le conseil économique et financier et l'agent comptable signent.",
            "A l'article 6, les mots : « agent comptable » sont remplacés par les mots : « directeur comptable et financier ».",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
        let got = run(
            "Le directeur signe.",
            "A l'article 6, les mots : « directeur » sont remplacés par les mots : « agent comptable ».",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
    }

    #[test]
    fn an_alinea_counted_past_alineas_the_act_added_stops() {
        let state = "Premier.\nDeuxième.\nTroisième.\nQuatrième.";
        let got = run(
            state,
            "L'article 2 est ainsi modifié :\n1° Après le deuxième alinéa, il est inséré un alinéa ainsi rédigé :\n« Nouveau. »\n2° Le troisième alinéa est supprimé.",
        );
        assert!(matches!(got, Err(Failure::Ambiguous(_))));
        let got = run(
            state,
            "L'article 2 est ainsi modifié :\n1° Après le deuxième alinéa, il est inséré un alinéa ainsi rédigé :\n« Nouveau. »\n2° Le premier alinéa est complété par les mots : « et suite » ;\n3° Le dernier alinéa est supprimé.",
        );
        assert_eq!(
            got,
            Ok("Premier et suite.\nDeuxième.\nNouveau.\nTroisième.".into())
        );
    }

    #[test]
    fn missing_words_fail() {
        let got = run(
            "Il siège à Paris.",
            "A l'article 4, le mot : « Lyon » est remplacé par le mot : « Lille ».",
        );
        assert!(matches!(got, Err(Failure::NoWords(_))));
    }
}
