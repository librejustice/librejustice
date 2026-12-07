//! Seats held: their decisions are loaded, summarised and embedded, and served to no reader
//! until their section opens. A decision is held when its `seat_paths` names one of them.

use std::sync::OnceLock;

/// The held seats, each a first path segment. Opening one is removing it here.
pub const HELD_SEATS: &[&str] = &["US"];

static SERVED: OnceLock<()> = OnceLock::new();

/// Serves the held seats to this process's readers, on the beta. What is written for every
/// reader (counts, sitemaps, suggestions) reads [`HELD_SEATS`], never this.
pub fn serve() {
    let _ = SERVED.set(());
}

/// The seats this process's readers are not served.
pub fn seats() -> &'static [&'static str] {
    if SERVED.get().is_some() {
        &[]
    } else {
        HELD_SEATS
    }
}

fn array(seats: &[&str]) -> String {
    let quoted: Vec<String> = seats.iter().map(|s| format!("'{s}'")).collect(); // sql-splice-ok: seat codes from HELD_SEATS
    format!("ARRAY[{}]::text[]", quoted.join(", "))
}

/// SQL: true when the `text[]` expression `paths` names none of `seats`, a NULL included.
pub fn served_in(paths: &str, seats: &[&str]) -> String {
    if seats.is_empty() {
        "true".to_string()
    } else {
        format!("NOT coalesce({paths} && {}, false)", array(seats))
    }
}

/// SQL: true when the decision's `paths` names no seat held from this process's readers.
pub fn served(paths: &str) -> String {
    served_in(paths, seats())
}

/// SQL: true when a passage's `scope_seat` is not held from this process's readers.
pub fn served_scope(scope_seat: &str) -> String {
    match seats() {
        [] => "true".to_string(),
        held => format!(
            "({scope_seat} IS NULL OR {scope_seat} <> ALL({}))",
            array(held)
        ),
    }
}

/// pg_search query matching the decisions of `seats`, for a `must_not`.
pub fn bm25_in(seats: &[&str]) -> Option<String> {
    (!seats.is_empty()).then(|| {
        let terms: Vec<String> = seats
            .iter()
            .map(|s| format!("paradedb.term('seat_paths', '{s}')")) // sql-splice-ok: seat codes from HELD_SEATS
            .collect();
        format!("paradedb.term_set(terms => ARRAY[{}])", terms.join(", "))
    })
}

/// pg_search query matching the decisions held from this process's readers.
pub fn bm25() -> Option<String> {
    bm25_in(seats())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_seat_is_matched_as_a_whole_segment() {
        assert_eq!(
            served_in("d.seat_paths", &["US"]),
            "NOT coalesce(d.seat_paths && ARRAY['US']::text[], false)"
        );
        assert_eq!(served_in("d.seat_paths", &[]), "true");
        assert_eq!(bm25_in(&[]), None);
    }
}
