//! A PDF read page by page with `pdftotext`, a page whose text layer is only its footer, a title
//! or a stamp over a scan left to the OCR.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use bytes::Bytes;

/// A page with fewer letters above its footer has no text of its own, and goes to the OCR.
pub(crate) const TEXT_LAYER_LETTERS: usize = 50;
/// Over a picture of half a page, fewer letters are a title or a stamp laid on a scan.
const SCAN_LAYER_LETTERS: usize = 300;
/// The share of a page above the footer the compiler of a recueil writes on each page.
pub(crate) const ABOVE_FOOTER: f64 = 0.9;

/// The body once every page is read.
pub(crate) fn full_body(pages: &[Option<String>]) -> Option<String> {
    pages.iter().all(Option::is_some).then(|| {
        let joined: Vec<&str> = pages.iter().flatten().map(String::as_str).collect();
        lj_parse::reflow_page_text(&joined.join("\u{c}"))
    })
}

/// A PDF's pages as [`layer_pages`] splits them, and its whole text layer.
pub(crate) struct Layer {
    pub(crate) pages: Vec<Option<String>>,
    pub(crate) text: String,
}

/// `None` when poppler cannot read the PDF.
pub(crate) async fn layer(pdf: &Bytes, url: &str) -> Result<Option<Layer>> {
    let bytes = pdf.clone();
    let read = tokio::task::spawn_blocking(move || {
        Ok::<_, lj_sources::error::SourceError>((
            lj_sources::pdf::pdftotext_extract(&bytes)?,
            lj_sources::pdf::pdftotext_bbox_extract(&bytes)?,
            lj_sources::pdf::pdfimages_list(&bytes)?,
        ))
    })
    .await
    .map_err(|e| anyhow!("poppler task: {e}"))?;
    let (text, boxes, images) = match read {
        Ok(read) => read,
        Err(e) => {
            tracing::warn!(url, error = %e, "unreadable pdf");
            return Ok(None);
        }
    };
    let letters = lj_parse::pdf_pages::letters_above(&boxes, ABOVE_FOOTER);
    let scanned = lj_parse::pdf_pages::scanned_pages(&images);
    let Some(pages) = layer_pages(&text, &letters, &scanned) else {
        tracing::warn!(url, "pdftotext gives its pages and their boxes apart");
        return Ok(None);
    };
    Ok(Some(Layer { pages, text }))
}

/// The body of a document whose scans wait for the OCR: its text layer, footers included.
pub(crate) fn layer_body(text: &str) -> String {
    lj_parse::reflow_page_text(text.trim_end_matches('\u{c}'))
}

pub(crate) fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphabetic()).count()
}

/// One entry per page of the `pdftotext` output, `None` for a page whose words above the footer
/// hold fewer than [`TEXT_LAYER_LETTERS`], or [`SCAN_LAYER_LETTERS`] on a scan. Every page, the
/// last included, ends with a form feed. `None` when `letters` counts other pages.
fn layer_pages(
    layer: &str,
    letters: &[usize],
    scanned: &HashSet<u32>,
) -> Option<Vec<Option<String>>> {
    let mut parts: Vec<&str> = layer.split('\u{c}').collect();
    if layer.ends_with('\u{c}') {
        parts.pop();
    }
    (parts.len() == letters.len()).then(|| {
        (1..)
            .zip(parts)
            .zip(letters)
            .map(|((n, p), &l)| {
                let floor = match scanned.contains(&n) {
                    true => SCAN_LAYER_LETTERS,
                    false => TEXT_LAYER_LETTERS,
                };
                (l >= floor).then(|| p.to_string())
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_holding_only_its_footer_or_a_title_over_a_scan_goes_to_the_ocr() {
        let layer = "Arrêté\u{c}Direction - 08-2026-10-27-00003\u{c}Titre\u{c}Texte\u{c}";
        let pages = layer_pages(layer, &[1200, 0, 64, 400], &HashSet::from([3, 4])).unwrap();
        assert_eq!(
            pages,
            [
                Some("Arrêté".to_string()),
                None,
                None,
                Some("Texte".to_string())
            ]
        );
        assert_eq!(layer_pages(layer, &[1200, 0, 64], &HashSet::new()), None);
    }
}
