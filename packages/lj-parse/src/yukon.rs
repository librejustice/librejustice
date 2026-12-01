//! Yukon's laws: the legislation listing, and a bilingual consolidation as `pdftohtml -xml` renders it, English on the left, French on the right.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::consolidated::ConsolidatedArticle;

pub struct YkListed {
    /// Under `LEGISLATION/`: `PRINCIPAL/2018/2018-0009/2018-0009_2.pdf`.
    pub path: String,
    pub number: String,
    pub regulation: bool,
    pub english: String,
    pub french: Option<String>,
    pub citation: Option<String>,
    pub citation_fr: Option<String>,
    pub commenced: Option<String>,
}

pub struct YkText {
    pub english: Vec<ConsolidatedArticle>,
    pub french: Vec<ConsolidatedArticle>,
    /// As the running head prints it, in capitals in some consolidations.
    pub title_fr: Option<String>,
}

static ROW_TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<td[^>]*>\s*<a (?:class="row\d+")?\s*href="/cms/images/LEGISLATION/((PRINCIPAL|SUBORDINATE)/[^"]+\.pdf)"[^>]*>([^<]*?)\s*(?:&nbsp;|<)"#).unwrap()
});
static NOTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"Legislation Number: ([0-9A-Z]{4}-[0-9A-Z]{4})(?:<hr class='notes'>([^"]*))?""#)
        .unwrap()
});
static COMMENCED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"title="Date Commenced" data-bs-content="([^"]+)""#).unwrap());
static ACT_EN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(R?SY) (\d{4}), c\.\s*([0-9A-Za-z.]*[0-9A-Za-z])").unwrap());
static ACT_FR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(LR?Y) (\d{4}), ch\.\s*([0-9A-Za-z.]*[0-9A-Za-z])").unwrap());
static OIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"O\.I\.C\. (\d{4}/\d+)").unwrap());

fn decode(s: &str) -> String {
    html_escape::decode_html_entities(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn names(title: &str) -> (String, Option<String>) {
    if !title.ends_with(')') {
        return (title.to_string(), None);
    }
    let mut depth = 0;
    for (i, c) in title.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    let english = title[..i].trim();
                    let french = title[i + 1..title.len() - 1].trim();
                    return match english.is_empty() {
                        true => (title.to_string(), None),
                        false => (english.to_string(), Some(french.to_string())),
                    };
                }
            }
            _ => {}
        }
    }
    (title.to_string(), None)
}

fn day(text: &str) -> Option<String> {
    ["%B %d, %Y", "%A, %d %B %Y"]
        .iter()
        .find_map(|f| {
            jiff::fmt::strtime::parse(f, text.trim())
                .ok()?
                .to_date()
                .ok()
        })
        .map(|d| d.to_string())
}

pub fn yukon_listing(page: &str) -> Vec<YkListed> {
    let mut out = Vec::new();
    for row in page.split("<tr").skip(1) {
        let Some(t) = ROW_TITLE.captures(row) else {
            continue;
        };
        let (english, french) = names(&decode(&t[3]));
        let regulation = &t[2] == "SUBORDINATE";
        let notes = NOTES.captures(row);
        let number = match &notes {
            Some(n) => n[1].to_string(),
            None => t[1].split('/').nth(2).unwrap_or_default().to_string(),
        };
        let remark = notes
            .as_ref()
            .and_then(|n| n.get(2))
            .map(|r| decode(r.as_str()))
            .unwrap_or_default();
        let (citation, citation_fr) = match regulation {
            true => {
                let oic = OIC.captures(&remark).map(|c| c[1].to_string());
                (
                    oic.as_ref().map(|n| format!("O.I.C. {n}")),
                    oic.map(|n| format!("Décret {n}")),
                )
            }
            false => (
                ACT_EN
                    .captures(&remark)
                    .map(|c| format!("{} {}, c. {}", &c[1], &c[2], &c[3])),
                ACT_FR
                    .captures(&remark)
                    .map(|c| format!("{} {}, ch. {}", &c[1], &c[2], &c[3])),
            ),
        };
        out.push(YkListed {
            path: t[1].to_string(),
            number,
            regulation,
            english,
            french,
            citation,
            citation_fr,
            commenced: COMMENCED.captures(row).and_then(|c| day(&decode(&c[1]))),
        });
    }
    out
}

static XML_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<page number="(\d+)"[^>]*height="(\d+)" width="(\d+)"|<fontspec id="(\d+)" size="(-?\d+)"|<text top="(-?\d+)" left="(-?\d+)" width="(\d+)" height="(\d+)" font="(\d+)">(.*?)</text>"#).unwrap()
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^((?:PART|PARTIE) [0-9A-Z.]+)(?:\s+[\x{2013}-]\s+(.+))?$").unwrap()
});
static DIVISION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^((?:DIVISION|SECTION) [0-9A-Z.]+)(?:\s+[\x{2013}-]\s+(.+))?$").unwrap()
});
static APPENDIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:SCHEDULE|ANNEXE|FORM|FORMULE|APPENDIX)\b").unwrap());
static SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d{1,3}(?:\.\d+)*)(?:\s+(.*))?$").unwrap());
static OLD_SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{1,3}(?:\.\d+)*)(?: ?\.\s+|\s+([A-Z«“].*)|(\(\d.*))(.*)$").unwrap()
});
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(?:\(\d+(?:\.\d+)?\)|\(?[a-z]{1,3}(?:\.\d+)?\)|\([ivxlc]+\)|[“«"]|\(?[A-Z](?:\.\d+)?\)|\d+(?:\.\d+)*\.\s)"#).unwrap()
});

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:sub)?(?:paragraphs?|sections?|clauses?)$|\b(?:sous-)?(?:alinéas?|paragraphes?|articles?)$").unwrap()
});

static PRINTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:(?:KING|QUEEN)'S PRINTER FOR (?:THE )?YUKON|L'IMPRIMEU(?:R|SE) (?:DU ROI|DE LA REINE))").unwrap()
});
static TERM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:«[^»]*»|“[^”]*”)\.?$").unwrap());

struct Run {
    page: usize,
    body: i32,
    top: i32,
    left: i32,
    right: i32,
    height: i32,
    size: i32,
    text: String,
}

struct Line {
    page: usize,
    low: bool,
    body: i32,
    top: i32,
    height: i32,
    size: i32,
    text: String,
}

fn mode(values: impl Iterator<Item = (i32, usize)>) -> Option<i32> {
    let mut count: HashMap<i32, usize> = HashMap::new();
    for (v, w) in values {
        *count.entry(v).or_default() += w;
    }
    count
        .into_iter()
        .max_by_key(|(v, n)| (*n, -v))
        .map(|(v, _)| v)
}

fn runs(xml: &str) -> (Vec<Run>, i32, i32) {
    let (mut sizes, mut out) = (HashMap::new(), Vec::new());
    let (mut page, mut height, mut width) = (0usize, 0, 0);
    for c in XML_ITEM.captures_iter(xml) {
        if let Some(n) = c.get(1) {
            page = n.as_str().parse().unwrap_or_default();
            height = c[2].parse().unwrap_or_default();
            width = c[3].parse().unwrap_or_default();
        } else if let Some(id) = c.get(4) {
            sizes.insert(
                id.as_str().to_string(),
                c[5].parse::<i32>().unwrap_or_default(),
            );
        } else {
            let text = html_escape::decode_html_entities(&TAG.replace_all(&c[11], "")).into_owned();
            let top: i32 = c[6].parse().unwrap_or_default();
            if text.trim().is_empty() || top > height * 9 / 10 {
                continue;
            }
            let left: i32 = c[7].parse().unwrap_or_default();
            out.push(Run {
                page,
                body: 0,
                top,
                left,
                right: left + c[8].parse::<i32>().unwrap_or_default(),
                height: c[9].parse().unwrap_or_default(),
                size: sizes.get(&c[10]).copied().unwrap_or_default(),
                text,
            });
        }
    }
    (out, height, width)
}

fn lines(mut runs: Vec<Run>, height: i32) -> Vec<Line> {
    runs.sort_by_key(|r| (r.page, r.top, r.left));
    let mut grouped: Vec<Vec<Run>> = Vec::new();
    for r in runs {
        match grouped.last_mut() {
            Some(g) if g[0].page == r.page && (r.top - g[0].top).abs() <= 4 => g.push(r),
            _ => grouped.push(vec![r]),
        }
    }
    grouped
        .into_iter()
        .map(|mut g| {
            g.sort_by_key(|r| r.left);
            let mut text = String::new();
            let mut right = i32::MIN;
            for r in &g {
                if !text.is_empty() && r.left > right + 3 && !text.ends_with(' ') {
                    text.push(' ');
                }
                text.push_str(&r.text);
                right = r.right;
            }
            Line {
                page: g[0].page,
                low: g[0].top * 5 > height * 4,
                body: g[0].body,
                top: g[0].top,
                height: g.iter().map(|r| r.height).max().unwrap_or_default(),
                size: g.iter().map(|r| r.size).max().unwrap_or_default(),
                text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            }
        })
        .collect()
}

#[derive(Default)]
struct Draft {
    num: String,
    path: Option<String>,
    headnote: Option<String>,
    lines: Vec<String>,
    nota: Vec<String>,
}

impl Draft {
    fn open(num: &str, path: &[Option<String>; 3], headnote: Option<&str>) -> Self {
        let names: Vec<&str> = path.iter().filter_map(|p| p.as_deref()).collect();
        Draft {
            num: num.to_string(),
            path: (!names.is_empty()).then(|| names.join(" > ")),
            headnote: headnote.map(str::to_string),
            ..Default::default()
        }
    }

    fn finish(self) -> ConsolidatedArticle {
        let lines: Vec<String> = self.headnote.into_iter().chain(self.lines).collect();
        ConsolidatedArticle {
            num: self.num,
            title_path: self.path,
            texte: lines.join("\n"),
            nota: (!self.nota.is_empty()).then(|| self.nota.join(" ")),
        }
    }
}

fn ends_clause(line: &str) -> bool {
    line.ends_with(['.', ';', ':', ','])
        || [" and", " or", " et", " ou"]
            .iter()
            .any(|w| line.ends_with(w))
}

#[derive(Clone, Copy, PartialEq)]
enum Set {
    Headnote,
    Path(usize),
    Nothing,
}

/// A column cut at the headings printed larger than its body, or, in an old regulation printed without them, at `1.`.
fn articles(lines: &[Line], title: i32, old: bool) -> Vec<ConsolidatedArticle> {
    let mut out = Vec::new();
    let mut current: Option<Draft> = None;
    let mut path: [Option<String>; 3] = Default::default();
    let mut pending: Option<usize> = None;
    let (mut started, mut appendix, mut note_open) = (false, false, false);
    let mut set = Set::Nothing;
    let mut last: Option<&Line> = None;
    for line in lines {
        let text = line.text.as_str();
        let close = |l: &Line| l.page == line.page && line.top - l.top <= l.height * 3 / 2;
        let gap = last.is_some_and(|l| l.page == line.page && line.top - l.top > l.height * 4 / 3);
        let follows = last.is_some_and(|l| l.size == line.size && close(l));
        let prev = last.replace(line);
        if line.size <= line.body {
            set = Set::Nothing;
        } else {
            note_open = false;
            let labelled = PART.is_match(text)
                || DIVISION.is_match(text)
                || APPENDIX.is_match(text)
                || SECTION.is_match(text);
            match (set, follows && !labelled, current.as_mut()) {
                (Set::Headnote, true, Some(d)) => {
                    if let Some(h) = d.headnote.as_mut() {
                        h.push(' ');
                        h.push_str(text);
                    }
                    continue;
                }
                (Set::Path(i), true, _) => {
                    if let Some(p) = path[i].as_mut() {
                        p.push(' ');
                        p.push_str(text);
                    }
                    continue;
                }
                _ => {}
            }
            set = Set::Nothing;
            if line.size >= title && !labelled {
                continue;
            }
            if let Some(d) = current.as_mut().filter(|_| appendix) {
                d.lines.push(text.to_string());
                continue;
            }
            if APPENDIX.is_match(text) && started {
                out.extend(current.take().map(Draft::finish));
                appendix = true;
                current = Some(Draft::open(text, &Default::default(), None));
                continue;
            }
            let labels = [&*PART, &*DIVISION]
                .into_iter()
                .enumerate()
                .find_map(|(i, re)| re.captures(text).map(|c| (i, c)));
            if let Some((i, c)) = labels.filter(|(i, _)| *i == 0 || started) {
                let name = match c.get(2) {
                    Some(t) => format!("{} - {}", &c[1], t.as_str()),
                    None => c[1].to_string(),
                };
                path[i] = Some(name);
                path[i + 1..].iter_mut().for_each(|p| *p = None);
                (pending, started) = (c.get(2).is_none().then_some(i), true);
                set = match pending {
                    Some(_) => Set::Nothing,
                    None => Set::Path(i),
                };
                continue;
            }
            let numbered = SECTION.captures(text).filter(|c| match c.get(2) {
                Some(h) => !old && !h.as_str().starts_with(char::is_lowercase),
                None => !old && !line.low,
            });
            if let Some(c) = numbered {
                (pending, started) = (None, true);
                out.extend(current.take().map(Draft::finish));
                if &c[1] == "1" && !out.is_empty() {
                    out.clear();
                    path = Default::default();
                }
                current = Some(Draft::open(&c[1], &path, c.get(2).map(|h| h.as_str())));
                set = Set::Headnote;
                continue;
            }
            if !started {
                continue;
            }
            let i = pending.take().unwrap_or(2);
            path[i] = Some(match path[i].take().filter(|_| i < 2) {
                Some(label) => format!("{label} - {text}"),
                None => text.to_string(),
            });
            set = Set::Path(i);
            continue;
        }
        if text.starts_with("Dated at") || text.starts_with("Fait à") {
            out.extend(current.take().map(Draft::finish));
            continue;
        }
        if text.starts_with('[') || note_open {
            if let Some(d) = current.as_mut() {
                d.nota.push(text.to_string());
            }
            note_open = !text.contains(']');
            continue;
        }
        if old && !appendix && (gap || prev.is_none_or(|p| ends_clause(&p.text))) {
            if let Some(c) = OLD_SECTION.captures(text) {
                started = true;
                out.extend(current.take().map(Draft::finish));
                if &c[1] == "1" && !out.is_empty() {
                    out.clear();
                    path = Default::default();
                }
                let mut d = Draft::open(&c[1], &path, None);
                let rest = [c.get(2), c.get(3), c.get(4)];
                d.lines
                    .push(rest.iter().flatten().map(|m| m.as_str()).collect());
                current = Some(d);
                continue;
            }
        }
        let Some(d) = current.as_mut() else {
            continue;
        };
        let opens = gap
            || (MARKER.is_match(text)
                && !TERM.is_match(text)
                && d.lines.last().is_some_and(|l| !REFERENCE.is_match(l)));
        match d.lines.last_mut().filter(|_| !opens) {
            Some(l) => {
                if !l.ends_with('-') {
                    l.push(' ');
                }
                l.push_str(text);
            }
            None => d.lines.push(text.to_string()),
        }
    }
    out.extend(current.map(Draft::finish));
    let mut seen = HashMap::<String, usize>::new();
    for a in &mut out {
        let n = seen.entry(a.num.clone()).or_default();
        *n += 1;
        if *n > 1 {
            a.num = format!("{} ({n})", a.num);
        }
    }
    out
}

/// Where the right-hand column starts: the end of the widest band of the page's middle no run covers; when `loose`, two runs may cover it, and a line alone at its height that starts past the first quarter is set aside.
fn gutter<'a>(runs: impl Iterator<Item = &'a Run> + Clone, width: i32, loose: bool) -> Option<i32> {
    let (from, to) = (width * 3 / 10, width * 7 / 10);
    let mut crossing = vec![0usize; (to - from) as usize];
    for r in runs.clone() {
        let alone = || runs.clone().filter(|o| (o.top - r.top).abs() <= 4).count() == 1;
        if loose && r.left > width / 4 && alone() {
            continue;
        }
        for x in r.left.max(from)..r.right.min(to) {
            crossing[(x - from) as usize] += 1;
        }
    }
    let tolerated = if loose { 2 } else { 0 };
    let covered: Vec<bool> = crossing.iter().map(|n| *n > tolerated).collect();
    let (mut best, mut start) = (None::<(i32, i32)>, None);
    for (i, c) in covered.iter().chain([&true]).enumerate() {
        match (c, start) {
            (false, None) => start = Some(i as i32),
            (true, Some(s)) => {
                if best.is_none_or(|(w, _)| i as i32 - s > w) {
                    best = Some((i as i32 - s, from + i as i32));
                }
                start = None;
            }
            _ => {}
        }
    }
    best.filter(|(w, _)| *w >= 6).map(|(_, end)| end)
}

fn shape(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect()
}

/// The lines printed at the same height on several pages in the top or bottom fifth; a bare number on half the pages, as a section number heading a page is not.
fn running_heads(runs: &[Run], height: i32, pages: usize) -> HashSet<(i32, String)> {
    let mut seen: HashMap<(i32, String), HashSet<usize>> = HashMap::new();
    for r in runs
        .iter()
        .filter(|r| r.top * 5 < height || r.top * 5 > height * 4)
        .filter(|r| !APPENDIX.is_match(r.text.trim()))
    {
        seen.entry((r.top / 8, shape(&r.text)))
            .or_default()
            .insert(r.page);
    }
    let floor = (pages / 3).clamp(2, 3);
    seen.into_iter()
        .filter(|((_, shape), on)| match shape.chars().all(|c| c == '#') {
            true => on.len() >= (pages / 2).max(2),
            false => on.len() >= floor,
        })
        .map(|(k, _)| k)
        .collect()
}

const FRENCH: [&str; 16] = [
    "le", "la", "les", "des", "du", "et", "est", "dans", "pour", "sur", "une", "aux", "au", "qui",
    "que", "par",
];
const ENGLISH: [&str; 16] = [
    "the", "of", "and", "to", "is", "are", "in", "for", "on", "an", "by", "with", "that", "which",
    "shall", "or",
];

/// Positive when the words read French, negative when they read English.
fn lean(text: &str) -> i32 {
    text.split(|c: char| !c.is_alphabetic())
        .map(|w| w.to_lowercase())
        .map(|w| i32::from(FRENCH.contains(&w.as_str())) - i32::from(ENGLISH.contains(&w.as_str())))
        .sum()
}

fn schedules_named(english: &mut [ConsolidatedArticle], french: &[ConsolidatedArticle]) {
    let french_names = french
        .iter()
        .filter(|a| APPENDIX.is_match(&a.num))
        .map(|a| &a.num);
    let english_ones = english.iter_mut().filter(|a| APPENDIX.is_match(&a.num));
    for (e, f) in english_ones.zip(french_names) {
        e.num = f.clone();
    }
}

pub fn yukon_text(xml: &str) -> Result<YkText, String> {
    let (mut all, height, width) = runs(xml);
    let printer: HashSet<(usize, i32)> = all
        .iter()
        .filter(|r| PRINTER.is_match(&r.text))
        .map(|r| (r.page, r.top))
        .collect();
    all.retain(|r| !printer.contains(&(r.page, r.top)));
    let mut bodies: HashMap<usize, HashMap<i32, usize>> = HashMap::new();
    for r in all.iter().filter(|r| r.size >= 5) {
        *bodies.entry(r.page).or_default().entry(r.size).or_default() += r.text.len();
    }
    let bodies: HashMap<usize, i32> = bodies
        .into_iter()
        .filter_map(|(page, sizes)| Some((page, mode(sizes.into_iter())?)))
        .collect();
    let body = mode(bodies.values().map(|b| (*b, 1))).ok_or("no text")?;
    for r in &mut all {
        r.body = bodies.get(&r.page).copied().unwrap_or(body);
    }
    let contents: Vec<usize> = all
        .iter()
        .filter(|r| {
            let t = r.text.trim().to_uppercase();
            t.starts_with("TABLE OF CONTENTS") || t.starts_with("TABLE DES MATIÈRES")
        })
        .map(|r| r.page)
        .collect();
    let mut pages: Vec<usize> = all.iter().map(|r| r.page).collect();
    pages.dedup();
    let heads = running_heads(&all, height, pages.len());
    let running = &heads;
    let body_runs = |page: usize| {
        all.iter().filter(move |r| {
            r.page == page
                && r.size * 100 >= r.body * 72
                && r.top * 200 >= height * 21
                && !running.contains(&(r.top / 8, shape(&r.text)))
        })
    };
    let leans = |page: usize, edge: Option<i32>| {
        let (mut left, mut right) = (0, 0);
        for r in body_runs(page) {
            match edge.is_some_and(|g| r.left >= g - 10) {
                true => right += lean(&r.text),
                false => left += lean(&r.text),
            }
        }
        (left, right)
    };
    let candidates: Vec<(usize, Option<i32>, i32, i32)> = pages
        .iter()
        .map(|&page| {
            let edge = gutter(body_runs(page), width, false);
            let (left, right) = leans(page, edge);
            (page, edge, left, right)
        })
        .collect();
    let confirmed: Vec<i32> = candidates
        .iter()
        .filter(|(_, e, l, r)| e.is_some() && *l <= -3 && *r >= 3)
        .filter_map(|(_, e, _, _)| *e)
        .collect();
    let near =
        |g: i32, by: i32| confirmed.is_empty() || confirmed.iter().any(|c| (g - c).abs() <= by);
    let mut edges: HashMap<usize, i32> = HashMap::new();
    let mut wide: HashMap<usize, bool> = HashMap::new();
    let mut french = false;
    for (page, edge, left, right) in candidates {
        let crossed = match edge {
            Some(_) => None,
            None => gutter(body_runs(page), width, true)
                .filter(|g| near(*g, 12))
                .filter(|g| matches!(leans(page, Some(*g)), (l, r) if l < 0 && r > 0)),
        };
        match (edge, crossed) {
            (Some(g), _) if left < 0 && right > 0 && near(g, 12) => {
                edges.insert(page, g);
            }
            (None, Some(g)) => {
                edges.insert(page, g);
            }
            (Some(g), _) if left.abs() + right.abs() < 4 && !confirmed.is_empty() && near(g, 4) => {
                edges.insert(page, g);
            }
            _ => {
                let named = body_runs(page).filter(|r| r.size > r.body).find_map(|r| {
                    let t = r.text.trim();
                    match () {
                        _ if t.starts_with("ANNEXE") || t.starts_with("FORMULE") => Some(true),
                        _ if APPENDIX.is_match(t) => Some(false),
                        _ => None,
                    }
                });
                let leaning = (left + right).abs() >= 3;
                french = named.unwrap_or(match leaning {
                    true => left + right > 0,
                    false => french,
                });
                wide.insert(page, french);
            }
        }
    }
    if edges.is_empty() {
        return Err("no two columns".to_string());
    }
    let edge_of = |page: usize| edges.get(&page).copied().unwrap_or(width / 2);
    let on_right = |r: &Run| match wide.get(&r.page) {
        Some(french) => *french,
        None => r.left >= edge_of(r.page) - 10,
    };
    let first_body_page = all
        .iter()
        .filter(|r| {
            r.size > r.body && !contents.contains(&r.page) && SECTION.is_match(r.text.trim())
        })
        .map(|r| r.page)
        .min();
    let title_fr = all
        .iter()
        .filter(|r| {
            Some(r.page) == first_body_page
                && r.left >= edge_of(r.page) - 10
                && r.top < height / 8
                && r.size * 10 < r.body * 8
        })
        .min_by_key(|r| (r.top, r.left))
        .map(|r| r.text.trim().to_string());
    let kept: Vec<Run> = all
        .into_iter()
        .filter(|r| {
            r.size * 100 >= r.body * 72
                && r.top * 200 >= height * 21
                && !contents.contains(&r.page)
                && !running.contains(&(r.top / 8, shape(&r.text)))
        })
        .collect();
    let title = kept
        .iter()
        .map(|r| r.size)
        .max()
        .unwrap_or_default()
        .max(body + 1);
    let (right, left): (Vec<Run>, Vec<Run>) = kept.into_iter().partition(on_right);
    let read = |column: Vec<Run>| {
        let column = lines(column, height);
        (
            articles(&column, title, false),
            articles(&column, title, true),
        )
    };
    let (french, english) = (read(right), read(left));
    let old = [&french, &english]
        .iter()
        .any(|(modern, older)| modern.is_empty() && !older.is_empty());
    let pick = |(modern, older): (Vec<ConsolidatedArticle>, Vec<ConsolidatedArticle>)| match modern
        .is_empty()
        || (old && !older.is_empty())
    {
        true => older,
        false => modern,
    };
    let (french, mut english) = (pick(french), pick(english));
    schedules_named(&mut english, &french);
    Ok(YkText {
        english,
        french,
        title_fr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_row_gives_the_file_the_names_the_citations_and_the_day_it_commenced() {
        let page = r#"<tr class="row0"><td class="displayNotes"><div data-bs-content="Legislation Number: 2018-0009<hr class='notes'>SY 2018, c.9<br />
s.1 - SY 2019, c.15<br /><br />
LY 2018, ch. 9<br />"></div></td>
<td>
<a class="row0"href="/cms/images/LEGISLATION/PRINCIPAL/2018/2018-0009/2018-0009_2.pdf" target="_blank" >Access to Information Act (Accès à l’information) &nbsp;<i class="x"></i></a></td>
<td class="hasTip commencement minColumn"><div title="Date Commenced" data-bs-content="April 1, 2021"></div></td></tr>
<div class="rowVersion"><b>Version :</b> 1<a style="color:#ffffff;"href="/cms/images/LEGISLATION/PRINCIPAL/2018/2018-0009/2018-0009_1.pdf"></a></div>
<tr class="collapse"><td class="displayNotes"><div data-bs-content="Legislation Number: 2024-0064<hr class='notes'>O.I.C. 2024/64"></div></td>
<td class="hasTip sub">
<a href="/cms/images/LEGISLATION/SUBORDINATE/2024/2024-0064/2024-0064_1.pdf" target="_blank" >Property Tax Exemptions (Societies) 2023 Regulation (Règlement sur les exonérations pour 2023 (sociétés)) &nbsp;<i></i></a></td>
<td><div title="Date Commenced" data-bs-content="Wednesday, 19 August 2026"></div></td></tr>"#;
        let listed = yukon_listing(page);
        assert_eq!(listed.len(), 2);
        let act = &listed[0];
        assert_eq!(act.path, "PRINCIPAL/2018/2018-0009/2018-0009_2.pdf");
        assert_eq!(act.number, "2018-0009");
        assert_eq!(act.english, "Access to Information Act");
        assert_eq!(act.french.as_deref(), Some("Accès à l’information"));
        assert_eq!(act.citation.as_deref(), Some("SY 2018, c. 9"));
        assert_eq!(act.citation_fr.as_deref(), Some("LY 2018, ch. 9"));
        assert_eq!(act.commenced.as_deref(), Some("2021-04-01"));
        let reg = &listed[1];
        assert!(reg.regulation);
        assert_eq!(
            reg.english,
            "Property Tax Exemptions (Societies) 2023 Regulation"
        );
        assert_eq!(
            reg.french.as_deref(),
            Some("Règlement sur les exonérations pour 2023 (sociétés)")
        );
        assert_eq!(reg.citation.as_deref(), Some("O.I.C. 2024/64"));
        assert_eq!(reg.citation_fr.as_deref(), Some("Décret 2024/64"));
        assert_eq!(reg.commenced.as_deref(), Some("2026-08-19"));
    }

    const PAGES: &str = r##"<pdf2xml>
<page number="3" position="absolute" top="0" left="0" height="1188" width="918">
	<fontspec id="1" size="10" family="I" color="#000000"/>
	<fontspec id="13" size="15" family="R" color="#000000"/>
	<fontspec id="16" size="17" family="B" color="#000000"/>
<text top="74" left="125" width="132" height="13" font="1"><i>Animal Act </i></text>
<text top="74" left="512" width="148" height="13" font="1"><i>TABLE DES MATIÈRES</i></text>
<text top="441" left="125" width="80" height="18" font="13">1 Definitions ........ 1</text>
<text top="441" left="512" width="80" height="18" font="13">1 Définitions ........ 1</text>
</page>
<page number="5" position="absolute" top="0" left="0" height="1188" width="918">
	<fontspec id="0" size="1" family="R" color="#000000"/>
	<fontspec id="11" size="21" family="B" color="#000000"/>
	<fontspec id="18" size="18" family="B" color="#000000"/>
	<fontspec id="20" size="12" family="I" color="#000000"/>
<text top="74" left="125" width="132" height="13" font="1"><i>Animal Act </i></text>
<text top="74" left="512" width="142" height="13" font="1"><i>Loi sur les animaux</i></text>
<text top="1111" left="189" width="268" height="13" font="13">UNOFFICIAL CONSOLIDATION OF THE STATUTES OF YUKON </text>
<text top="300" left="125" width="314" height="26" font="11"><b>ANIMAL ACT </b></text>
<text top="300" left="512" width="335" height="26" font="11"><b>LOI SUR LES ANIMAUX</b></text>
<text top="370" left="128" width="13" height="2" font="0"><b>PART 1 (PARTIE 1) </b></text>
<text top="380" left="125" width="63" height="22" font="18"><b>PART 1 </b></text>
<text top="380" left="512" width="80" height="22" font="18"><b>PARTIE 1 </b></text>
<text top="405" left="125" width="131" height="20" font="16"><b>INTERPRETATION </b></text>
<text top="405" left="512" width="131" height="20" font="16"><b>INTERPRÉTATION </b></text>
<text top="440" left="125" width="19" height="20" font="16"><b>1  </b></text>
<text top="440" left="176" width="108" height="20" font="16"><b>Definitions </b></text>
<text top="440" left="512" width="19" height="20" font="16"><b>1  </b></text>
<text top="440" left="563" width="76" height="20" font="16"><b>Définitions </b></text>
<text top="470" left="125" width="98" height="18" font="13">(1)  In this Act, “</text>
<text top="470" left="223" width="35" height="18" font="13"><b>lands</b></text>
<text top="470" left="258" width="210" height="18" font="13">” means properties to which</text>
<text top="488" left="125" width="98" height="18" font="13">the Act applies.</text>
<text top="470" left="512" width="300" height="18" font="13">(1) Dans la présente loi, « terres » désigne les</text>
<text top="488" left="512" width="200" height="18" font="13">terres régies par la loi.</text>
<text top="515" left="125" width="98" height="18" font="13">(2)  The council shall</text>
<text top="533" left="131" width="20" height="18" font="13">(a)</text>
<text top="533" left="176" width="200" height="18" font="13">meet; and</text>
<text top="551" left="131" width="20" height="18" font="13">(b)</text>
<text top="551" left="176" width="200" height="18" font="13">report.</text>
<text top="515" left="512" width="300" height="18" font="13">(2) Le conseil :</text>
<text top="533" left="516" width="20" height="18" font="13">a)</text>
<text top="533" left="563" width="200" height="18" font="13">se réunit;</text>
<text top="551" left="516" width="20" height="18" font="13">b)</text>
<text top="551" left="563" width="200" height="18" font="13">fait rapport.</text>
<text top="575" left="378" width="112" height="15" font="20"><i>[S.Y. 2002, c. 4, s. 1]</i></text>
<text top="575" left="750" width="127" height="15" font="20"><i>[L.Y. 2002, ch. 4, art. 1]</i></text>
<text top="600" left="125" width="19" height="20" font="16"><b>2  </b></text>
<text top="600" left="176" width="108" height="20" font="16"><b>Powers of the council in respect of</b></text>
<text top="620" left="176" width="108" height="20" font="16"><b>animals</b></text>
<text top="600" left="512" width="19" height="20" font="16"><b>2  </b></text>
<text top="600" left="563" width="76" height="20" font="16"><b>Pouvoirs du conseil</b></text>
<text top="650" left="125" width="98" height="18" font="13">The council may act.</text>
<text top="650" left="512" width="98" height="18" font="13">Le conseil peut agir.</text>
<text top="700" left="125" width="98" height="20" font="16"><b>SCHEDULE A</b></text>
<text top="700" left="512" width="98" height="20" font="16"><b>ANNEXE A</b></text>
<text top="730" left="125" width="98" height="18" font="13">Fees.</text>
<text top="730" left="512" width="98" height="18" font="13">Droits.</text>
</page>
</pdf2xml>"##;

    #[test]
    fn a_consolidation_reads_as_two_columns_cut_at_their_section_headings() {
        let t = yukon_text(PAGES).unwrap();
        assert_eq!(t.title_fr.as_deref(), Some("Loi sur les animaux"));
        let nums = |a: &[ConsolidatedArticle]| a.iter().map(|a| a.num.clone()).collect::<Vec<_>>();
        assert_eq!(nums(&t.french), ["1", "2", "ANNEXE A"]);
        assert_eq!(nums(&t.english), ["1", "2", "ANNEXE A"]);
        let en = &t.english[0];
        assert_eq!(en.title_path.as_deref(), Some("PART 1 - INTERPRETATION"));
        assert_eq!(
            en.texte,
            "Definitions\n(1) In this Act, “lands” means properties to which the Act applies.\n(2) The council shall\n(a) meet; and\n(b) report."
        );
        assert_eq!(en.nota.as_deref(), Some("[S.Y. 2002, c. 4, s. 1]"));
        let fr = &t.french[0];
        assert_eq!(fr.title_path.as_deref(), Some("PARTIE 1 - INTERPRÉTATION"));
        assert_eq!(
            fr.texte,
            "Définitions\n(1) Dans la présente loi, « terres » désigne les terres régies par la loi.\n(2) Le conseil :\na) se réunit;\nb) fait rapport."
        );
        assert_eq!(
            t.english[1].texte,
            "Powers of the council in respect of animals\nThe council may act."
        );
        assert_eq!(t.french[2].texte, "Droits.");
    }

    const OLD_ORDER: &str = r##"<pdf2xml producer="poppler" version="26.01.0">
<page number="1" position="absolute" top="0" left="0" height="1188" width="918">
	<fontspec id="0" size="14" family="StoneSans-Semibold" color="#231e20"/>
	<fontspec id="1" size="18" family="StoneSerif-Semibold" color="#231e20"/>
	<fontspec id="2" size="12" family="StoneSerif" color="#231e20"/>
	<fontspec id="3" size="12" family="StoneSerif" color="#231e20"/>
	<fontspec id="4" size="12" family="StoneSerif" color="#231e20"/>
	<fontspec id="5" size="9" family="StoneSerif" color="#231e20"/>
<text top="139" left="69" width="100" height="13" font="0"><b>O.I.C. 1984/309</b></text>
<text top="154" left="69" width="105" height="13" font="0"><b>MUNICIPAL ACT</b></text>
<text top="139" left="654" width="114" height="13" font="0"><b>DÉCRET 1984/309</b></text>
<text top="154" left="586" width="182" height="13" font="0"><b>LOI SUR LES MUNICIPALITÉS</b></text>
<text top="1011" left="415" width="8" height="13" font="0"><b>1</b></text>
<text top="1011" left="69" width="145" height="13" font="0"><b>YUKON REGULATIONS</b></text>
<text top="1011" left="606" width="162" height="13" font="0"><b>RÈGLEMENTS DU YUKON</b></text>
<text top="193" left="161" width="151" height="18" font="1"><b>MUNICIPAL ACT</b></text>
<text top="228" left="96" width="308" height="12" font="2">Pursuant to the provisions of Sections 7 and 9 of the</text>
<text top="243" left="69" width="335" height="12" font="3"><i>Municipal Act</i>, the Commissioner in Executive Council is</text>
<text top="258" left="69" width="245" height="12" font="2">pleased to and does hereby order as follows:</text>
<text top="288" left="96" width="308" height="12" font="4"><b>1. </b>Carmacks is established as a municipal corporation</text>
<text top="303" left="69" width="259" height="12" font="2">under the name of “The Village of Carmacks”.</text>
<text top="333" left="96" width="307" height="12" font="4"><b>2. </b>The boundaries and area of the Village of Carmacks</text>
<text top="348" left="69" width="194" height="12" font="2">are as set out in Schedule 1 hereto.</text>
<text top="393" left="96" width="308" height="12" font="4"><b>3. </b>In accordance with Section 16 of the <i>Municipal Act</i>,</text>
<text top="193" left="468" width="265" height="18" font="1"><b>LOI SUR LES MUNICIPALITÉS</b></text>
<text top="228" left="465" width="303" height="12" font="2">Conformément aux dispositions des articles 7 et 9 de</text>
<text top="243" left="433" width="334" height="12" font="2">la  <i>Loi sur les municipalités</i>, il plaît au Commissaire en</text>
<text top="258" left="433" width="219" height="12" font="2">conseil exécutif de décréter ce qui suit :</text>
<text top="288" left="460" width="308" height="12" font="4"><b>1. </b>Carmacks devient une corporation municipale sous</text>
<text top="303" left="433" width="174" height="12" font="2">le nom de village de Carmacks.</text>
<text top="333" left="460" width="307" height="12" font="4"><b>2.  </b>Les limites et la superficie du village de Carmacks</text>
<text top="348" left="433" width="243" height="12" font="2">correspondent à celles établies à l’annexe 1.</text>
<text top="393" left="460" width="307" height="12" font="4"><b>3.  </b>Conformément à l’article 16 de la <i>Loi sur les</i></text>
</page>
</pdf2xml>"##;

    #[test]
    fn an_order_numbered_the_old_way_reads_both_columns_the_old_way() {
        let t = yukon_text(OLD_ORDER).unwrap();
        let nums = |a: &[ConsolidatedArticle]| a.iter().map(|a| a.num.clone()).collect::<Vec<_>>();
        assert_eq!(nums(&t.french), ["1", "2", "3"]);
        assert_eq!(nums(&t.english), ["1", "2", "3"]);
        assert_eq!(
            t.french[1].texte,
            "Les limites et la superficie du village de Carmacks correspondent à celles établies à l’annexe 1."
        );
    }
}
