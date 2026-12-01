//! A text that replaced another under the same name, renumbering its articles: which of
//! the two a citation naming no version reads, by the date of the decision that cites it.

use std::sync::LazyLock;

use jiff::civil::Date;

/// From `since` the successor is in force; until `settled` the courts still cite the
/// predecessor by the name both texts share.
const TEXT_SUCCESSIONS_TSV: &str = include_str!("../data/text_successions.tsv");

struct Succession {
    predecessor: &'static str,
    successor: &'static str,
    since: Date,
    settled: Date,
}

static SUCCESSIONS: LazyLock<Vec<Succession>> = LazyLock::new(|| {
    TEXT_SUCCESSIONS_TSV
        .lines()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let [predecessor, successor, since, settled] = l.split('\t').collect::<Vec<_>>()[..]
            else {
                panic!("text_successions.tsv: predecessor, successor, since, settled")
            };
            Succession {
                predecessor,
                successor,
                since: since.parse().expect("text_successions.tsv: a date"),
                settled: settled.parse().expect("text_successions.tsv: a date"),
            }
        })
        .collect()
});

/// The text a citation of `uid` naming no version reads in a decision of `date`: what its
/// predecessor reads on that date before `since`, none until `settled` or without a date,
/// else `uid`.
pub fn version_on(uid: &str, date: Option<Date>) -> Option<&str> {
    let Some(s) = SUCCESSIONS.iter().find(|s| s.successor == uid) else {
        return Some(uid);
    };
    match date? {
        d if d < s.since => version_on(s.predecessor, Some(d)),
        d if d < s.settled => None,
        _ => Some(uid),
    }
}

/// The day a successor replaced `uid`, its rows closed on it.
pub fn replaced_on(uid: &str) -> Option<Date> {
    SUCCESSIONS
        .iter()
        .find(|s| s.predecessor == uid)
        .map(|s| s.since)
}

/// The text that replaced `uid` under its name.
pub fn successor_of(uid: &str) -> Option<&'static str> {
    SUCCESSIONS
        .iter()
        .find(|s| s.predecessor == uid)
        .map(|s| s.successor)
}

/// The day `uid` came into force replacing its predecessor.
pub fn in_force_since(uid: &str) -> Option<Date> {
    SUCCESSIONS
        .iter()
        .find(|s| s.successor == uid)
        .map(|s| s.since)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUS_2010: &str = "OHADA/ACTE-UNIFORME-2010-ORGANISATION-DES-SURETES";
    const AUS_1997: &str = "OHADA/ACTE-UNIFORME-1997-ORGANISATION-DES-SURETES";

    #[test]
    fn a_successor_reads_by_the_decision_date() {
        let on = |d: &str| version_on(AUS_2010, Some(d.parse().unwrap()));
        assert_eq!(on("2011-05-15"), Some(AUS_1997));
        assert_eq!(on("2011-05-16"), None);
        assert_eq!(on("2023-05-15"), None);
        assert_eq!(on("2023-05-16"), Some(AUS_2010));
        assert_eq!(version_on(AUS_2010, None), None);
        assert_eq!(version_on(AUS_1997, None), Some(AUS_1997));
    }

    #[test]
    fn a_code_replaced_twice_reads_the_one_in_force_on_the_decision_date() {
        let on = |d: &str| version_on("MA/CODE-PROCEDURE-CIVILE", Some(d.parse().unwrap()));
        assert_eq!(on("1970-06-01"), Some("MA/CODE-PROCEDURE-CIVILE-1913"));
        assert_eq!(on("1976-06-01"), None);
        assert_eq!(on("1990-06-01"), Some("MA/CODE-PROCEDURE-CIVILE-1974"));
        assert_eq!(on("2026-08-22"), Some("MA/CODE-PROCEDURE-CIVILE-1974"));
        assert_eq!(on("2027-06-01"), None);
        assert_eq!(on("2031-08-23"), Some("MA/CODE-PROCEDURE-CIVILE"));
    }
}
