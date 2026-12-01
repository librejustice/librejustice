//! What poppler's listings tell of each page of a PDF.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

/// Half an A4 page, in square points.
const SCAN_AREA: f64 = 0.5 * 595.0 * 842.0;

static PAGE_HEIGHT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^width="[0-9.]+" height="([0-9.]+)""#).expect("regex"));
static WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<word xMin="[0-9.]+" yMin="([0-9.]+)"[^>]*>([^<]*)</word>"#).expect("regex")
});

/// The pages `pdfimages -list` shows carrying a picture of half an A4 page or more: scans,
/// whatever text a capture laid over them.
pub fn scanned_pages(list: &str) -> HashSet<u32> {
    list.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let num = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok());
            let page = f.first()?.parse::<u32>().ok()?;
            let (w, h, xppi, yppi) = (num(3)?, num(4)?, num(12)?, num(13)?);
            (f.get(2) == Some(&"image") && xppi > 0.0 && yppi > 0.0)
                .then(|| (w / xppi * 72.0) * (h / yppi * 72.0) >= SCAN_AREA)?
                .then_some(page)
        })
        .collect()
}

/// The letters of each page of `pdftotext -bbox-layout`'s answer in the words starting above
/// `share` of the page's height.
pub fn letters_above(xhtml: &str, share: f64) -> Vec<usize> {
    xhtml
        .split("<page ")
        .skip(1)
        .map(|page| {
            let height = PAGE_HEIGHT
                .captures(page)
                .and_then(|c| c[1].parse::<f64>().ok())
                .unwrap_or(f64::INFINITY);
            WORD.captures_iter(page)
                .filter(|w| w[1].parse::<f64>().is_ok_and(|y| y < height * share))
                .map(|w| {
                    html_escape::decode_html_entities(&w[2])
                        .chars()
                        .filter(|c| c.is_alphabetic())
                        .count()
                })
                .sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_carrying_a_picture_of_half_a_page_is_a_scan() {
        let list = "page   num  type   width height color comp bpc  enc interp  object ID x-ppi y-ppi size ratio
--------------------------------------------------------------------------------------------
   1     0 image    2501  3246  gray    1   8  jpx    no         6  0   295   295  212K 2.7%
   1     1 smask       1     1  gray    1   8  image  no         7  0  0.102   1B   1B  100%
   2     0 image     161   161  rgb     3   8  jpeg   yes       24  0    93    93 9967B  13%
";
        assert_eq!(scanned_pages(list), HashSet::from([1]));
    }

    #[test]
    fn the_letters_of_a_footer_band_are_left_out() {
        let page = |words: &str| {
            format!(
                r#"<page width="595.276000" height="841.890000"><flow><block xMin="0" yMin="0" xMax="0" yMax="0"><line xMin="0" yMin="0" xMax="0" yMax="0">{words}</line></block></flow></page>"#
            )
        };
        let word = |y: f64, w: &str| {
            format!(
                r#"<word xMin="56.0" yMin="{y}" xMax="90.0" yMax="{}">{w}</word>"#,
                y + 8.0
            )
        };
        let xhtml = format!(
            "<doc>{}{}</doc>",
            page(&[word(90.0, "Arrêté"), word(100.0, "l&apos;État")].concat()),
            page(
                &[
                    word(790.0, "DDT"),
                    word(790.0, "08-2026-10-27-00003"),
                    word(810.0, "10")
                ]
                .concat()
            ),
        );
        assert_eq!(letters_above(&xhtml, 0.9), [11, 0]);
    }
}
