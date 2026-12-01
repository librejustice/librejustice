//! A long notice read from one of its pages, so that a recueil of several megabytes never
//! reaches a client whole: the act holding the page when it fits one answer, else the pages
//! from it on.

use std::ops::RangeInclusive;

/// Characters one `get_notice` answer serves: three recueils in four fit whole, and the window,
/// sent twice as text and as structured content, stays under the 25,000 tokens some clients take.
pub const WINDOW_CHARS: usize = 40_000;

/// The pages one answer serves, numbered from 1.
#[derive(Debug, PartialEq)]
pub struct PageWindow {
    pub text: String,
    pub first: usize,
    pub last: usize,
    /// The notice's pages.
    pub count: usize,
}

impl PageWindow {
    /// The pages served, `37-52`, or `37` alone.
    pub fn span(&self) -> String {
        match self.first == self.last {
            true => self.first.to_string(),
            false => format!("{}-{}", self.first, self.last),
        }
    }
}

/// From page `from`: the whole notice when it fits one answer, else `unit`, the act holding
/// `from`, when it fits, else the pages of `unit` from `from` on while they fit, a page alone
/// longer than the window cut at its last line break within it.
pub fn page_window(pages: &[&str], from: usize, unit: RangeInclusive<usize>) -> PageWindow {
    let count = pages.len();
    let end = *unit.end();
    let size = |range: &RangeInclusive<usize>| -> usize {
        pages[range.start() - 1..*range.end()]
            .iter()
            .map(|p| p.chars().count())
            .sum()
    };
    let range = if size(&(1..=count)) <= WINDOW_CHARS {
        1..=count
    } else if size(&unit) <= WINDOW_CHARS {
        unit
    } else {
        let mut last = from;
        let mut held = pages[from - 1].chars().count();
        while last < end && held + pages[last].chars().count() <= WINDOW_CHARS {
            held += pages[last].chars().count();
            last += 1;
        }
        from..=last
    };
    let text = lj_parse::reflow_page_text(&pages[range.start() - 1..*range.end()].join("\u{c}"));
    PageWindow {
        text: cut(text),
        first: *range.start(),
        last: *range.end(),
        count,
    }
}

/// `text` within the window, cut after its last line break there, else its last space.
fn cut(text: String) -> String {
    let Some((at, _)) = text.char_indices().nth(WINDOW_CHARS) else {
        return text;
    };
    let head = &text[..at];
    let end = head
        .rfind('\n')
        .or_else(|| head.rfind(char::is_whitespace))
        .unwrap_or(at);
    head[..end].trim_end().to_string()
}

/// The page a notice url names in its fragment, `…/notice/fr/raa:123#page=37`.
pub fn url_page(url: &str) -> Option<usize> {
    let (_, fragment) = url.split_once('#')?;
    fragment
        .strip_prefix("page=")?
        .parse()
        .ok()
        .filter(|&n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(n: usize, each: usize) -> Vec<String> {
        (1..=n)
            .map(|i| format!("Page {i:03} {}.", "mot ".repeat(each / 4)))
            .collect()
    }

    fn refs(pages: &[String]) -> Vec<&str> {
        pages.iter().map(String::as_str).collect()
    }

    #[test]
    fn a_notice_that_fits_is_served_whole_whatever_its_page() {
        let p = pages(5, 1_000);
        let w = page_window(&refs(&p), 4, 4..=5);
        assert_eq!((w.first, w.last, w.count), (1, 5, 5));
        assert!(w.text.starts_with("Page 001"));
    }

    #[test]
    fn a_long_notice_serves_the_act_holding_the_page() {
        let p = pages(60, 1_000);
        let w = page_window(&refs(&p), 12, 10..=14);
        assert_eq!((w.first, w.last, w.count), (10, 14, 60));
        assert_eq!(w.span(), "10-14");
        assert!(w.text.starts_with("Page 010"));
    }

    #[test]
    fn an_act_longer_than_the_window_is_served_from_the_page_while_pages_fit() {
        let p = pages(60, 3_000);
        let w = page_window(&refs(&p), 20, 5..=55);
        assert_eq!(w.first, 20);
        assert!(w.last > 20 && w.last < 55);
        assert!(w.text.chars().count() <= WINDOW_CHARS);
        assert!(w.text.starts_with("Page 020"));
    }

    #[test]
    fn a_page_longer_than_the_window_is_cut_at_a_space() {
        let p = vec!["court".to_string(), "mot ".repeat(15_000)];
        let w = page_window(&refs(&p), 2, 2..=2);
        assert_eq!(w.span(), "2");
        assert!(w.text.chars().count() <= WINDOW_CHARS);
        assert!(w.text.ends_with("mot"));
    }

    #[test]
    fn the_page_is_read_in_the_url_fragment() {
        assert_eq!(
            url_page("https://librejustice.fr/notice/fr/raa:12#page=37"),
            Some(37)
        );
        assert_eq!(url_page("https://librejustice.fr/notice/fr/raa:12"), None);
        assert_eq!(
            url_page("https://librejustice.fr/notice/fr/raa:12#page=0"),
            None
        );
    }
}
