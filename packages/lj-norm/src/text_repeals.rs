//! A text, or some of its articles, repealed by a text that does not take its name: the day
//! its rows close, as the repealing provision `by` gives it.

use std::sync::LazyLock;

use jiff::civil::Date;

const TEXT_REPEALS_TSV: &str = include_str!("../data/text_repeals.tsv");

struct Repeal {
    uid: &'static str,
    /// Empty when the whole text is repealed.
    articles: Vec<&'static str>,
    on: Date,
}

static REPEALS: LazyLock<Vec<Repeal>> = LazyLock::new(|| {
    TEXT_REPEALS_TSV
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let [uid, articles, on, _by] = l.split('\t').collect::<Vec<_>>()[..] else {
                panic!("text_repeals.tsv: uid, articles, repealed_on, by")
            };
            Repeal {
                uid,
                articles: articles.split(',').filter(|a| !a.is_empty()).collect(),
                on: on.parse().expect("text_repeals.tsv: a date"),
            }
        })
        .collect()
});

/// The day the article `num_key` of `uid` was repealed, with its whole text or alone.
pub fn repealed_on(uid: &str, num_key: &str) -> Option<Date> {
    REPEALS
        .iter()
        .find(|r| r.uid == uid && (r.articles.is_empty() || r.articles.contains(&num_key)))
        .map(|r| r.on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeal_closes_its_whole_text_or_the_articles_it_lists() {
        let day = Some("2026-08-23".parse().unwrap());
        assert_eq!(repealed_on("MA/LOI-53-95", "premier"), day);
        assert_eq!(repealed_on("MA/LOI-42-10", "4"), day);
        assert_eq!(repealed_on("MA/LOI-42-10", "13"), day);
        assert_eq!(repealed_on("MA/LOI-42-10", "6"), None);
        assert_eq!(repealed_on("MA/LOI-42-10", "14"), None);
    }
}
