//! A case of CourtListener's staging as a load writes it, and what its summary is written from.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use xxhash_rust::xxh3::xxh3_64;

use lj_summary::{body_text_from_full_text, decision_title, Header};

use crate::court_sites::html_text;

/// The one column of an opinion's texts that is not markup.
const PLAIN_TEXT: &str = "plain_text";

/// A whole case in one opinion, repeating the separate opinions staged beside it.
const COMBINED: &str = "010combined";

/// A staged line no case can be written from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Cluster,
    Court,
    Text,
}

/// A line of `cases/<range>.jsonl.zst` as a load writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub cluster: i64,
    /// CourtListener's court id, `ca1`, `scotus`, `mass`.
    pub court: String,
    pub date: Option<String>,
    pub dockets: Vec<String>,
    pub case_name: Option<String>,
    /// CourtListener's `precedential_status`: `Published`, `Unpublished`, `Errata`…
    pub precedential: Option<String>,
    /// Volume, reporter and page: `82 F.2d 189`.
    pub citations: Vec<String>,
    /// The opinions' texts, lead first, one paragraph a line, as `decision_text.full_text` holds them.
    pub full_text: String,
}

/// What a case's summary is written from, and the hashes a load matches the summary on.
#[derive(Debug, Clone)]
pub struct SummarySource {
    pub header: Header,
    pub body: String,
    /// xxh3-64 of `full_text`, as `decision_text.text_hash` holds it.
    pub text_hash: i64,
    /// xxh3-64 of the header's lines.
    pub header_hash: i64,
}

impl SummarySource {
    /// What the model reads: the header, then the body, cut to the cap.
    pub fn input(&self) -> String {
        self.header.rewrite_input(&self.body)
    }
}

fn str_field<'a>(row: &'a Map<String, Value>, column: &str) -> Option<&'a str> {
    row.get(column)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A CM/ECF page header or a page number, alone on its line.
fn furniture(line: &str) -> bool {
    static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:case:\s*\S+\s+document:\s*\S+\s+page:\s*\d+\s+date filed:\s*\S+\s+entry id:\s*\d+|-?\s*\d{1,4}\s*-?|\*\d+)$",
        )
        .expect("regex")
    });
    FURNITURE.is_match(line.trim())
}

/// A line of underscores, dashes or stars: the underline of the words above it, or a ruler.
fn underline(line: &str) -> bool {
    !line.is_empty() && line.chars().all(|c| matches!(c, '_' | '-' | '*' | ' '))
}

fn ruler(line: &str) -> bool {
    static RULER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[_-]{10,}|(?:\*\s*){3,})$").expect("regex"));
    RULER.is_match(line)
}

fn sentence_end(line: &str) -> bool {
    line.ends_with([
        '.', ':', ';', '?', '!', '"', ')', ']', '\'', '\u{201d}', '\u{2019}',
    ])
}

fn indent(line: &str) -> usize {
    line.chars()
        .map_while(|c| match c {
            ' ' => Some(1),
            '\t' => Some(8),
            _ => None,
        })
        .sum()
}

fn mode(values: impl Iterator<Item = usize>) -> Option<usize> {
    let mut counts = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(value, count)| (count, Reverse(value)))
        .map(|(value, _)| value)
}

/// Hard-wrapped lines as paragraphs, read from the page's layout: its spacing, its indents, its short lines.
fn unwrapped(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace(['\r', '\u{c}'], "\n");
    // Each line of text with the blank lines before it, `None` where a ruler or the text starts.
    let mut lines: Vec<(Option<usize>, &str)> = Vec::new();
    let mut gap = None;
    let mut under_text = false;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || furniture(trimmed)
            || (underline(trimmed) && (under_text || !ruler(trimmed)))
        {
            gap = gap.map(|g| g + 1);
            under_text = false;
        } else if ruler(trimmed) {
            gap = None;
            under_text = false;
        } else {
            lines.push((gap, line));
            gap = Some(0);
            under_text = true;
        }
    }
    let starts_lower = |line: &str| line.trim().chars().next().is_some_and(char::is_lowercase);
    let spaced = mode(lines.windows(2).filter_map(|pair| {
        let (_, previous) = pair[0];
        let (gap, line) = pair[1];
        (!sentence_end(previous.trim()) && starts_lower(line)).then_some(gap?.min(9))
    }))
    .is_some_and(|gap| gap >= 1);
    let margin = mode(lines.iter().map(|(_, line)| indent(line))).unwrap_or(0);
    let mut widths: Vec<usize> = lines
        .iter()
        .map(|(_, line)| line.trim().chars().count())
        .collect();
    widths.sort_unstable();
    let Some(&width) = widths.get(widths.len() / 2) else {
        return String::new();
    };
    if width > 150 {
        return lines
            .iter()
            .map(|(_, line)| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n");
    }
    let mut paragraphs = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut deep_run = 0;
    for (k, &(gap, line)) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let deep = indent(line) >= margin + 3;
        let starts = match gap {
            None => {
                deep_run = 0;
                true
            }
            Some(gap) => {
                let (previous_gap, previous) = lines[k - 1];
                let previous = previous.trim();
                let next_gap = lines.get(k + 1).and_then(|(gap, _)| *gap);
                (!spaced && gap >= 1)
                    || (deep && deep_run == 0)
                    || (!deep && deep_run >= 2)
                    || (spaced && gap >= 1 && (next_gap == Some(0) || previous_gap == Some(0)))
                    || (sentence_end(previous)
                        && previous.chars().count() * 5 < width * 4
                        && trimmed.chars().next().is_some_and(char::is_uppercase))
            }
        };
        if starts && !words.is_empty() {
            paragraphs.push(words.join(" "));
            words.clear();
        }
        deep_run = if deep { deep_run + 1 } else { 0 };
        words.extend(trimmed.split_whitespace());
    }
    if !words.is_empty() {
        paragraphs.push(words.join(" "));
    }
    paragraphs.join("\n")
}

/// Preformatted markup with its tags out and its entities decoded, its newlines kept.
fn preformatted(html: &str) -> String {
    static DROPPED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)<(script|style|head)\b.*?</(script|style|head)>").expect("regex")
    });
    static LINE_BREAK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>[ \t]*(?:\r?\n)?").expect("regex"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
    let html = DROPPED.replace_all(html, "");
    let html = LINE_BREAK.replace_all(&html, "\n");
    let text = TAG.replace_all(&html, "");
    html_escape::decode_html_entities(&text).replace(['\u{a0}', '\u{feff}'], " ")
}

fn markup_text(html: &str) -> String {
    static PRE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<pre\b").expect("regex"));
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)</?(?:html|head|body|pre|p|br|div)\b[^<>]*>").expect("regex")
    });
    if PRE.is_match(html) {
        let text = preformatted(html);
        return if MARKUP.is_match(&text) {
            markup_text(&text)
        } else {
            unwrapped(&text)
        };
    }
    let text = html_text(html);
    // 1.4 % of ca1's opinions hold their markup escaped twice.
    if MARKUP.is_match(&text) {
        markup_text(&html_escape::decode_html_entities(html))
    } else {
        text.lines()
            .filter(|l| !furniture(l) && !underline(l.trim()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn opinion_text(opinion: &Map<String, Value>) -> Option<String> {
    let raw = str_field(opinion, "text")?;
    let text = if str_field(opinion, "text_column") == Some(PLAIN_TEXT) {
        unwrapped(raw)
    } else {
        markup_text(raw)
    };
    (!text.is_empty()).then_some(text)
}

/// A docket field's numbers: `Nos. 22-1074, 22-1075` gives two.
fn dockets(raw: &str) -> Vec<String> {
    static SEPARATOR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*(?:[;,&]|\band\b)\s*").expect("regex"));
    static NUMBER_WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:docket\s+)?nos?\.?\s*").expect("regex"));
    SEPARATOR
        .split(raw)
        .map(|part| NUMBER_WORD.replace(part.trim(), "").trim().to_string())
        .filter(|part| part.chars().any(|c| c.is_ascii_digit()))
        .collect()
}

/// A staged line as the case a load writes.
pub fn case(line: &Value) -> Result<Case, Missing> {
    let cluster = line
        .get("cluster")
        .and_then(Value::as_object)
        .ok_or(Missing::Cluster)?;
    let id = str_field(cluster, "id")
        .and_then(|id| id.parse().ok())
        .ok_or(Missing::Cluster)?;
    let empty = Map::new();
    let docket = line
        .get("docket")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let court = str_field(docket, "court_id").ok_or(Missing::Court)?;
    let opinions: Vec<&Map<String, Value>> = line
        .get("opinions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    let combined: Vec<&Map<String, Value>> = opinions
        .iter()
        .copied()
        .filter(|o| str_field(o, "type") == Some(COMBINED))
        .collect();
    let read = if combined.is_empty() {
        opinions
    } else {
        combined
    };
    let full_text = read
        .into_iter()
        .filter_map(opinion_text)
        .collect::<Vec<_>>()
        .join("\n");
    if full_text.is_empty() {
        return Err(Missing::Text);
    }
    let case_name = [
        (cluster, "case_name"),
        (docket, "case_name"),
        (cluster, "case_name_full"),
        (docket, "case_name_full"),
    ]
    .into_iter()
    .find_map(|(row, column)| str_field(row, column))
    .map(str::to_string);
    let citations = line
        .get("citations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect();
    Ok(Case {
        cluster: id,
        court: court.to_string(),
        date: str_field(cluster, "date_filed").map(str::to_string),
        dockets: str_field(docket, "docket_number")
            .map(dockets)
            .unwrap_or_default(),
        case_name,
        precedential: str_field(cluster, "precedential_status").map(str::to_string),
        citations,
        full_text,
    })
}

impl Case {
    /// The summary's source under the court a load files the case with.
    pub fn summary_source(
        &self,
        jurisdiction_type: &str,
        court_label: &str,
    ) -> Option<SummarySource> {
        let body = body_text_from_full_text(&self.full_text)?;
        let header = Header::new(
            jurisdiction_type,
            decision_title(
                jurisdiction_type,
                Some(court_label),
                self.date.as_deref(),
                Some(&self.dockets),
            ),
            self.case_name.clone(),
            &[],
        );
        Some(SummarySource {
            text_hash: xxh3_64(self.full_text.as_bytes()) as i64,
            header_hash: xxh3_64(header.lines().as_bytes()) as i64,
            header,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_case_joins_its_opinions_lead_first_whatever_column_holds_each() {
        let line = json!({
            "cluster": {"id": "10", "date_filed": "2024-03-05", "case_name": "Doe v. Roe", "precedential_status": "Published"},
            "docket": {"court_id": "ca1", "docket_number": "Nos. 23-1074, 23-1075"},
            "citations": ["5 F.4th 12", " "],
            "opinions": [
                {"id": "4", "type": "020lead", "text_column": "html_with_citations", "text": "<p>We affirm &amp; remand.</p><p>So ordered.</p>"},
                {"id": "3", "type": "040dissent", "text_column": "plain_text", "text": "  I dissent.\n\n  a < b  "},
                {"id": "5", "type": "050addendum"},
            ],
        });
        let case = case(&line).unwrap();
        assert_eq!(
            case.full_text,
            "We affirm & remand.\nSo ordered.\nI dissent.\na < b"
        );
        assert_eq!(case.dockets, ["23-1074", "23-1075"]);
        assert_eq!(case.citations, ["5 F.4th 12"]);
        let source = case
            .summary_source("COUR_APPEL", "Court of Appeals for the First Circuit")
            .unwrap();
        assert_eq!(
            source.input(),
            "[Décision] Court of Appeals for the First Circuit, 5 mars 2024, 23-1074\n[Nom d'usage] Doe v. Roe\n\nWe affirm & remand.\n\nSo ordered.\n\nI dissent.\n\na < b"
        );
        assert_eq!(source.text_hash, xxh3_64(case.full_text.as_bytes()) as i64);
    }

    #[test]
    fn a_combined_opinion_stands_for_the_separate_ones_it_repeats() {
        let line = json!({
            "cluster": {"id": "7", "case_name_full": "Albright v. Oliver et al."},
            "docket": {"court_id": "scotus"},
            "opinions": [
                {"id": "1", "type": "010combined", "text_column": "html", "text": "<p>Lineup.</p><p>Lead.</p><p>Dissent.</p>"},
                {"id": "2", "type": "020lead", "text_column": "html", "text": "<p>Lead.</p>"},
                {"id": "3", "type": "040dissent", "text_column": "html", "text": "<p>Dissent.</p>"},
            ],
        });
        let case = case(&line).unwrap();
        assert_eq!(case.full_text, "Lineup.\nLead.\nDissent.");
        assert_eq!(case.case_name.as_deref(), Some("Albright v. Oliver et al."));
    }

    fn full_text(column: &str, text: &str) -> String {
        let line = json!({
            "cluster": {"id": "3"},
            "docket": {"court_id": "ca1"},
            "opinions": [{"id": "1", "type": "020lead", "text_column": column, "text": text}],
        });
        case(&line).unwrap().full_text
    }

    #[test]
    fn a_wrapped_pre_gives_one_line_a_paragraph() {
        let pre = "<pre class=\"inline\">     We review the grant of summary judgment de novo, reading\nthe record in the light most favorable to the nonmovant and\ndrawing every inference in its favor.\n     The statute reaches every claim the plaintiff brings,\nso the <a href=\"/c/1/\">judgment</a> stands.</pre>";
        assert_eq!(
            full_text("html_with_citations", pre),
            "We review the grant of summary judgment de novo, reading the record in the light most favorable to the nonmovant and drawing every inference in its favor.\nThe statute reaches every claim the plaintiff brings, so the judgment stands."
        );
    }

    #[test]
    fn a_double_spaced_page_ends_a_paragraph_on_a_short_line_and_drops_its_furniture() {
        let plain = "We hold that the district court read the statute too narrowly\n\nand that its plain words reach the conduct the government\n          __________\n\ncharged here.\n\nCase: 23-1074    Document: 00118069148    Page: 2    Date Filed: 11/02/2023    Entry ID: 6601305\n\n- 2 -\n\nThe judgment is vacated and the case is remanded for further\n\nproceedings consistent with this opinion.\n\n______________________\n\n1 The parties agree on the facts.";
        assert_eq!(
            full_text("plain_text", plain),
            "We hold that the district court read the statute too narrowly and that its plain words reach the conduct the government charged here.\nThe judgment is vacated and the case is remanded for further proceedings consistent with this opinion.\n1 The parties agree on the facts."
        );
    }

    #[test]
    fn markup_escaped_twice_is_read_as_markup() {
        let line = json!({
            "cluster": {"id": "2"},
            "docket": {"court_id": "ca1"},
            "opinions": [{"id": "1", "type": "010combined", "text_column": "html_with_citations",
                "text": "&lt;head&gt;&lt;title&gt;USCA1 Opinion&lt;/title&gt;&lt;/head&gt;&lt;pre&gt;We affirm, a &amp;lt; b,&lt;br&gt;\nand remand.&lt;br&gt;\n&lt;br&gt;\nSo &amp;amp; ordered.&lt;/pre&gt;"}],
        });
        assert_eq!(
            case(&line).unwrap().full_text,
            "We affirm, a < b, and remand.\nSo & ordered."
        );
    }

    #[test]
    fn a_line_without_a_court_or_a_text_is_no_case() {
        let opinions = json!([{"id": "2", "text_column": "html", "text": "<p>Text.</p>"}]);
        let no_court = json!({"cluster": {"id": "1"}, "docket": {}, "opinions": opinions});
        assert_eq!(case(&no_court), Err(Missing::Court));
        let no_text = json!({"cluster": {"id": "1"}, "docket": {"court_id": "ca1"}, "opinions": [{"id": "2", "text_column": "html", "text": " "}]});
        assert_eq!(case(&no_text), Err(Missing::Text));
    }
}
