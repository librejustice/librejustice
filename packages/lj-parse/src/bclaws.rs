//! BC Laws' CiviX XML: an Act or a regulation, and its point-in-time document rolled back day by day.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use regex::Regex;

use crate::consolidated::{ConsolidatedArticle, Lines};

pub struct BcText {
    pub title: String,
    /// An Act's `SBC 2014, c. 15`, a regulation's `B.C. Reg. 36/2016`.
    pub citation: Option<String>,
    /// An Act's assent day, a regulation's deposit day.
    pub enacted: Option<String>,
    /// Oldest first: the day each state starts, `None` for the oldest, the last one current.
    pub states: Vec<(Option<String>, Vec<ConsolidatedArticle>)>,
    /// Repealed, its current document holding no section.
    pub repealed: bool,
    /// The notes of the point-in-time changes no element of the text could take.
    pub unplaced: Vec<String>,
}

#[derive(Clone, PartialEq)]
enum Kid {
    El(El),
    Text(String),
}

#[derive(Clone, PartialEq)]
struct El {
    tag: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Kid>,
}

fn start(e: &BytesStart) -> Result<El, String> {
    let mut attrs = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(|e| e.to_string())?;
        let value = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|e| e.to_string())?
            .into_owned();
        attrs.push((
            String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned(),
            value,
        ));
    }
    Ok(El {
        tag: String::from_utf8_lossy(e.local_name().as_ref()).into_owned(),
        attrs,
        kids: Vec::new(),
    })
}

fn parse(xml: &str) -> Result<El, String> {
    let mut stack = vec![El {
        tag: String::new(),
        attrs: Vec::new(),
        kids: Vec::new(),
    }];
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    loop {
        let top = stack.len() - 1;
        match reader.read_event() {
            Ok(Event::Start(e)) => stack.push(start(&e)?),
            Ok(Event::Empty(e)) => {
                let el = start(&e)?;
                stack[top].kids.push(Kid::El(el));
            }
            Ok(Event::End(_)) => {
                if top == 0 {
                    return Err("closing tag without an opening one".to_string());
                }
                let el = stack.pop().expect("an open element");
                stack[top - 1].kids.push(Kid::El(el));
            }
            Ok(Event::Text(e)) => {
                let text = e.decode().map_err(|e| e.to_string())?.into_owned();
                stack[top].kids.push(Kid::Text(text));
            }
            Ok(Event::GeneralRef(e)) => {
                let name = e.decode().map_err(|e| e.to_string())?;
                let text = quick_xml::escape::unescape(&format!("&{name};"))
                    .map_err(|e| e.to_string())?
                    .into_owned();
                stack[top].kids.push(Kid::Text(text));
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("at byte {}: {e}", reader.error_position())),
        }
    }
    match stack.len() {
        1 => Ok(stack.pop().expect("the root")),
        _ => Err("unclosed element".to_string()),
    }
}

impl El {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn id(&self) -> Option<&str> {
        self.attr("id")
    }

    fn elements(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| match k {
            Kid::El(e) => Some(e),
            Kid::Text(_) => None,
        })
    }

    fn child(&self, tag: &str) -> Option<&El> {
        self.elements().find(|e| e.tag == tag)
    }

    fn descendant(&self, tag: &str) -> Option<&El> {
        self.elements()
            .find_map(|e| (e.tag == tag).then_some(e).or_else(|| e.descendant(tag)))
    }

    fn text(&self) -> String {
        let mut out = String::new();
        self.collect(&mut out);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn collect(&self, out: &mut String) {
        for k in &self.kids {
            match k {
                Kid::Text(t) => out.push_str(t),
                Kid::El(e) if e.tag == "br" => out.push(' '),
                Kid::El(e) => e.collect(out),
            }
        }
    }

    fn num(&self) -> Option<String> {
        self.child("num").map(El::text).filter(|n| !n.is_empty())
    }

    fn find_mut(&mut self, id: &str) -> Option<&mut El> {
        if self.id() == Some(id) {
            return Some(self);
        }
        self.kids.iter_mut().find_map(|k| match k {
            Kid::El(e) => e.find_mut(id),
            Kid::Text(_) => None,
        })
    }

    fn has_id(&self, id: &str) -> bool {
        self.id() == Some(id) || self.elements().any(|e| e.has_id(id))
    }
}

/// `February 22, 2019` reads `2019-02-22`.
fn iso(day: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let mut words = day
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty());
    let month = words.next()?.to_lowercase();
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    let d: u32 = words.next()?.parse().ok()?;
    let y: u32 = words.next()?.parse().ok()?;
    let last = match month {
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    ((1000..=9999).contains(&y) && (1..=last).contains(&d))
        .then(|| format!("{y:04}-{month:02}-{d:02}"))
}

/// The day a change note names: `BEFORE amended by 2002-42-16, effective November 29, 2002`.
static EFFECTIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"effective ([A-Za-z]+ \d{1,2}, \d{4})").unwrap());

struct Section {
    num: String,
    headings: Vec<String>,
    el: Option<El>,
}

fn heading(el: &El) -> String {
    let kind = match el.tag.as_str() {
        "part" => "Part",
        "division" => "Division",
        _ => "Subdivision",
    };
    match (el.num(), el.child("text").map(El::text)) {
        (Some(n), Some(t)) if !t.is_empty() => format!("{kind} {n} - {t}"),
        (Some(n), _) => format!("{kind} {n}"),
        (None, Some(t)) if !t.is_empty() => t,
        (None, _) => kind.to_string(),
    }
}

fn sections(el: &El, headings: &mut Vec<String>, out: &mut Vec<Section>) {
    for e in el.elements() {
        match e.tag.as_str() {
            "part" | "division" | "subdivision" => {
                headings.push(heading(e));
                sections(e, headings, out);
                headings.pop();
            }
            "section" => out.push(Section {
                num: e.num().unwrap_or_default(),
                headings: headings.clone(),
                el: Some(e.clone()),
            }),
            "schedule" => out.push(Section {
                num: e
                    .child("scheduletitle")
                    .map(El::text)
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| "Schedule".to_string()),
                headings: Vec::new(),
                el: Some(e.clone()),
            }),
            "conseqhead" => {}
            _ => sections(e, headings, out),
        }
    }
}

const BLOCKS: [&str; 12] = [
    "subsection",
    "paragraph",
    "subparagraph",
    "clause",
    "subclause",
    "definition",
    "indent1",
    "indent2",
    "indent3",
    "lefttext",
    "centertext",
    "righttext",
];

fn lay_out(el: &El, lines: &mut Lines, nota: &mut Vec<String>) {
    for e in el.elements() {
        match e.tag.as_str() {
            "num" if el.tag != "section" => lines.mark(&format!("({})", e.text())),
            "num" | "marginalnote" | "scheduletitle" => {}
            "text" => lines.push(&e.text()),
            "editorialnote" | "conseqnote" | "historynote" => {
                let t = e.text();
                if !t.is_empty() {
                    nota.push(t);
                }
            }
            "table" => {
                lines.line_break();
                for row in rows(e) {
                    lines.push(&row);
                    lines.line_break();
                }
            }
            tag if BLOCKS.contains(&tag) => {
                lines.line_break();
                if e.elements().all(|c| c.tag != "text" && c.tag != "num") {
                    lines.push(&e.text());
                } else {
                    lay_out(e, lines, nota);
                }
                lines.line_break();
            }
            _ => lay_out(e, lines, nota),
        }
    }
}

fn rows(table: &El) -> Vec<String> {
    let mut out = Vec::new();
    for e in table.elements() {
        if e.tag == "trow" {
            let cells: Vec<String> = e
                .elements()
                .filter(|c| c.tag == "entry")
                .map(El::text)
                .collect();
            if cells.iter().any(|c| !c.is_empty()) {
                out.push(cells.join(" | "));
            }
        } else {
            out.extend(rows(e));
        }
    }
    out
}

fn articles(sections: &[Section]) -> Vec<ConsolidatedArticle> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for s in sections {
        let Some(el) = &s.el else { continue };
        let (mut lines, mut nota) = (Lines::new(|line| line), Vec::new());
        if let Some(head) = el.child("marginalnote").map(El::text) {
            lines.push(&head);
            lines.line_break();
        }
        lay_out(el, &mut lines, &mut nota);
        let n = seen.entry(&s.num).or_default();
        *n += 1;
        out.push(ConsolidatedArticle {
            num: match *n {
                1 => s.num.clone(),
                n => format!("{} ({n})", s.num),
            },
            title_path: (!s.headings.is_empty()).then(|| s.headings.join(" > ")),
            texte: lines.finish().join("\n"),
            nota: (!nota.is_empty()).then(|| nota.join("\n")),
        });
    }
    out
}

struct Change {
    section: String,
    day: String,
    note: String,
    fragments: Vec<El>,
}

/// The older point-in-time markup, `<subsectionnumber>` and `<subsectiontext>`, in the current one's tags.
fn modernise(el: &mut El) {
    el.tag = match el.tag.as_str() {
        t if t.ends_with("number") && t != "number" => "num".to_string(),
        t if t.ends_with("text") && t.len() > 4 && !BLOCKS.contains(&t) => "text".to_string(),
        "def" => "text".to_string(),
        "tablerow" => "trow".to_string(),
        "tablecol" => "entry".to_string(),
        t => t.to_string(),
    };
    for k in &mut el.kids {
        if let Kid::El(e) = k {
            modernise(e);
        }
    }
    if el.tag == "definition" {
        let term = el
            .kids
            .iter()
            .position(|k| matches!(k, Kid::El(e) if e.tag == "term"));
        let text = el
            .kids
            .iter()
            .position(|k| matches!(k, Kid::El(e) if e.tag == "text"));
        if let (Some(term), Some(_)) = (term, text) {
            let term = el.kids.remove(term);
            if let Some(Kid::El(text)) = el
                .kids
                .iter_mut()
                .find(|k| matches!(k, Kid::El(e) if e.tag == "text"))
            {
                text.kids.insert(0, Kid::Text(" ".to_string()));
                text.kids.insert(0, term);
            }
        }
    }
}

fn changes(pit: &El) -> Vec<Change> {
    let Some(root) = pit.elements().next() else {
        return Vec::new();
    };
    root.elements()
        .filter(|e| e.tag == "change")
        .filter_map(|c| {
            let note = c.child("changenote")?;
            Some(Change {
                section: c.attr("section").unwrap_or_default().to_string(),
                day: note
                    .attr("eff")
                    .and_then(iso)
                    .or_else(|| EFFECTIVE.captures(&note.text()).and_then(|c| iso(&c[1])))?,
                note: note.text(),
                fragments: c
                    .elements()
                    .filter(|e| e.tag != "changenote")
                    .map(|e| {
                        let mut e = e.clone();
                        modernise(&mut e);
                        e
                    })
                    .collect(),
            })
        })
        .collect()
}

#[derive(Clone, PartialEq)]
enum Step {
    Num(String),
    Term(String),
}

enum Target {
    /// A section, then each path the note names under it.
    Within(String, Vec<Vec<Step>>),
    Sections(Vec<String>),
    /// From the first section to the last, both included.
    Range(String, String),
    /// A schedule, an appendix or a form, by the start of its label.
    Labelled(String),
    Heading,
}

fn head(note: &str) -> &str {
    [" BEFORE ", " was ", " were "]
        .iter()
        .filter_map(|w| note.find(w))
        .min()
        .map_or(note, |i| &note[..i])
}

fn quoted(mut s: &str) -> (Vec<String>, &str) {
    let mut terms = Vec::new();
    loop {
        s = s.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        s = s.strip_prefix("and ").unwrap_or(s);
        let Some(after) = s.strip_prefix('"') else {
            break;
        };
        let Some((term, rest)) = after.split_once('"') else {
            break;
        };
        terms.push(term.to_string());
        s = rest;
    }
    (terms, s)
}

/// `Section 11 (2) (i.1), (j.1) and (x)` reads three paths under section 11.
fn target(note: &str) -> Option<Target> {
    let mut h = head(note).trim();
    if h.contains("heading") {
        return Some(Target::Heading);
    }
    loop {
        let lower = h.to_lowercase();
        if !(lower.starts_with("part ") || lower.starts_with("division ")) {
            break;
        }
        h = h.split_once(", ").map(|(_, r)| r)?.trim();
    }
    for label in ["Schedule", "Appendix", "Form"] {
        if h.starts_with(label) {
            return Some(Target::Labelled(h.to_string()));
        }
    }
    if let Some(list) = h
        .strip_prefix("Sections ")
        .or_else(|| h.strip_prefix("sections "))
    {
        let list = list.trim_end_matches(',');
        if let Some((a, b)) = list.split_once(" to ") {
            return Some(Target::Range(a.trim().to_string(), b.trim().to_string()));
        }
        let nums = list
            .split(", ")
            .flat_map(|p| p.split(" and "))
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        return Some(Target::Sections(nums));
    }
    let rest = h
        .strip_prefix("Section ")
        .or_else(|| h.strip_prefix("section "))?;
    let (section, mut tail) = rest.split_once(' ').unwrap_or((rest, ""));
    let (mut paths, mut current, mut alternative) = (Vec::new(), Vec::<Step>::new(), false);
    loop {
        tail = tail.trim_start();
        if let Some(after) = tail.strip_prefix(',').or_else(|| tail.strip_prefix("and ")) {
            alternative = true;
            tail = after;
        } else if let Some(after) = tail.strip_prefix("(part)") {
            tail = after;
        } else if let Some(after) = tail.strip_prefix('(') {
            let (n, more) = after.split_once(')')?;
            if alternative && !current.is_empty() {
                paths.push(current.clone());
                current.pop();
            }
            current.push(Step::Num(n.to_string()));
            alternative = false;
            tail = more;
        } else if let Some(after) = tail
            .strip_prefix("definitions of ")
            .or_else(|| tail.strip_prefix("definition of "))
        {
            let (terms, more) = quoted(after);
            for (i, t) in terms.into_iter().enumerate() {
                if i > 0 {
                    paths.push(current.clone());
                    current.pop();
                }
                current.push(Step::Term(t));
            }
            alternative = false;
            tail = more;
        } else if let Some(more) = [
            "subsection ",
            "paragraph ",
            "paragraphs ",
            "subparagraph ",
            "clause ",
            "subclause ",
        ]
        .iter()
        .find_map(|w| tail.strip_prefix(w))
        {
            tail = more;
        } else {
            break;
        }
    }
    if !current.is_empty() {
        paths.push(current);
    }
    Some(Target::Within(
        section.trim_end_matches(',').to_string(),
        paths,
    ))
}

impl El {
    fn matches(&self, step: &Step) -> bool {
        match step {
            Step::Num(n) => self.num().as_deref() == Some(n.as_str()),
            Step::Term(t) => {
                self.tag == "definition"
                    && self.descendant("term").map(El::text).as_deref() == Some(t.as_str())
            }
        }
    }

    fn at(&mut self, steps: &[Step]) -> Option<&mut El> {
        match steps.split_first() {
            None => Some(self),
            Some((first, rest)) => self.kids.iter_mut().find_map(|k| match k {
                Kid::El(e) if e.matches(first) => e.at(rest),
                _ => None,
            }),
        }
    }
}

/// `3.1` after `3`, `10` after `9`, `b` after `a`.
fn num_order(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<(u64, String)> {
        s.split('.')
            .map(|p| {
                let digits: String = p.chars().take_while(char::is_ascii_digit).collect();
                (digits.parse().unwrap_or(0), p[digits.len()..].to_string())
            })
            .collect()
    };
    parts(a).cmp(&parts(b))
}

fn remove_path(el: &mut El, steps: &[Step]) -> bool {
    let Some((last, parent)) = steps.split_last() else {
        return false;
    };
    let removed = el.at(parent).is_some_and(|parent| {
        let before = parent.kids.len();
        parent
            .kids
            .retain(|k| !matches!(k, Kid::El(e) if e.matches(last)));
        parent.kids.len() < before
    });
    removed || (matches!(last, Step::Term(_)) && remove_anywhere(el, last))
}

fn remove_anywhere(el: &mut El, step: &Step) -> bool {
    let before = el.kids.len();
    el.kids
        .retain(|k| !matches!(k, Kid::El(e) if e.matches(step)));
    el.kids.len() < before
        || el.kids.iter_mut().any(|k| match k {
            Kid::El(e) => remove_anywhere(e, step),
            Kid::Text(_) => false,
        })
}

/// Puts back what a change replaced, or takes out what it added; false when nothing took it.
fn added(change: &Change) -> bool {
    [" was added", " were added", " was enacted", " were enacted"]
        .iter()
        .any(|w| change.note.contains(w))
}

fn roll_back(sections: &mut Vec<Section>, change: &Change) -> bool {
    let added = added(change);
    if [
        " was renumbered ",
        " was brought into force ",
        " were brought into force ",
    ]
    .iter()
    .any(|w| change.note.contains(w))
    {
        return true;
    }
    let Some(target) = target(&change.note) else {
        return false;
    };
    if added {
        return match target {
            Target::Heading => true,
            Target::Sections(nums) => nums.iter().all(|n| {
                let s = sections.iter_mut().find(|s| s.num == *n && s.el.is_some());
                s.map(|s| s.el = None).is_some()
            }),
            Target::Range(first, last) => {
                let from = sections
                    .iter()
                    .position(|s| s.num == first && s.el.is_some());
                let to = sections
                    .iter()
                    .rposition(|s| s.num == last && s.el.is_some());
                match (from, to) {
                    (Some(from), Some(to)) if from <= to => {
                        sections[from..=to].iter_mut().for_each(|s| s.el = None);
                        true
                    }
                    _ => false,
                }
            }
            Target::Labelled(label) => sections
                .iter_mut()
                .find(|s| s.num.starts_with(&label) && s.el.is_some())
                .map(|s| s.el = None)
                .is_some(),
            Target::Within(num, paths) => {
                let Some(s) = sections.iter_mut().find(|s| s.num == num && s.el.is_some()) else {
                    return false;
                };
                if paths.is_empty() {
                    s.el = None;
                    return true;
                }
                let el = s.el.as_mut().expect("a present section");
                paths.iter().filter(|p| remove_path(el, p)).count() == paths.len()
            }
        };
    }
    if matches!(target, Target::Heading) {
        return true;
    }
    let part = change.note.contains("(part)");
    let paths = match &target {
        Target::Within(_, paths) => paths.clone(),
        _ => Vec::new(),
    };
    let placed = change
        .fragments
        .iter()
        .filter(|f| put_back(sections, &change.section, &paths, f, part))
        .count();
    placed > 0 && placed == change.fragments.len()
}

fn merged(target: &El, fragment: &El, part: bool) -> El {
    let mut back = fragment.clone();
    if part {
        back.kids.extend(
            target
                .kids
                .iter()
                .filter(|k| match k {
                    Kid::El(e) => {
                        e.id().is_some_and(|i| !fragment.has_id(i))
                            || (e.id().is_none()
                                && e.num().is_some()
                                && !fragment
                                    .elements()
                                    .any(|f| f.tag == e.tag && f.num() == e.num()))
                    }
                    Kid::Text(_) => false,
                })
                .cloned(),
        );
    }
    back
}

fn put_back(
    sections: &mut Vec<Section>,
    section: &str,
    paths: &[Vec<Step>],
    fragment: &El,
    part: bool,
) -> bool {
    if let Some(id) = fragment.id() {
        let first = sections.iter().position(|s| s.num == section);
        let order: Vec<usize> = first.into_iter().chain(0..sections.len()).collect();
        for i in order {
            if let Some(target) = sections[i].el.as_mut().and_then(|el| el.find_mut(id)) {
                *target = merged(target, fragment, part);
                return true;
            }
        }
    }
    if fragment.tag == "section" {
        let num = fragment.num().unwrap_or_else(|| section.to_string());
        if let Some(s) = sections.iter_mut().find(|s| s.num == num) {
            s.el = Some(match &s.el {
                Some(current) => merged(current, fragment, part),
                None => fragment.clone(),
            });
            return true;
        }
        let at = sections
            .iter()
            .position(|s| num_order(&s.num, &num).is_gt())
            .unwrap_or(sections.len());
        let headings = at
            .checked_sub(1)
            .map(|i| sections[i].headings.clone())
            .unwrap_or_default();
        sections.insert(
            at,
            Section {
                num,
                headings,
                el: Some(fragment.clone()),
            },
        );
        return true;
    }
    let Some(s) = sections.iter_mut().find(|s| s.num == section) else {
        return false;
    };
    let Some(el) = s.el.as_mut() else {
        return false;
    };
    let own = match (fragment.tag.as_str(), fragment.num()) {
        ("definition", _) => fragment.descendant("term").map(|t| Step::Term(t.text())),
        (_, Some(n)) => Some(Step::Num(n)),
        _ => None,
    };
    let Some(own) = own else {
        return false;
    };
    let mut prefixes: Vec<Vec<Step>> = paths
        .iter()
        .flat_map(|p| (0..=p.len()).rev().map(|k| p[..k].to_vec()))
        .collect();
    prefixes.push(Vec::new());
    for prefix in &prefixes {
        let Some(parent) = el.at(prefix) else {
            continue;
        };
        if let Some(Kid::El(target)) = parent
            .kids
            .iter_mut()
            .find(|k| matches!(k, Kid::El(e) if e.tag == fragment.tag && e.matches(&own)))
        {
            *target = merged(target, fragment, part);
            return true;
        }
    }
    let parent_path = paths
        .first()
        .map(|p| match p.last() {
            Some(last) if *last == own => p[..p.len() - 1].to_vec(),
            _ => p.clone(),
        })
        .unwrap_or_default();
    let Some(parent) = el.at(&parent_path) else {
        return false;
    };
    let key = |e: &El| match &own {
        Step::Term(_) => e
            .descendant("term")
            .map(El::text)
            .unwrap_or_default()
            .to_lowercase(),
        Step::Num(_) => e.num().unwrap_or_default(),
    };
    let mine = key(fragment);
    let at = parent
        .kids
        .iter()
        .position(|k| match k {
            Kid::El(e) if e.tag == fragment.tag => match &own {
                Step::Term(_) => key(e) > mine,
                Step::Num(_) => num_order(&key(e), &mine).is_gt(),
            },
            _ => false,
        })
        .unwrap_or(parent.kids.len());
    parent.kids.insert(at, Kid::El(fragment.clone()));
    true
}

pub struct BcListed {
    pub dir: bool,
    pub title: String,
    pub id: String,
}

/// A CiviX folder's visible entries, in their order.
pub fn bclaws_listing(xml: &str) -> Result<Vec<BcListed>, String> {
    let doc = parse(xml)?;
    let root = doc.elements().next().ok_or("no root element")?;
    Ok(root
        .elements()
        .filter(|e| e.tag == "dir" || e.tag == "document")
        .filter(|e| e.child("CIVIX_DOCUMENT_VISIBLE").map(El::text).as_deref() == Some("true"))
        .filter_map(|e| {
            Some(BcListed {
                dir: e.tag == "dir",
                title: e.child("CIVIX_DOCUMENT_TITLE").map(El::text)?,
                id: e.child("CIVIX_DOCUMENT_ID").map(El::text)?,
            })
        })
        .collect())
}

/// An Act's or a regulation's XML, and its point-in-time XML when it has one.
pub fn bclaws_text(document: &str, pit: Option<&str>) -> Result<BcText, String> {
    let doc = parse(document)?;
    let root = doc.elements().next().ok_or("no root element")?;
    let title = root
        .child("title")
        .map(El::text)
        .filter(|t| !t.is_empty())
        .ok_or("no title")?;
    let field = |tag: &str| root.descendant(tag).map(El::text).filter(|t| !t.is_empty());
    let citation = match (field("yearenacted"), field("chapter"), field("regnum")) {
        (_, _, Some(reg)) => Some(format!("B.C. Reg. {reg}")),
        (Some(year), Some(chapter), _) => Some(format!("SBC {year}, c. {chapter}")),
        _ => None,
    };
    let enacted = field("assentedto")
        .or_else(|| field("deposited"))
        .or_else(|| field("filed"))
        .and_then(|d| iso(&d));
    let content = root.child("content").unwrap_or(root);
    let mut current = Vec::new();
    sections(content, &mut Vec::new(), &mut current);
    if current.is_empty() {
        return match root.attr("status") {
            Some("Repealed") => Ok(BcText {
                title,
                citation,
                enacted,
                states: Vec::new(),
                repealed: true,
                unplaced: Vec::new(),
            }),
            _ => Err("no section".to_string()),
        };
    }
    let mut changes = match pit {
        Some(xml) => changes(&parse(xml)?),
        None => Vec::new(),
    };
    changes.sort_by(|a, b| b.day.cmp(&a.day).then_with(|| added(b).cmp(&added(a))));
    let mut states = vec![articles(&current)];
    let (mut days, mut unplaced) = (Vec::new(), Vec::new());
    for group in changes.chunk_by(|a, b| a.day == b.day) {
        for change in group {
            if !roll_back(&mut current, change) {
                unplaced.push(change.note.clone());
            }
        }
        days.push(group[0].day.clone());
        states.push(articles(&current));
    }
    let starts = days.into_iter().map(Some).chain(std::iter::once(None));
    let mut states: Vec<(Option<String>, Vec<ConsolidatedArticle>)> = starts.zip(states).collect();
    states.reverse();
    Ok(BcText {
        title,
        citation,
        enacted,
        states,
        repealed: false,
        unplaced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACT: &str = r#"<?xml version="1.0" encoding="UTF-8"?><act:act xmlns:act="a" xmlns:bcl="b" xmlns:in="i" id="14015">
  <act:title>Water Sustainability Act</act:title>
  <act:chapter>15</act:chapter>
  <act:yearenacted>2014</act:yearenacted>
  <act:assentedto>May 29, 2014</act:assentedto>
  <act:content>
    <bcl:part id="p1"><bcl:num>1</bcl:num><bcl:text>Interpretation</bcl:text>
      <bcl:section id="s1"><bcl:marginalnote>Definitions</bcl:marginalnote><bcl:num>1</bcl:num>
        <bcl:subsection id="s1-1"><bcl:num>1</bcl:num><bcl:text>In this Act:</bcl:text>
          <bcl:definition id="d1"><bcl:text><in:term>alter</in:term> means change a well;</bcl:text></bcl:definition>
          <bcl:definition id="d2"><bcl:text><in:term>well</in:term> means a hole, and includes</bcl:text>
            <bcl:paragraph id="d2a"><bcl:num>a</bcl:num><bcl:text>a pit, and</bcl:text></bcl:paragraph>
          </bcl:definition>
        </bcl:subsection>
      </bcl:section>
      <bcl:section id="s2"><bcl:marginalnote>Appeals</bcl:marginalnote><bcl:num>2</bcl:num>
        <bcl:subsection id="s2-1"><bcl:num>1</bcl:num><bcl:text>An order may be appealed within 30 days, and the board must</bcl:text>
          <bcl:paragraph id="s2-1a"><bcl:num>a</bcl:num><bcl:text>hear it.</bcl:text></bcl:paragraph>
        </bcl:subsection>
        <bcl:subsection id="s2-2"><bcl:num>2</bcl:num><bcl:text>[Repealed 2015-10-192.]</bcl:text></bcl:subsection>
        <bcl:subsection id="s2-3"><bcl:num>3</bcl:num><bcl:text>The board may award costs.</bcl:text></bcl:subsection>
      </bcl:section>
      <bcl:section id="s2.1"><bcl:marginalnote>Fees</bcl:marginalnote><bcl:num>2.1</bcl:num><bcl:text>Fees are prescribed.</bcl:text></bcl:section>
    </bcl:part>
    <bcl:schedule id="sch"><bcl:scheduletitle>Schedule</bcl:scheduletitle><bcl:lefttext>Protected rivers:</bcl:lefttext><bcl:indent1>Fraser River</bcl:indent1></bcl:schedule>
  </act:content>
</act:act>"#;

    const PIT: &str = r#"<?xml version="1.0" encoding="UTF-8"?><act_pit xmlns:bcl="b" xmlns:in="i" id="14015_pit">
  <actname>Water Sustainability Act</actname>
  <change section="1"><changenote eff="February 22, 2019">Section 1 (1) definition of "alter" BEFORE amended by 2018-56-54(a), effective February 22, 2019.</changenote>
    <bcl:definition id="d1"><bcl:text><in:term>alter</in:term> means undertake a change;</bcl:text></bcl:definition></change>
  <change section="2"><changenote eff="March 30, 2023">Section 2 (1) (part) BEFORE amended by 2023-10-1163, effective March 30, 2023.</changenote>
    <bcl:subsection id="s2-1"><bcl:num>1</bcl:num><bcl:text>An order may be appealed, and the board must</bcl:text></bcl:subsection></change>
  <change section="2"><changenote eff="December 18, 2015">Section 2 (2) BEFORE repealed by 2015-10-192, effective December 18, 2015.</changenote>
    <bcl:subsection id="s2-2"><bcl:num>2</bcl:num><bcl:text>An appeal does not stay the order.</bcl:text></bcl:subsection></change>
  <change section="2"><changenote eff="August 14, 2020">Section 2 (3) was added by 2020-14-31(a), effective August 14, 2020.</changenote></change>
  <change section="2.1"><changenote eff="August 14, 2020">Section 2.1 was enacted by 2020-14-33, effective August 14, 2020.</changenote></change>
  <change section="1"><changenote eff="August 14, 2020">Section 1 (1) definition of "well", paragraph (a) was added by 2020-14-1, effective August 14, 2020.</changenote></change>
</act_pit>"#;

    fn text<'a>(
        state: &'a (Option<String>, Vec<ConsolidatedArticle>),
        num: &str,
    ) -> Option<&'a str> {
        state
            .1
            .iter()
            .find(|a| a.num == num)
            .map(|a| a.texte.as_str())
    }

    const OLDER: &str = r#"<act_pit xmlns:bcl="b" xmlns:in="i">
  <change section="2"><changenote eff="October 18, 2007">Sections 2.1 and 2.2 were enacted by 2007-14-3, effective October 18, 2007.</changenote></change>
  <change section="2"><changenote eff="October 18, 2007">Section 2 BEFORE amended by 2007-14-2, effective October 18, 2007.</changenote>
    <section><marginalnote>Appeals</marginalnote><sectionnumber>2</sectionnumber>
      <subsection><subsectionnumber>1</subsectionnumber><subsectiontext>An order may be appealed.</subsectiontext></subsection>
      <subsection><subsectionnumber>2</subsectionnumber><subsectiontext>An appeal stays nothing.</subsectiontext></subsection>
    </section></change>
  <change section="1"><changenote eff="October 18, 2007">Section 1 (1) (b) and (c) were added by 2007-14-1, effective October 18, 2007.</changenote></change>
</act_pit>"#;

    const LATER: &str = r#"<act:act xmlns:act="a" xmlns:bcl="b" id="1"><act:title>Appeals Act</act:title><act:content>
  <bcl:section id="s1"><bcl:num>1</bcl:num><bcl:subsection id="s1-1"><bcl:num>1</bcl:num><bcl:text>A board may</bcl:text>
    <bcl:paragraph id="a"><bcl:num>a</bcl:num><bcl:text>hear,</bcl:text></bcl:paragraph>
    <bcl:paragraph id="b"><bcl:num>b</bcl:num><bcl:text>decide,</bcl:text></bcl:paragraph>
    <bcl:paragraph id="c"><bcl:num>c</bcl:num><bcl:text>award costs.</bcl:text></bcl:paragraph></bcl:subsection></bcl:section>
  <bcl:section id="s2"><bcl:marginalnote>Appeals</bcl:marginalnote><bcl:num>2</bcl:num><bcl:text>An order may be appealed within 30 days.</bcl:text></bcl:section>
  <bcl:section id="s2.1"><bcl:num>2.1</bcl:num><bcl:text>Fees.</bcl:text></bcl:section>
  <bcl:section id="s2.2"><bcl:num>2.2</bcl:num><bcl:text>Costs.</bcl:text></bcl:section>
</act:content></act:act>"#;

    #[test]
    fn a_change_whose_eff_day_is_mistyped_takes_the_day_its_note_names() {
        let pit = r#"<act_pit id="96113_pit"><change section="36"><changenote eff="November 29, 20021">Section 36 (1) (b) BEFORE amended by <chapnum>2002-42-16</chapnum>, effective November 29, 2002 end of the day (BC Reg <regnum>307/2002</regnum>).</changenote></change>
<change section="1"><changenote eff="Not Applicable">Note: This regulation has been placed in the Regulations Point in Time collection.</changenote></change></act_pit>"#;
        let days: Vec<String> = changes(&parse(pit).unwrap())
            .into_iter()
            .map(|c| c.day)
            .collect();
        assert_eq!(days, ["2002-11-29"]);
    }

    #[test]
    fn an_older_change_without_ids_lands_by_its_numbers_and_a_day_s_additions_go_first() {
        let t = bclaws_text(LATER, Some(OLDER)).unwrap();
        assert!(t.unplaced.is_empty(), "{:?}", t.unplaced);
        let oldest = &t.states[0];
        assert_eq!(text(oldest, "1"), Some("(1) A board may\n(a) hear,"));
        assert_eq!(
            text(oldest, "2"),
            Some("Appeals\n(1) An order may be appealed.\n(2) An appeal stays nothing.")
        );
        assert_eq!(text(oldest, "2.1"), None);
        assert_eq!(text(oldest, "2.2"), None);
    }

    #[test]
    fn an_act_reads_as_its_sections_under_their_parts_its_schedule_one_article() {
        let t = bclaws_text(ACT, None).unwrap();
        assert_eq!(t.title, "Water Sustainability Act");
        assert_eq!(t.citation.as_deref(), Some("SBC 2014, c. 15"));
        assert_eq!(t.enacted.as_deref(), Some("2014-05-29"));
        assert_eq!(t.states.len(), 1);
        let (start, arts) = &t.states[0];
        assert_eq!(*start, None);
        let nums: Vec<&str> = arts.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, ["1", "2", "2.1", "Schedule"]);
        assert_eq!(
            arts[0].title_path.as_deref(),
            Some("Part 1 - Interpretation")
        );
        assert_eq!(
            arts[0].texte,
            "Definitions\n(1) In this Act:\nalter means change a well;\nwell means a hole, and includes\n(a) a pit, and"
        );
        assert_eq!(arts[3].title_path, None);
        assert_eq!(arts[3].texte, "Protected rivers:\nFraser River");
    }

    #[test]
    fn the_point_in_time_document_rolls_the_text_back_one_change_day_at_a_time() {
        let t = bclaws_text(ACT, Some(PIT)).unwrap();
        assert!(t.unplaced.is_empty());
        let starts: Vec<Option<&str>> = t.states.iter().map(|(d, _)| d.as_deref()).collect();
        assert_eq!(
            starts,
            [
                None,
                Some("2015-12-18"),
                Some("2019-02-22"),
                Some("2020-08-14"),
                Some("2023-03-30")
            ]
        );
        let oldest = &t.states[0];
        assert_eq!(
            text(oldest, "1"),
            Some("Definitions\n(1) In this Act:\nalter means undertake a change;\nwell means a hole, and includes")
        );
        assert_eq!(
            text(oldest, "2"),
            Some("Appeals\n(1) An order may be appealed, and the board must\n(a) hear it.\n(2) An appeal does not stay the order.")
        );
        assert_eq!(text(oldest, "2.1"), None);
        let before_2023 = &t.states[3];
        assert_eq!(text(before_2023, "2.1"), Some("Fees\nFees are prescribed."));
        assert_eq!(
            text(before_2023, "2"),
            Some("Appeals\n(1) An order may be appealed, and the board must\n(a) hear it.\n(2) [Repealed 2015-10-192.]\n(3) The board may award costs.")
        );
        let current = &bclaws_text(ACT, None).unwrap().states[0].1;
        let texts = |arts: &[ConsolidatedArticle]| -> Vec<String> {
            arts.iter().map(|a| a.texte.clone()).collect()
        };
        assert_eq!(texts(&t.states[4].1), texts(current));
    }
}
