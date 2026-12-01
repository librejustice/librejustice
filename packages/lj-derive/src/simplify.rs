//! Instructions are matched masked (`qqNqq` per quote), lower case, unaccented.

use std::sync::LazyLock;

use regex::Regex;

pub struct Masked {
    pub text: String,
    pub quotes: Vec<String>,
}

const OPEN: [char; 2] = ['«', '\u{201c}'];

fn close_of(open: char) -> char {
    match open {
        '«' => '»',
        '\u{201c}' => '\u{201d}',
        _ => '"',
    }
}

/// Masks `« … »`, `“ … ”` and `" … "` spans, nested « » counted.
pub fn mask(line: &str) -> Masked {
    let mut text = String::with_capacity(line.len());
    let mut quotes = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let is_open = OPEN.contains(&c) || (c == '"' && chars[i + 1..].contains(&'"'));
        if is_open {
            let close = close_of(c);
            let mut depth = 1;
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == close {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                } else if chars[j] == c && c != '"' {
                    depth += 1;
                }
                j += 1;
            }
            if j < chars.len() {
                let inner: String = chars[i + 1..j].iter().collect();
                text.push_str(&format!(" qq{}qq ", quotes.len()));
                quotes.push(clean_payload(&inner));
                i = j + 1;
                continue;
            }
        }
        text.push(c);
        i += 1;
    }
    Masked {
        text: simplify(&text),
        quotes,
    }
}

pub fn clean_payload(s: &str) -> String {
    crate::wording::collapse_spaces(&canonical(s))
}

/// The characters a source writes two ways, written one way.
/// The older JORF writes « as `<<` and the degree of 1° as a letter o.
static OLD_DEGREE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d+)o\b").unwrap());
static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(\d{2,5});?").unwrap());

pub fn canonical(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c {
            '\u{2019}' | '\u{2018}' | '\u{02bc}' => '\'',
            '\u{a0}' | '\u{202f}' | '\u{2009}' => ' ',
            c => c,
        })
        .collect();
    let s = s.replace("<<", "«").replace(">>", "»");
    let s = ENTITY.replace_all(&s, |c: &regex::Captures| {
        c[1].parse()
            .ok()
            .and_then(char::from_u32)
            .map_or_else(|| c[0].to_string(), String::from)
    });
    OLD_DEGREE.replace_all(&s, "${1}°").into_owned()
}

pub fn simplify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let m = match c {
            'à' | 'â' | 'ä' | 'À' | 'Â' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' => 'e',
            'î' | 'ï' | 'Î' => 'i',
            'ô' | 'ö' | 'Ô' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' | 'Ç' => 'c',
            'œ' | 'Œ' => 'o',
            '\u{2019}' | '\u{2018}' | '\u{02bc}' => '\'',
            '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2010}' | '\u{2011}' => '-',
            '\u{a0}' | '\u{202f}' | '\u{2009}' | '\t' => ' ',
            c => c.to_lowercase().next().unwrap_or(c),
        };
        if m == ' ' && (out.is_empty() || out.ends_with(' ')) {
            continue;
        }
        out.push(m);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_nested_quotes() {
        let m =
            mask("les mots : « service de la « justice » » sont remplacés par les mots : « X »");
        assert_eq!(m.quotes, vec!["service de la « justice »", "X"]);
        assert_eq!(
            m.text,
            "les mots : qq0qq sont remplaces par les mots : qq1qq"
        );
    }

    #[test]
    fn masks_curly_and_straight_quotes() {
        let m = mask(
            "les mots \u{201c}comité technique\u{201d} sont remplacés par les mots \"comités\"",
        );
        assert_eq!(m.quotes, vec!["comité technique", "comités"]);
    }
}
