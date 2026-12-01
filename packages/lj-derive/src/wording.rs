//! An article's wording in the units an instruction counts: alinéas, the
//! labels that open an alinéa (roman part, numbered and lettered item), phrases.

use std::ops::Range;

/// One alinéa per line, blank lines dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wording {
    pub paras: Vec<String>,
}

impl Wording {
    pub fn parse(text: &str) -> Self {
        Wording {
            paras: text
                .lines()
                .map(|l| collapse_spaces(l.trim()))
                .filter(|l| !l.is_empty())
                .collect(),
        }
    }

    pub fn render(&self) -> String {
        self.paras.join("\n")
    }
}

pub(crate) fn collapse_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(c);
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    Part(String),
    /// A capital letter between the roman part and the numbered item (« A.- »).
    Section(String),
    Item(String),
    Letter(String),
}

impl Label {
    pub fn level(&self) -> u8 {
        match self {
            Label::Part(_) => 1,
            Label::Section(_) => 2,
            Label::Item(_) => 3,
            Label::Letter(_) => 4,
        }
    }
}

const LATIN: [&str; 9] = [
    "bis",
    "ter",
    "quater",
    "quinquies",
    "sexies",
    "septies",
    "octies",
    "nonies",
    "decies",
];

fn latin_suffix(rest: &str) -> (Option<&'static str>, &str) {
    let t = rest.trim_start();
    for l in LATIN {
        if let Some(after) = t.strip_prefix(l) {
            if after.chars().next().is_none_or(|c| !c.is_alphanumeric()) {
                return (Some(l), after);
            }
        }
    }
    (None, rest)
}

fn named(base: &str, suffix: Option<&str>) -> String {
    match suffix {
        Some(x) => format!("{base} {x}"),
        None => base.to_string(),
    }
}

/// The label an alinéa opens with, and the byte offset where its text starts.
pub fn label_of(para: &str) -> Option<(Label, usize)> {
    let s = para;
    let roman_len = s
        .chars()
        .take_while(|c| matches!(c, 'I' | 'V' | 'X' | 'L'))
        .count();
    if roman_len > 0 && is_roman(&s[..roman_len]) {
        let (suffix, rest) = latin_suffix(&s[roman_len..]);
        let r = rest.trim_start();
        if r.starts_with(['.', '-', '\u{2013}', '\u{2014}', '\u{2015}', ')']) {
            let skip = r
                .char_indices()
                .find(|(_, c)| {
                    !matches!(
                        c,
                        '.' | '-' | '\u{2013}' | '\u{2014}' | '\u{2015}' | ')' | ' ' | '\u{a0}'
                    )
                })
                .map(|(i, _)| i)
                .unwrap_or(r.len());
            return Some((
                Label::Part(named(&s[..roman_len], suffix)),
                s.len() - r.len() + skip,
            ));
        }
    }
    let mut head = s.chars();
    if let (Some(c @ 'A'..='Z'), Some(d @ ('.' | ')'))) = (head.next(), head.next()) {
        let r = s[2..].trim_start();
        let dashed = r.starts_with(['-', '\u{2013}', '\u{2014}', '\u{2015}']);
        if d == ')' || dashed {
            let r = r.trim_start_matches(['-', '\u{2013}', '\u{2014}', '\u{2015}', ' ', '\u{a0}']);
            return Some((Label::Section(c.to_string()), s.len() - r.len()));
        }
    }
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        if let Some(after) = s[digits..].strip_prefix('°') {
            let (suffix, after) = latin_suffix(after);
            return Some((
                Label::Item(named(&s[..digits], suffix)),
                s.len() - after.trim_start().len(),
            ));
        }
    }
    let letters = s.chars().take_while(|c| c.is_ascii_lowercase()).count();
    if (1..=2).contains(&letters) {
        let (suffix, rest) = latin_suffix(&s[letters..]);
        if let Some(after) = rest.trim_start().strip_prefix(')') {
            return Some((
                Label::Letter(named(&s[..letters], suffix)),
                s.len() - after.trim_start().len(),
            ));
        }
    }
    None
}

pub(crate) fn is_roman(s: &str) -> bool {
    matches!(
        s,
        "I" | "II"
            | "III"
            | "IV"
            | "V"
            | "VI"
            | "VII"
            | "VIII"
            | "IX"
            | "X"
            | "XI"
            | "XII"
            | "XIII"
            | "XIV"
            | "XV"
            | "XVI"
            | "XVII"
            | "XVIII"
            | "XIX"
            | "XX"
    )
}

/// The alinéas a labelled unit spans inside `scope`: the one that opens with
/// the label, and those after it down to the next label of its level or higher.
pub fn labelled_span(paras: &[String], scope: Range<usize>, want: &Label) -> Option<Range<usize>> {
    let start = scope
        .clone()
        .find(|&i| label_of(&paras[i]).is_some_and(|(l, _)| &l == want))?;
    let end = (start + 1..scope.end)
        .find(|&i| label_of(&paras[i]).is_some_and(|(l, _)| l.level() <= want.level()))
        .unwrap_or(scope.end);
    Some(start..end)
}

/// The phrases of an alinéa. A phrase ends on `.`, `!` or `?` before a space
/// and a capital or a quote, an abbreviation (`art.`, `L.`, `n°`) excepted.
pub fn phrases(para: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<(usize, char)> = para.char_indices().collect();
    for k in 0..chars.len() {
        let (i, c) = chars[k];
        if !matches!(c, '.' | '!' | '?') {
            continue;
        }
        if chars.get(k + 1).map(|x| x.1) != Some(' ') {
            continue;
        }
        let Some(&(j, after)) = chars.get(k + 2) else {
            continue;
        };
        if !(after.is_uppercase() || after == '«') {
            continue;
        }
        if c == '.' && is_abbreviation(&para[start..i]) {
            continue;
        }
        out.push(start..i + c.len_utf8());
        start = j;
    }
    if start < para.len() {
        out.push(start..para.len());
    }
    out
}

fn is_abbreviation(before: &str) -> bool {
    let word: Vec<char> = before
        .chars()
        .rev()
        .take_while(|c| c.is_alphanumeric())
        .collect();
    let word: String = word.into_iter().rev().collect();
    if word.chars().count() == 1 && word.chars().all(|c| c.is_uppercase()) {
        return true;
    }
    matches!(
        word.as_str(),
        "art" | "Art" | "MM" | "M" | "Mme" | "n" | "al" | "cf" | "p" | "c" | "ss" | "Ier" | "LO"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_by_level() {
        assert_eq!(
            label_of("II.-La loi").map(|x| x.0),
            Some(Label::Part("II".into()))
        );
        assert_eq!(
            label_of("III. - Le").map(|x| x.0),
            Some(Label::Part("III".into()))
        );
        assert_eq!(
            label_of("9° D'une").map(|x| x.0),
            Some(Label::Item("9".into()))
        );
        assert_eq!(
            label_of("2° bis Le").map(|x| x.0),
            Some(Label::Item("2 bis".into()))
        );
        assert_eq!(
            label_of("b) Il est").map(|x| x.0),
            Some(Label::Letter("b".into()))
        );
        assert_eq!(
            label_of("B.-A la sous-section").map(|x| x.0),
            Some(Label::Section("B".into()))
        );
        assert_eq!(
            label_of("C. - Le").map(|x| x.0),
            Some(Label::Section("C".into()))
        );
        assert_eq!(label_of("L. 111-2 est"), None);
        assert_eq!(label_of("Il est"), None);
        assert_eq!(label_of("Le I"), None);
        let (_, at) = label_of("II.-La loi").unwrap();
        assert_eq!(&"II.-La loi"[at..], "La loi");
    }

    #[test]
    fn a_numbered_item_spans_its_letters() {
        let w = Wording::parse(
            "Il comprend :\n1° Le maire ;\na) adjoint\nb) suppléant\n2° Le préfet.\nFin.",
        );
        let all = 0..w.paras.len();
        assert_eq!(
            labelled_span(&w.paras, all.clone(), &Label::Item("1".into())),
            Some(1..4)
        );
        assert_eq!(
            labelled_span(&w.paras, all, &Label::Item("2".into())),
            Some(4..6)
        );
    }

    #[test]
    fn phrases_skip_abbreviations() {
        let p = "Voir l'art. L. 111-2 du code. Sa gratuité est assurée. « Il » dit.";
        let r: Vec<&str> = phrases(p).into_iter().map(|r| &p[r]).collect();
        assert_eq!(
            r,
            vec![
                "Voir l'art. L. 111-2 du code.",
                "Sa gratuité est assurée.",
                "« Il » dit."
            ]
        );
    }
}
