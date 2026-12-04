//! The amounts a point of the bodily-injury survey opens its decision on, carried
//! by the fragment `#somme=4000,28.33`, and every place the text writes one of them.

use std::ops::Range;

use super::decision_body::SectionHits;

const KEY: &str = "#somme=";
const GROUP: [char; 6] = [' ', '.', '\'', '\u{a0}', '\u{202f}', '\u{2009}'];

/// An amount to find, and how far from it a written number may stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amount {
    pub euros: f64,
    pub within: f64,
}

/// The fragment that opens a decision on `amounts`: a whole number stands for every
/// amount that rounds to it, a number with cents for itself.
pub fn fragment(amounts: impl IntoIterator<Item = f64>) -> String {
    let mut written: Vec<String> = amounts
        .into_iter()
        .map(|v| match (v - v.round()).abs() < 0.005 {
            true => format!("{v:.0}"),
            false => format!("{v:.2}"),
        })
        .collect();
    written.dedup();
    format!("{KEY}{}", written.join(","))
}

pub fn parse(hash: &str) -> Vec<Amount> {
    let Some(list) = hash.strip_prefix(KEY) else {
        return Vec::new();
    };
    list.split(',')
        .filter_map(|v| {
            let euros: f64 = v.parse().ok()?;
            let within = if v.contains('.') { 0.005 } else { 0.5 };
            Some(Amount { euros, within })
        })
        .collect()
}

/// Where `text` writes one of `amounts`, in codepoints, « 4 000 € » as « 4000,00 ».
pub fn marks(text: &str, amounts: &[Amount]) -> Vec<Range<usize>> {
    if amounts.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let value = |a: usize, b: usize| {
        chars[a..b].iter().fold(0.0, |v, c| {
            v * 10.0 + f64::from(c.to_digit(10).unwrap_or(0))
        })
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !digit(i) {
            i += 1;
            continue;
        }
        let start = i;
        while digit(i) {
            i += 1;
        }
        let mut whole = value(start, i);
        if i - start <= 3 {
            while chars.get(i).is_some_and(|c| GROUP.contains(c))
                && (1..=3).all(|k| digit(i + k))
                && !digit(i + 4)
            {
                whole = whole * 1000.0 + value(i + 1, i + 4);
                i += 4;
            }
        }
        let mut cents = 0.0;
        if matches!(chars.get(i), Some(',' | '.')) && digit(i + 1) && !digit(i + 3) {
            let end = if digit(i + 2) { i + 3 } else { i + 2 };
            cents = value(i + 1, end) * if end == i + 2 { 10.0 } else { 1.0 };
            i = end;
        }
        let written = whole + cents / 100.0;
        if amounts
            .iter()
            .any(|a| (written - a.euros).abs() <= a.within)
        {
            out.push(start..i);
        }
    }
    out
}

/// The mark the page opens on, by its rank in the text: the first one in the reasons,
/// else the last one before the operative part, else the first.
pub fn landing(section_ids: &[String], hits: &[SectionHits]) -> Option<usize> {
    let kind = |id: &str| match id.rsplit_once('-') {
        Some((kind, n)) if n.parse::<u32>().is_ok() => kind.to_string(),
        _ => id.to_string(),
    };
    let sections: Vec<String> = section_ids
        .iter()
        .zip(hits)
        .flat_map(|(id, paragraphs)| {
            let k = kind(id);
            paragraphs.iter().flatten().map(move |_| k.clone())
        })
        .collect();
    let operative = sections
        .iter()
        .position(|k| k == "dispositif")
        .unwrap_or(sections.len());
    sections
        .iter()
        .position(|k| k == "motivations")
        .or(operative.checked_sub(1))
        .or((!sections.is_empty()).then_some(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, hash: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        marks(text, &parse(hash))
            .into_iter()
            .map(|r| chars[r].iter().collect())
            .collect()
    }

    #[test]
    fn an_amount_is_found_however_the_decision_writes_it() {
        let text = "alloue 4 000 € puis 4.000 euros, 4000,00 € et 4\u{202f}000 ; en 2015 500 euros ; 14 000 €";
        assert_eq!(
            found(text, "#somme=4000"),
            ["4 000", "4.000", "4000,00", "4\u{202f}000"]
        );
        assert_eq!(
            found("28,33 € ou 28,3 € ou 28 €", "#somme=28.33"),
            ["28,33"]
        );
        assert_eq!(
            found("une somme de 1 234,56 €", "#somme=1235"),
            ["1 234,56"]
        );
        assert_eq!(
            found(
                "2 550 € par point, soit 25 500 €",
                &fragment([2550.0, 25500.0])
            ),
            ["2 550", "25 500"]
        );
        assert!(found(text, "#motivations").is_empty());
    }

    #[test]
    fn the_page_lands_in_the_reasons_else_before_the_operative_part() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let one = || vec![vec![0..1]];
        assert_eq!(
            landing(
                &ids(&["expose", "motivations", "dispositif"]),
                &[one(), one(), one()]
            ),
            Some(1)
        );
        assert_eq!(
            landing(
                &ids(&["expose", "moyens-2", "dispositif"]),
                &[one(), one(), one()]
            ),
            Some(1)
        );
        assert_eq!(landing(&ids(&["dispositif"]), &[one()]), Some(0));
        assert_eq!(
            landing(&ids(&["texte-integral"]), &[vec![vec![0..1, 3..4]]]),
            Some(1)
        );
        assert_eq!(landing(&ids(&["expose"]), &[vec![vec![]]]), None);
    }
}
