//! The forms of an Arabic query word: the index keeps a clitic glued to its word
//! (« بالإفراغ » is one token), so a query word is searched with its forms.

use std::collections::BTreeSet;

// Two clitics on one word, or a clitic before a suffix, would lift 3,918 hits to 3,968 on 20
// queries over 2,847 Moroccan decisions (22/11/2026), for ten times the terms at ~0.8 ms each.
const CLITICS: [&str; 3] = ["و", "ب", "ل"];
const ARTICLES: [&str; 4] = ["ال", "وال", "بال", "لل"];
const PRONOUNS: [&str; 5] = ["ه", "ها", "هم", "هما", "ي"];
const ENDINGS: [&str; 2] = ["ات", "ين"];
/// Prepositions a query writes apart, searched as typed.
pub const PARTICLES: [&str; 4] = ["في", "عن", "من", "على"];

fn is_letter(c: char) -> bool {
    ('\u{0621}'..='\u{064A}').contains(&c)
}

/// The other forms of `word`, none when it is not an Arabic word of letters alone: its
/// core with a plural ending or a pronoun suffix, before which ة is written ت, with one
/// clitic, or with the article, bare, after a clitic or with a plural ending.
pub fn forms(word: &str) -> Vec<String> {
    if word.chars().count() < 2 || !word.chars().all(is_letter) || PARTICLES.contains(&word) {
        return Vec::new();
    }
    let mut out = BTreeSet::new();
    for core in cores(word) {
        let (ended, pronoun_stem): (Vec<String>, String) = match core.strip_suffix('ة') {
            Some(stem) => (vec![core.clone(), format!("{stem}ات")], format!("{stem}ت")),
            None => (
                std::iter::once(core.clone())
                    .chain(ENDINGS.iter().map(|e| format!("{core}{e}")))
                    .collect(),
                core.clone(),
            ),
        };
        out.extend(PRONOUNS.iter().map(|p| format!("{pronoun_stem}{p}")));
        out.extend(CLITICS.iter().map(|c| format!("{c}{core}")));
        for article in ARTICLES {
            out.extend(ended.iter().map(|e| format!("{article}{e}")));
        }
        out.extend(ended);
    }
    out.remove(word);
    out.into_iter().collect()
}

/// Whether `query` is written in Arabic: most of its letters are in that script.
pub fn is_arabic(query: &str) -> bool {
    let (arabic, letters) = query
        .chars()
        .filter(|c| c.is_alphabetic())
        .fold((0, 0), |(arabic, letters), c| {
            (arabic + usize::from(in_arabic_script(c)), letters + 1)
        });
    arabic * 2 > letters
}

fn in_arabic_script(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}'
        | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// The forms of the Arabic words of `query`, in one string; none when it holds no
/// Arabic word.
pub fn query_forms(query: &str) -> Option<String> {
    let mut seen = BTreeSet::new();
    let forms: Vec<String> = crate::body_tok::tokenize(query)
        .iter()
        .flat_map(|word| forms(word))
        .filter(|form| seen.insert(form.clone()))
        .collect();
    (!forms.is_empty()).then(|| forms.join(" "))
}

/// The word without its article and the clitic before it, a nisba adjective in both
/// genders, and an initial hamza'd alef also bare.
fn cores(word: &str) -> BTreeSet<String> {
    let core = ARTICLES
        .iter()
        .find_map(|article| word.strip_prefix(article))
        .filter(|core| core.chars().count() >= 3)
        .unwrap_or(word);
    let mut cores = BTreeSet::from([core.to_string()]);
    if let Some(masculine) = core.strip_suffix('ة').filter(|c| c.ends_with('ي')) {
        cores.insert(masculine.to_string());
    } else if core.ends_with('ي') {
        cores.insert(format!("{core}ة"));
    }
    for c in cores.clone() {
        if let Some(rest) = c.strip_prefix(['أ', 'إ', 'آ']) {
            cores.insert(format!("ا{rest}"));
        }
    }
    cores
}

#[cfg(test)]
mod tests {
    use super::{forms, is_arabic, query_forms};

    #[test]
    fn a_word_is_searched_with_its_clitics_its_suffixes_and_its_endings() {
        let eviction = forms("الإفراغ");
        for form in [
            "بالإفراغ",
            "والإفراغ",
            "للإفراغ",
            "إفراغ",
            "بإفراغ",
            "الافراغ",
            "إفراغه",
        ] {
            assert!(eviction.contains(&form.to_string()), "{form}");
        }
        let maintenance = forms("نفقة");
        for form in ["النفقة", "بنفقة", "نفقتها", "نفقات", "والنفقات"]
        {
            assert!(maintenance.contains(&form.to_string()), "{form}");
        }
        assert!(forms("التجاري").contains(&"التجارية".to_string()));
        assert!(forms("التقصيرية").contains(&"التقصيري".to_string()));
        assert!(!eviction.contains(&"الإفراغ".to_string()));
        let work = forms("بالشغل");
        for form in ["الشغل", "شغل", "والشغل", "للشغل"] {
            assert!(work.contains(&form.to_string()), "{form}");
        }
    }

    #[test]
    fn a_particle_a_latin_word_and_a_vocalised_word_keep_their_one_form() {
        for word in ["في", "bail", "مَحمد", "2023/15", "ب"] {
            assert!(forms(word).is_empty(), "{word}");
        }
        assert_eq!(query_forms("résiliation du bail"), None);
    }

    #[test]
    fn a_query_is_arabic_when_most_of_its_letters_are() {
        assert!(is_arabic("الكراء التجاري"));
        assert!(is_arabic("dahir 1-11-178 الالتزامات والعقود"));
        assert!(!is_arabic("bail commercial الكراء"));
        assert!(!is_arabic("article 1240 du code civil"));
        assert!(!is_arabic("2023/15"));
    }
}
