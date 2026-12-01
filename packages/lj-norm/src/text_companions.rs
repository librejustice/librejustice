//! Texts a reader reads together: the parts of one code, an old code and the new one replacing it
//! book by book.

const TEXT_COMPANIONS_TSV: &str = include_str!("../data/text_companions.tsv");

/// The texts read with `uid`, in the table's order.
pub fn companions_of(uid: &str) -> Vec<&'static str> {
    TEXT_COMPANIONS_TSV
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let (text, companion) = l
                .split_once('\t')
                .expect("text_companions.tsv: text, companion");
            match uid {
                u if u == text => Some(companion),
                u if u == companion => Some(text),
                _ => None,
            }
        })
        .collect()
}
