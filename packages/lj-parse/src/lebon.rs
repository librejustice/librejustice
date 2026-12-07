//! The Recueil des arrêts du Conseil d'État of 1821 to 1954 as Gallica serves it: a volume's OCR
//! and pagination, cut into the Conseil d'État's and the Tribunal des conflits' decisions.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use lj_core::decision::Decision;
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use serde_json::{json, Value};

pub const GALLICA_SOURCE: &str = "gallica";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LebonCourt {
    Ce,
    Tc,
}

impl LebonCourt {
    pub fn jurisdiction_type(self) -> &'static str {
        match self {
            LebonCourt::Ce => "CE",
            LebonCourt::Tc => "TC",
        }
    }

    pub fn jurisdiction_name(self) -> &'static str {
        match self {
            LebonCourt::Ce => "Conseil d'État",
            LebonCourt::Tc => "Tribunal des conflits",
        }
    }

    fn of(code: &str) -> Option<Self> {
        match code {
            "CE" => Some(LebonCourt::Ce),
            "TC" => Some(LebonCourt::Tc),
            _ => None,
        }
    }

    /// A number as the registries write it: digits alone, a Tribunal des conflits one on five.
    fn docket(self, raw: &str) -> String {
        let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
        match self {
            LebonCourt::Ce => digits,
            LebonCourt::Tc => format!("{digits:0>5}"),
        }
    }
}

/// One view of a volume: its printed page, its running head and its text, a line per paragraph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LebonView {
    pub page: Option<String>,
    pub running_head: String,
    pub text: String,
}

/// The printed page of each view, from Gallica's `Pagination` service; `NP` pages are left out.
pub fn lebon_pagination(xml: &str) -> Result<BTreeMap<usize, String>, String> {
    let mut reader = Reader::from_str(xml);
    let mut pages = BTreeMap::new();
    let (mut field, mut numero, mut ordre) = (String::new(), None::<String>, None::<usize>);
    loop {
        match reader
            .read_event()
            .map_err(|e| format!("pagination XML at byte {}: {e}", reader.buffer_position()))?
        {
            Event::Start(e) => field = String::from_utf8_lossy(e.local_name().as_ref()).into(),
            Event::Text(t) => {
                let value = t.xml10_content().map_err(|e| e.to_string())?;
                let value = value.trim();
                match field.as_str() {
                    "numero" => numero = Some(value.to_string()),
                    "ordre" => {
                        ordre = Some(value.parse().map_err(|_| format!("ordre {value:?}"))?);
                    }
                    _ => {}
                }
            }
            Event::End(e) => {
                field.clear();
                if e.local_name().as_ref() == b"page" {
                    let ordre = ordre.take().ok_or("a page without ordre")?;
                    if let Some(n) = numero.take().filter(|n| n != "NP" && !n.is_empty()) {
                        pages.insert(ordre, n);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(pages)
}

/// The volume's catalogue description, `1936 (SER2,T106).`, `1905 (TB VICENNALE,VOL2)-1924`.
pub fn lebon_description(html: &str) -> Option<String> {
    static META: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<meta name="DC\.description" content="([^"]*\([^"]*)">"#).expect("regex")
    });
    META.captures(html).map(|c| c[1].trim().to_string())
}

/// Whether the description is that of a volume of tables, which holds no decision.
pub fn lebon_is_tables(description: &str) -> bool {
    description.contains("TB")
}

/// The views of a volume's `texteBrut`, view `k` at index `k` as the pagination numbers them.
pub fn lebon_views(html: &str, pages: &BTreeMap<usize, String>) -> Vec<LebonView> {
    static PARA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<p\b[^>]*>(.*?)</p>").expect("regex"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
    let body = html.find("<hr").map_or("", |i| &html[i..]);
    body.split("<hr>")
        .enumerate()
        .map(|(k, piece)| {
            let paragraphs: Vec<String> = PARA
                .captures_iter(piece)
                .map(|c| {
                    let text = TAG.replace_all(&c[1], " ");
                    html_escape::decode_html_entities(&text)
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|p| !p.is_empty() && !is_signature(p))
                .collect();
            let heads = paragraphs
                .iter()
                .take(3)
                .take_while(|p| is_running_head(p))
                .count();
            LebonView {
                page: pages.get(&k).cloned(),
                running_head: paragraphs[..heads].join(" "),
                text: join_lines(&paragraphs[heads..]),
            }
        })
        .collect()
}

/// A page's head: its number, a date line, or the subject and date in capitals.
fn is_running_head(p: &str) -> bool {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\S{1,4}$").expect("regex"));
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\d{1,2}(?:er)?\s+[a-zéû]+\s+1[89]\d\d\.?$").expect("regex")
    });
    if NUMBER.is_match(p) || DATE.is_match(p) {
        return true;
    }
    let letters: Vec<char> = p.chars().filter(|c| c.is_alphabetic()).collect();
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    p.chars().count() <= 140 && letters.len() >= 4 && upper * 10 >= letters.len() * 8
}

/// The printer's signature at a gathering's foot, `T. 106. - ANNÉE 1936. 7`.
fn is_signature(p: &str) -> bool {
    static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^T\.\s*\d+\.?\s*\S{1,3}\s*ANN\S*\s*\S{4}\.?\s*\d*$").expect("regex")
    });
    SIGNATURE.is_match(p)
}

/// Paragraphs a line each, less the cut word Gallica repeats at the next line's start.
fn join_lines(paragraphs: &[String]) -> String {
    let mut out = String::new();
    for p in paragraphs {
        let mut line = p.as_str();
        if let (Some(last), Some(first)) =
            (out.split_whitespace().last(), p.split_whitespace().next())
        {
            if first.chars().count() >= 4 && last == first {
                line = p[first.len()..].trim_start();
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

/// A decision of the Recueil, from its head to its dispositive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LebonDecision {
    pub court: LebonCourt,
    /// The view the head falls on.
    pub view: usize,
    /// The printed page the decision opens on, its abstract included.
    pub page: Option<String>,
    pub date: String,
    pub numbers: Vec<String>,
    pub formation: Option<String>,
    pub name: Option<String>,
    /// The editors' abstract set above the head.
    pub abstract_text: String,
    /// The head, then the decision.
    pub text: String,
    /// Where the head ends in `text`.
    pub head_len: usize,
}

const MONTH: &str =
    r"(?:janv|févr|fév|fevr|mars|avr|mai|juin|juil|août|aout|sept|oct|nov|déc|dec)[a-zéû]*\.?";
const NUM: &str = r"(?:\d{1,3}(?:[.,:\x{201E}]\s?\d{3})+|\d{1,2}-\d{3}\b|\d{2,3}\s\d{3}\b|\d{1,6})(?:\s*(?:bis|ter)\b)?";
const SEP: &str = r"\s*(?:\.\s*)?(?:[-\x{2014}\x{2013}\x{25A0}\x{2022}]*[\x{2014}\x{2013}][-\x{2014}\x{2013}\x{25A0}\x{2022}]*|-{1,2})\s*";
const TRIM: &str = ".,;:'\"«»*\u{2014}\u{2013}\u{2022}\u{25A0}-";

static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    let nums = format!(r"{NUM}(?:\s*\.?\s*(?:,|et|à|-|\x{{2014}}|\x{{2013}})\s*{NUM})*");
    Regex::new(&format!(
        r"(?i)\(\s*(?:(?P<serial>\d{{1,4}})[il]?\s*(?P<dot>\.)?{SEP})?(?:(?P<nums>{nums})\s*[.,]?{SEP})?(?P<d>[1lI]\s?er|\d{{1,2}}|[Il][\dIl]|\d[Il])\s*[,.]?\s*(?P<m>{MONTH})(?:\s*(?P<y>1[89]\d\d))?"
    ))
    .expect("regex")
});

struct Head {
    start: usize,
    end: usize,
    date: (i16, i8, i8),
    tail: Tail,
    tc_after: bool,
    /// A head opened by its number alone, `(154.-14 janvier.`, as the Tribunal des conflits' were.
    tc_serial: bool,
    serial: Option<String>,
}

#[derive(Default)]
struct Tail {
    formation: Option<String>,
    numbers: Vec<String>,
    name: Option<String>,
    /// A name of short words, `Gy`, `Le Do`, the text alone tells from an OCR fragment.
    short: Option<String>,
}

/// The part of the volume a view belongs to, read from its running head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Ce,
    Tc,
    Comptes,
}

fn part(running_head: &str, previous: Part) -> Part {
    static TC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\bTR\S{0,2}B(?:\S{0,5}\s*D\S{1,3}\s*CONFLITS|\W*$)|D[ÉE]CISIONS\s+D\S{1,3}\s+TRIBUNAL|^\W*(?:\d+\s*)?CONFLITS\b",
        )
            .expect("regex")
    });
    static COMPTES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)COUR\s+DES\s+COMPTES").expect("regex"));
    static CONSEIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)CONSEIL\s+D").expect("regex"));
    if COMPTES.is_match(running_head) {
        Part::Comptes
    } else if TC.is_match(running_head) && !CONSEIL.is_match(running_head) {
        Part::Tc
    } else if running_head.chars().filter(|c| c.is_alphabetic()).count() >= 6 {
        Part::Ce
    } else {
        previous
    }
}

/// The decisions of a volume up to its tables; `year` dates a head no page head above it dates.
pub fn lebon_decisions(views: &[LebonView], year: i16) -> Vec<LebonDecision> {
    static TABLES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bTABLE\b.{0,40}\b(?:NOMS?|MATI[ÈE]RES|CHRONOLOGIQUE|ALPHAB[ÉE]TIQUE)")
            .expect("regex")
    });
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(1[89]\d\d)\b").expect("regex"));
    let end = views
        .iter()
        .enumerate()
        .skip(views.len() / 2)
        .find(|(_, v)| {
            let opening: String = v.text.chars().take(300).collect();
            TABLES.is_match(&v.running_head) || TABLES.is_match(&opening)
        })
        .map_or(views.len(), |(k, _)| k);

    let mut flat = String::new();
    let mut starts = Vec::with_capacity(end);
    let mut years = Vec::with_capacity(end);
    let mut parts = Vec::with_capacity(end);
    let (mut carried, mut current) = (None, Part::Ce);
    for v in &views[..end] {
        current = part(&v.running_head, current);
        starts.push(flat.len());
        if current != Part::Comptes {
            if year < 1848 {
                flat.push_str(&old_era_text(&v.text, year));
            } else {
                flat.push_str(&v.text);
            }
        }
        flat.push('\n');
        if let Some(y) = YEAR
            .captures_iter(&v.running_head)
            .last()
            .and_then(|c| c[1].parse::<i16>().ok())
            .filter(|y| (year - 1..=year + 1).contains(y))
        {
            carried = Some(y);
        }
        years.push(carried.unwrap_or(year));
        parts.push(current);
    }
    let view_of = |pos: usize| starts.partition_point(|&s| s <= pos).saturating_sub(1);

    let heads: Vec<Head> = HEAD
        .captures_iter(&flat)
        .filter_map(|c| head(&flat, &c, year, |pos| years[view_of(pos)]))
        .collect();

    static NEXT_CASE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\s*(?:\d+\s*\S{0,3}|1re|2e)\s*esp(?:\.|[èe]ce\.?)\s*[\x{2014}\x{2013}-]?\s*$",
        )
        .expect("regex")
    });
    // The first Tribunal des conflits, 1850-1851, enacts after the editors' account of the facts,
    // and its heads, like the Conseil d'État's then, open on the editors' serial.
    static ENACTED_TC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)PEUPLE\s+FRAN\S{2,6}\s*,?\s*\W{0,4}\s*le\s+tribunal\s+des\s+conflits")
            .expect("regex")
    });
    static FIRST_TC: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)arr[êe]t[ée]\s+de\s+conflit|conflit\s+motiv|[ée]lev[ée]\s+le\s+conflit|conflit\s+(?:a|avait)\s+[ée]t[ée]\s+[ée]lev|tribunal\s+des\s+conflits")
            .expect("regex")
    });
    let mut opens = Vec::with_capacity(heads.len());
    for (i, h) in heads.iter().enumerate() {
        let (from, unknown) = match i {
            0 => (starts[view_of(h.start)], starts[view_of(h.start)]),
            _ => (heads[i - 1].end.min(h.start), h.start),
        };
        opens.push(closing(&flat[from..h.start]).map_or(unknown, |e| from + e));
    }
    heads
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let until = match opens.get(i + 1) {
                Some(&next) => next.max(h.start),
                None => closing(&flat[h.end..]).map_or(flat.len(), |e| h.end + e),
            };
            let view = view_of(h.start);
            let (y, m, d) = h.date;
            // The Tribunal des conflits had numbered under 2,000 cases by 1954.
            let ce_number = h
                .tail
                .numbers
                .first()
                .is_some_and(|n| LebonCourt::Ce.docket(n).len() >= 5);
            let body = &flat[h.end..until];
            let enacted_tc = ENACTED_TC.is_match(body)
                || ((1850..=1851).contains(&h.date.0)
                    && h.tail.numbers.is_empty()
                    && h.serial.is_some()
                    && FIRST_TC.is_match(body));
            let court = if !ce_number
                && (parts[view] == Part::Tc || h.tc_after || h.tc_serial || enacted_tc)
            {
                LebonCourt::Tc
            } else {
                LebonCourt::Ce
            };
            LebonDecision {
                court,
                view,
                page: views[view_of(opens[i])].page.clone(),
                date: format!("{y:04}-{m:02}-{d:02}"),
                numbers: match (&h.serial, court) {
                    // Before 1848 the Conseil d'État's dockets run on four figures, read as a serial.
                    (Some(s), _)
                        if h.tail.numbers.is_empty()
                            && (court == LebonCourt::Tc || year < 1848) =>
                    {
                        vec![court.docket(s)]
                    }
                    _ => h.tail.numbers.iter().map(|n| court.docket(n)).collect(),
                },
                formation: h.tail.formation.clone().filter(|_| court == LebonCourt::Ce),
                name: h
                    .tail
                    .name
                    .clone()
                    .or_else(|| h.tail.short.as_deref().and_then(|s| named_in_text(body, s))),
                abstract_text: NEXT_CASE
                    .replace(flat[opens[i]..h.start].trim(), "")
                    .into_owned(),
                head_len: h.end - h.start,
                text: NEXT_CASE
                    .replace(flat[h.start..until].trim(), "")
                    .into_owned(),
            }
        })
        .collect()
}

/// A head of short words, `Gy`, `Le Do`, `Or th`, names the party the text calls by them after a
/// civility, `le sieur Gy`, `le sieur Henri Orth`, in the text's spelling.
fn named_in_text(body: &str, short: &str) -> Option<String> {
    let words: Vec<String> = short.split_whitespace().map(regex::escape).collect();
    let called = Regex::new(&format!(
        r"(?i:\b(?:sieurs?|dames?|demoiselles?|veuve))\s+(?:\p{{Lu}}\p{{Ll}}+\s+)?({})(?:[^\p{{L}}]|$)",
        words.join(r"\s*")
    ))
    .expect("regex");
    called
        .captures(body)
        .map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Where the next decision opens in `gap`: after the last bracketed dispositive or 1848's counsel
/// line, at the subject chain its abstract opens on (`TRAVAUX PUBLICS. - INDEMNITÉ.`) if one follows.
fn closing(gap: &str) -> Option<usize> {
    // `TRAVAUX PUBLICS. - INDEMNITÉ.`, `CONTRIB. DIR. (PAT.). - COIFFEUR`, or a part's heading
    // alone on its line, `CONTRIBUTIONS DIRECTES ET TAXES ASSIMILÉES.`
    static CHAIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)(?:\p{Lu}[\p{Lu}'\x{2019} ,()-]{1,}(?:\.\s?\(?\p{Lu}[\p{Lu}'\x{2019} ,()-]*)*\.\)?\.?\s*[\x{2014}\x{2013}-]+\s*)+\p{Lu}|^\s*\p{Lu}[\p{Lu}\d'\x{2019} ,()-]{8,}\.?\s*$")
            .expect("regex")
    });
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\.\.\.\s*\((?:[^()]|\([^()]*\))*\)\s*\.?|\((?:rejet|annul|conflit|arr[êe]t[ée]|d[ée]cision|d[ée]charge|r[ée]duction|non-lieu|renvoi|sursis|[ée]lection|op[ée]rations|r[ée]formation|d[ée]sistement)(?:[^()]|\([^()]*\))*\)\s*\.?\s*\n|(?:commiss\.\s*du\s*(?:roi|gouv\S*)|min\.\s*pub\.|avocats?|,\s*rapp?\.)\s*\.?\s*(?:[\x{2014}\x{2013}-]\s*)?\n",
        )
        .expect("regex")
    });
    let end = END.find_iter(gap).last().map(|m| m.end());
    let after = end.unwrap_or(0);
    CHAIN
        .find(&gap[after..])
        .map(|m| after + m.start() + (m.as_str().len() - m.as_str().trim_start().len()))
        .or(end)
}

fn head(
    flat: &str,
    c: &regex::Captures<'_>,
    volume_year: i16,
    page_year: impl Fn(usize) -> i16,
) -> Option<Head> {
    static AFTER_DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"^\s*[.,]?{SEP}")).expect("regex"));
    static TC_AFTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\W{0,6}(?:(?:le\s+)?tribunal\s+des\s+conflits|v?u\W{1,3}l.arr\S{3,4}[^;]{0,160}?\s[ée]lev[ée]\s+le\s+con\S{3,5}|vu\s+la\s+requ\S{3,4}[^;]{0,400}?plaise\s+au\s+tribunal\b)",
        )
        .expect("regex")
    });
    let whole = c.get(0).expect("match");
    let serial = c.name("serial").map(|m| m.as_str());
    let nums = c.name("nums").map(|m| m.as_str());
    let close = closing_bracket(flat, whole.start(), whole.end())?;
    let rest = &flat[whole.end()..close];
    if serial.is_none() && nums.is_none() && !AFTER_DATE.is_match(rest) {
        return None;
    }
    let day: i8 = if c["d"].ends_with("er") {
        1
    } else {
        c["d"].replace(['I', 'l', 'i', 'L'], "1").parse().ok()?
    };
    // Old-style figures: the OCR reads a 3 as a 5, `5o mai` for the 30th.
    let day = if (50..=51).contains(&day) {
        day - 20
    } else {
        day
    };
    let month = month(&c["m"])?;
    let year = match c.name("y") {
        // Old-style figures again: `1825` printed for 1823.
        Some(y) if volume_year < 1848 => [y.as_str().to_string(), y.as_str().replace('5', "3")]
            .iter()
            .filter_map(|y| y.parse().ok())
            .find(|y| (volume_year - 1..=volume_year + 1).contains(y))?,
        Some(y) => y.as_str().parse().ok()?,
        None => page_year(whole.start()),
    };
    if !(volume_year - 1..=volume_year + 1).contains(&year) {
        return None;
    }
    jiff::civil::Date::new(year, month, day).ok()?;
    let mut tail = tail(rest)?;
    let tc_serial = nums.is_none() && c.name("dot").is_some() && (1872..=1948).contains(&year);
    match (serial, nums) {
        (_, Some(n)) => tail.numbers = split_numbers(n),
        (Some(s), None) if tc_serial => tail.numbers = vec![s.to_string()],
        _ => {}
    }
    let after: String = flat[close + 1..].chars().take(600).collect();
    Some(Head {
        start: whole.start(),
        end: close + 1,
        date: (year, month, day),
        tail,
        tc_after: TC_AFTER.is_match(&after),
        tc_serial,
        serial: serial.map(String::from),
    })
}

/// The bracket that closes the head opened at `open`, within a head's reach, else the end of the
/// line the head's day ends on, `after`, when the OCR lost the bracket.
fn closing_bracket(flat: &str, open: usize, after: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut line_end = None;
    for (i, ch) in flat[open..].char_indices().take(900) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            '\n' if line_end.is_none() && open + i >= after => line_end = Some(open + i),
            _ => {}
        }
    }
    line_end.filter(|&e| e - open <= 600)
}

fn trim(s: &str) -> String {
    s.trim_matches(|c: char| c.is_whitespace() || TRIM.contains(c))
        .to_string()
}

/// What follows the day in a head: formation, numbers, then the parties' name before the bench;
/// `None` for a Cour des comptes chamber's.
fn tail(rest: &str) -> Option<Tail> {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s*(?:[-\x{2014}\x{2013}\x{25A0}\x{2022}]*[\x{2014}\x{2013}][-\x{2014}\x{2013}\x{25A0}\x{2022}]*|\.\s*-{1,2}|\s-{1,2}\s)\s*").expect("regex")
    });
    static NUMS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?i)^{NUM}(?:\s*(?:,|et|à|-)\s*{NUM})*")).expect("regex")
    });
    static BENCH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^\p{L}])(?:M\s?[MUN]\b|M[MUN]?[.,]{1,2}\s|Mes?\s|MMes\s)")
            .expect("regex")
    });
    static SUB_SECTION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\S\.\s*-\s*(s[eéo][ce])").expect("regex"));
    static CONFLICT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^con[a-z]{1,5}[.,]?\s*(\d)").expect("regex"));
    // OCR reads a docket's 8 as S: `S9.667`, `88,82S`.
    static S_FOR_8: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\dS]{1,3}(?:[.,]\s?[\dS]{3})+").expect("regex"));
    static AGAINST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|[\s,])c\.?\s*$").expect("regex"));
    static SHORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\p{Lu}\p{Ll}?(?:\s\p{L}{1,2})*$").expect("regex"));
    static SPENT_DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?i)^(?:{MONTH}\s*)?1[89]\S{{2}}$")).expect("regex")
    });
    let rest = SUB_SECTION.replace_all(rest, "s-$1");
    let mut t = Tail::default();
    for segment in SPLIT.split(&rest) {
        let mut s = trim(segment);
        if s.is_empty() {
            continue;
        }
        if t.name.is_none() && t.numbers.is_empty() {
            while let Some((read, used)) = bench(&s) {
                match read {
                    Bench::Chamber => return None,
                    Bench::Formation(f) => t.formation = t.formation.or(f),
                }
                s = trim(&s[used..]);
            }
            if s.is_empty() {
                continue;
            }
        }
        if t.numbers.is_empty() {
            if let Some(c) = CONFLICT.captures(&s) {
                s = s[c.get(1).expect("group").start()..].to_string();
            }
            if let Some(m) = S_FOR_8.find(&s).filter(|m| m.as_str().contains('S')) {
                s = format!("{}{}", m.as_str().replace('S', "8"), &s[m.end()..]);
            }
            let junk = s.len() - s.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
            if junk > 0 && junk <= 3 {
                s = s[junk..].to_string();
            }
            if let Some(m) = NUMS.find(&s).filter(|m| {
                let mut after = s[m.end()..].chars();
                match after.next() {
                    None | Some(' ' | ':' | ';') => true,
                    Some('.' | ',') => after.next().is_none_or(|c| !c.is_alphanumeric()),
                    _ => false,
                }
            }) {
                t.numbers = split_numbers(m.as_str());
                s = trim(&s[m.end()..]);
                if s.is_empty() {
                    continue;
                }
            }
        }
        if SPENT_DATE.is_match(&s) {
            continue;
        }
        // `Chovin, c. MM. de Montluc, préfet`: an opposing party, not the bench.
        let bench_at = BENCH
            .find_iter(&s)
            .map(|m| m.start())
            .find(|&i| !AGAINST.is_match(&s[..i]));
        let n = name(&s[..bench_at.unwrap_or(s.len())]);
        if lebon_names_a_party(&n) {
            t.name = Some(n.chars().take(300).collect());
        } else if t.short.is_none() && SHORT.is_match(&n) {
            t.short = Some(n);
        }
        if t.name.is_some() || bench_at.is_some() {
            break;
        }
    }
    Some(t)
}

/// The parties' name on one line, less the damaged numbers or year before it and a trailing note
/// call.
fn name(raw: &str) -> String {
    static YEAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^1[89][\dSsiIlO]{1,2}\.?").expect("regex"));
    static LEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[^\p{L}]+|(?:\S*\d\S*|et|à)(?:\s+|$))+").expect("regex"));
    static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(\d\)\s*$").expect("regex"));
    // A bench the OCR damaged past BENCH: `Amenc-UH. Thirria, rap.`, `Balguerie. Chauffard, rap.`.
    static REPORTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[-.\s'(]|^)(?:[^\s.]{1,4}\.{1,2}\s*)?(?:de\s+|d'|le\s+|la\s+)?\p{Lu}[^,;.]{1,40}?[,.]?\s*-?rapp?\b|\p{Ll}M[MN]\.\s")
            .expect("regex")
    });
    let n = YEAR.replace(raw.trim(), "");
    let n = LEAD.replace(&n, "");
    let n = trim(&NOTE.replace(&n, ""));
    let n = match REPORTER.find(&n) {
        Some(m) => {
            let glued = m.as_str().chars().next().filter(|c| c.is_lowercase());
            trim(&n[..m.start() + glued.map_or(0, char::len_utf8)])
        }
        None => n,
    };
    n.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether a head's name holds a word of a party's name: three letters or more, and not a formation's the OCR damaged past `bench` (`lr" s-sect. spéc`, `Seçt. spéç`,
/// `spéchle`) nor a fragment (`AU`, `El`). As the head writes them, an initialism (`S. N. C. F`)
/// and an election with its place (`El. de Fa`, `El. d'Ax`) name a party too.
fn lebon_names_a_party(name: &str) -> bool {
    static FORMATION_WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:s[eéo][ce][tl]\S*|section|cont|contentieux|temp|temporaire|sp[ée][ce]|sp[ée]cia[il]e?s?|ass|assembl[ée]e|pl[ée]n|pl[ée]ni[èe]re|publ|publique|r[ée]unies|chambre)$")
            .expect("regex")
    });
    // The OCR glues letters to an accented `spéc`, where a party's `Spec` carries none: `Specque`.
    static GLUED_SPEC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^sp[éè]\p{L}").expect("regex"));
    // `Sous` alone is a party's name, the sieur Sous.
    static SUBSECTION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bsous\W*s[eéo][ce][tl]").expect("regex"));
    static INITIALISM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\p{Lu}\.(?:\s?\p{Lu}\.){1,}\s?\p{Lu}\.?$").expect("regex"));
    static ELECTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[EÉ]l\.\s*(?:de\s+la\s+|de\s+l['’]|de\s+|du\s+|des\s+|d['’])\p{Lu}[\p{L}'’ -]*\p{L}$")
            .expect("regex")
    });
    let glued: Vec<String> = name
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| GLUED_SPEC.is_match(w))
        .map(lj_fold::fold)
        .collect();
    let folded = lj_fold::fold(name);
    SUBSECTION
        .replace_all(&folded, " ")
        .split(|c: char| !c.is_alphabetic())
        .any(|w| {
            w.chars().count() >= 3 && !FORMATION_WORD.is_match(w) && !glued.iter().any(|g| g == w)
        })
        // `C. S. C. P.`, the pensions commission, read `G. S. C. P` by the OCR too.
        || (INITIALISM.is_match(name)
            && folded.chars().any(|c| c.is_alphabetic() && !"csgpi".contains(c)))
        || ELECTION.is_match(name)
}

enum Bench {
    Formation(Option<String>),
    Chamber,
}

/// A head's bench and the bytes it takes: a Conseil d'État formation, OCR noise included
/// (`59 s.-sect.` for the fifth sub-section), or a Cour des comptes chamber.
fn bench(s: &str) -> Option<(Bench, usize)> {
    static CHAMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[\d\W]{0,4}\s*ch(?:\.|ambre|\b)").expect("regex"));
    static ASSEMBLY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:assembl\S*(?:\s+(?:pl[ée]ni[èe]re|publ\S*))?|ass\.(?:\s*(?:pl[ée]n|publ)\S*)?)")
            .expect("regex")
    });
    static SECTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:sec[tl][il1]o\S(?:\s+du\s+contentieux)?|sect\b\.?)").expect("regex")
    });
    static PENSIONS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:c\.?\s*s\.?\s*c\.?\s*p\.?|comm(?:\.|ission)?\s+sp[ée]c\S*(?:\s+(?:de\s+)?cass\S*)?(?:\s+(?:des\s+)?pens\S*)?)(?:\s*\(?pl[ée]n\S*?\)?(?:\s|$))?").expect("regex")
    });
    static JOINT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(\d{1,2})\s*\S{0,3}\s*et\s*(\d{1,2})\s*\S{0,3}\s*sous-sect\S*(?:\s+r[ée]unies)?(?:\s+cont\S*)?",
        )
        .expect("regex")
    });
    static SUB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(\d{1,2}|[il{|]\s?re)\s*\S{0,3}\s*(?:s(?:ous)?[.,]?\s*-?\s*s[eéo][ce][tl]\S*|sous-section\S*)(?:\s+cont\S*)?",
        )
        .expect("regex")
    });
    static UNREAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^[\d\W]{0,4}\s*(?:s(?:ous)?[.,]?\s*-?\s*s[eéo][ce][tl]\S*|section\S*|sect\b\.?)(?:\s+cont\S*)?")
            .expect("regex")
    });
    let ordinal = |n: &str| {
        let n: u32 = n.parse().unwrap_or(1);
        let n = if n > 10 { n / 10 } else { n };
        if n == 1 {
            "1re".to_string()
        } else {
            format!("{n}e")
        }
    };
    // The temporary section of the 1900s and the special sub-sections of the 1920s.
    static TEMPORARY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:\d{1,2}\s*\S{0,3}\s*)?(?:s(?:ous)?\.?\s*-?\s*)?s[eéo][ce][tl]\S*\s+(?:temp\S*(?:\s+(?:du\s+)?cont\S*)?|sp[ée][ce]\S*(?:\s+pl[ée]n\S*)?(?:,?\s+si[ée]geant\s+en\s+s[ée]ance\s+publique)?)")
            .expect("regex")
    });
    // What a formation carries after it: `Sect. Cont.`, `1re s.-sect. temp.`, `Sect. spéc.`.
    static QUALIFIER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:du\s+)?(?:cont(?:entieux)?|temp(?:oraire)?|sp[ée]c(?:iale)?|pl[ée]n(?:i[èe]re)?|publ(?:ique)?)\b")
            .expect("regex")
    });
    let formation = |m: regex::Match<'_>, f: Option<String>| Some((Bench::Formation(f), m.end()));
    if let Some(m) = TEMPORARY.find(s) {
        return formation(m, None);
    }
    if let Some(m) = CHAMBER.find(s) {
        return Some((Bench::Chamber, m.end()));
    }
    if let Some(m) = ASSEMBLY.find(s) {
        return formation(m, Some("Assemblée".into()));
    }
    if let Some(m) = SECTION.find(s) {
        return formation(m, Some("Section".into()));
    }
    if let Some(m) = PENSIONS.find(s) {
        return formation(
            m,
            Some("Commission spéciale de cassation des pensions".into()),
        );
    }
    if let Some(c) = JOINT.captures(s) {
        let f = format!(
            "Sous-sections {}/{} réunies",
            ordinal(&c[1]).trim_end_matches(['r', 'e']),
            ordinal(&c[2]).trim_end_matches(['r', 'e'])
        );
        return formation(c.get(0).expect("match"), Some(f));
    }
    if let Some(c) = SUB.captures(s) {
        let f = format!("{} sous-section", ordinal(&c[1]));
        return formation(c.get(0).expect("match"), Some(f));
    }
    UNREAD
        .find(s)
        .or_else(|| QUALIFIER.find(s))
        .and_then(|m| formation(m, None))
}

/// Before 1848 the Recueil sets old-style figures, which the OCR reads as letters: `48g4`, `3o`,
/// `i5`, `1S21`, `Io,544`. A word holding a digit and only such letters is read back as figures,
/// and the marks the OCR strews around a head's dashes, `-^-`, `\u{2014}:`, `- \u{2014}`, are dropped.
/// A year after a month and past the volume's next one takes back the 3 its 5 stands for, when that
/// brings it within the volume: `19 juillet 1853` in the volume of 1836.
fn old_era_text(text: &str, year: i16) -> String {
    static FIGURES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"\b[\doOilIgyî]*\d[\doOilIgyî]*\b|\b1S\d\d\b|\b(?P<day>[oilIgy]{{1,2}})(?P<month>\s*{MONTH})|\((?P<thousands>[oOilIî]{{1,2}})(?P<rest>[,.]\s?\d)"
        ))
        .expect("regex")
    });
    static DASH_NOISE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:-[\^r]-|\s\^\s|[\x{2014}\x{2013}]\s*(?:[:,;^■]+|r\b)|['*:,;^■]+\s*[\x{2014}\x{2013}]|-\s*[\x{2014}\x{2013}])")
            .expect("regex")
    });
    static DOUBLE_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s+\(").expect("regex"));
    let figures = |s: &str| {
        s.chars()
            .map(|ch| match ch {
                'o' | 'O' => '0',
                'i' | 'l' | 'I' | 'î' => '1',
                'g' => '9',
                'y' => '7',
                'S' => '8',
                ch => ch,
            })
            .collect::<String>()
    };
    let read = FIGURES.replace_all(text, |c: &regex::Captures<'_>| {
        match (c.name("day"), c.name("month"), c.name("thousands")) {
            (Some(d), Some(m), _) => figures(d.as_str()) + m.as_str(),
            (_, _, Some(k)) => format!("({}{}", figures(k.as_str()), &c["rest"]),
            _ => figures(&c[0]),
        }
    });
    static DATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"(?i)\b(?P<m>{MONTH}\s+)(?P<y>18\d\d)\b")).expect("regex")
    });
    let read = DOUBLE_OPEN.replace_all(&read, "(");
    let read = DASH_NOISE.replace_all(&read, "\u{2014}");
    DATED
        .replace_all(&read, |c: &regex::Captures<'_>| {
            let printed = &c["y"];
            let back = |at: &[usize]| {
                at.iter().all(|&i| printed.as_bytes()[i] == b'5').then(|| {
                    let mut y = printed.to_string();
                    for &i in at {
                        y.replace_range(i..=i, "3");
                    }
                    y
                })
            };
            let within = |y: &str| y.parse::<i16>().is_ok_and(|y| y <= year + 1);
            let read_back = if within(printed) {
                None
            } else {
                [&[2][..], &[3], &[2, 3]]
                    .into_iter()
                    .filter_map(back)
                    .find(|y| within(y))
            };
            format!("{}{}", &c["m"], read_back.as_deref().unwrap_or(printed))
        })
        .into_owned()
}

fn split_numbers(raw: &str) -> Vec<String> {
    static ONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("(?i){NUM}")).expect("regex"));
    ONE.find_iter(raw)
        .map(|m| {
            m.as_str()
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
        })
        .filter(|n| !n.is_empty())
        .collect()
}

fn month(written: &str) -> Option<i8> {
    let m = lj_fold::fold(written);
    [
        ("jan", 1),
        ("fe", 2),
        ("mar", 3),
        ("av", 4),
        ("mai", 5),
        ("juin", 6),
        ("juil", 7),
        ("ao", 8),
        ("se", 9),
        ("oc", 10),
        ("no", 11),
        ("de", 12),
    ]
    .iter()
    .find(|(prefix, _)| m.starts_with(prefix))
    .map(|(_, n)| *n)
}

/// `gallica/<ark>/f<view>/<first number>`, else the day and the head's rank on its view.
pub fn lebon_source_uid(ark: &str, d: &LebonDecision, rank_on_view: usize) -> String {
    match d.numbers.first() {
        Some(n) => format!("gallica/{ark}/f{}/{n}", d.view),
        None => format!("gallica/{ark}/f{}/{}-{rank_on_view}", d.view, &d.date[5..]),
    }
}

pub fn lebon_source_fields(ark: &str, d: &LebonDecision) -> Value {
    json!({
        "url_site": format!("https://gallica.bnf.fr/ark:/12148/{ark}/f{}.item", d.view),
        "ark": ark,
        "view": d.view,
        "court": d.court.jurisdiction_type(),
        "formation": d.formation,
        "decision_date": d.date,
        "numbers": d.numbers,
        "case_name": d.name,
        "recueil_page": d.page,
        "abstract": d.abstract_text,
        "publication": "A",
    })
}

pub(crate) fn source_uid_is_gallica(source_uid: &str) -> bool {
    source_uid.starts_with("gallica/")
}

/// A Recueil decision from the fields `rgd` and `gallica` both write.
pub(crate) fn recueil_decision(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let field = |key: &str| {
        source_fields
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let court = field("court").as_deref().and_then(LebonCourt::of);
    let numbers: Vec<String> = source_fields
        .get("numbers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Decision {
        source_uid: source_uid.to_string(),
        member_name: source_uid.to_string(),
        ecli: None,
        jurisdiction_source_code: None,
        chamber: None,
        nac: None,
        jurisdiction_name: court.map(|c| c.jurisdiction_name().to_string()),
        jurisdiction_type: court.map(|c| c.jurisdiction_type().to_string()),
        jurisdiction_location: None,
        numero_dossier: numbers.first().cloned(),
        numero_dossiers: (!numbers.is_empty()).then_some(numbers),
        numero_role: None,
        date_lecture: field("decision_date"),
        date_audience: None,
        date_mise_jour: None,
        formation: field("formation"),
        type_decision: field("type"),
        type_recours: None,
        solution: None,
        publication_codes: field("publication").into_iter().collect(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: full_text.to_string(),
        texte_integral_clean: full_text.to_string(),
        sections: Vec::new(),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(page: &str, running_head: &str, text: &str) -> LebonView {
        LebonView {
            page: Some(page.into()),
            running_head: running_head.into(),
            text: text.into(),
        }
    }

    #[test]
    fn pagination_maps_views_to_printed_pages() {
        let xml = "<livre><pages><page><numero>NP</numero><ordre>1</ordre></page>\
                   <page><numero>1</numero><ordre>8</ordre></page></pages></livre>";
        let pages = lebon_pagination(xml).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[&8], "1");
    }

    #[test]
    fn a_view_sets_its_running_head_apart_and_mends_a_cut_word() {
        let html = "<html><p>meta</p><hr><p>2 COURS D'EAU. \u{2014} 3 JANVIER 1936.</p>\
                    <p>une requête enregistrée</p><p>enregistrée le 3 mai ;</p>\
                    <p>T. 106. \u{2014} ANNÉE 1936. 7</p></html>";
        let pages = BTreeMap::from([(1, "2".to_string())]);
        let views = lebon_views(html, &pages);
        assert_eq!(views.len(), 2);
        assert_eq!(views[1].page.as_deref(), Some("2"));
        assert_eq!(
            views[1].running_head,
            "2 COURS D'EAU. \u{2014} 3 JANVIER 1936."
        );
        assert_eq!(views[1].text, "une requête enregistrée\nle 3 mai ;");
    }

    type Row = (LebonCourt, String, String, Option<String>, Option<String>);

    fn rows(views: &[LebonView], year: i16) -> Vec<Row> {
        lebon_decisions(views, year)
            .into_iter()
            .map(|d| (d.court, d.date, d.numbers.join(","), d.formation, d.name))
            .collect()
    }

    fn row(
        court: LebonCourt,
        date: &str,
        numbers: &str,
        formation: Option<&str>,
        name: &str,
    ) -> Row {
        (
            court,
            date.into(),
            numbers.into(),
            formation.map(String::from),
            Some(name.into()),
        )
    }

    #[test]
    fn heads_of_every_era_give_number_day_formation_and_name() {
        let (ce, tc) = (LebonCourt::Ce, LebonCourt::Tc);
        let v1848 = [view(
            "12",
            "",
            "SUMMARY ONE. (19,180. \u{2014} 3 janvier 1848. \u{2014} Tixier.) Au NOM DU PEUPLE FRANÇAIS, rejet.\n\
             M. Gomel, maître des requêtes, rapp. \u{2014} M. Hély d'Oissel, commiss. du roi.\n\
             NEXT SUMMARY.",
        )];
        let ds = lebon_decisions(&v1848, 1848);
        assert_eq!(
            rows(&v1848, 1848),
            [row(ce, "1848-01-03", "19180", None, "Tixier")]
        );
        assert!(ds[0].text.ends_with("commiss. du roi."));
        assert_eq!(
            (ds[0].abstract_text.as_str(), ds[0].page.as_deref()),
            ("SUMMARY ONE.", Some("12"))
        );

        let v1936 = [
            view("1", "", ""),
            view(
                "12",
                "",
                "TRAVAUX PUBLICS. \u{2014} INDEMNITÉ. (55,634.-9 janvier. Dame veuve Zenouda.-MM. Baudenet, rap.; Chante-Grellet, c. du g.) Vu LA REQUÊTE ;... (Rejet.)\n\
                 COMMUNES. \u{2014} POLICE. (6 nov. \u{2014} Section. \u{2014} 41.221. Sieur Arrighi. \u{2014} MM. Rain, rapp.; Latournerie, c. du g.). Vu LA REQUÊTE ;... (Rejet).\n\
                 (23 mars. \u{2014} 59 s.-sect. \u{2014} 52.288 bis. Elections de Grenoble. MM. Lavagne, rapp.). Vu ;... (Rejet).",
            ),
            view(
                "13",
                "DÉCISIONS DU TRIBUNAL DES CONFLITS. 1157",
                "(13 janv. \u{2014}821. Consorts Vyt. \u{2014} MM. J.-M. Roussel, rapp.). Vu l'arrêté ;... (Conflit confirmé).",
            ),
            view(
                "300",
                "DETTES DE L'ÉTAT. \u{2014} 28 JANVIER 1936.",
                "(28 janv. \u{2014} 510. Ville de Périgueux c. Lacoste. \u{2014} MM. de Rouville, rapp.). Vu l'arrêté, en date du 10 nov. 1935, par lequel le préfet du département de la Dordogne a élevé le conflit d'attributions ;... (Conflit confirmé).",
            ),
            view(
                "291",
                "CONFLITS. \u{2014} TRAVAUX PUBLICS. \u{2014} 3 AVRIL 1936. 291",
                "(3 avr. \u{2014} 487. Dame Larinier c. Syndicat du canal de Gignac. MM. Lardenois, rapp.). Vu l'arrêté ;... (Conflit confirmé).",
            ),
            view(
                "14",
                "CONTRIBUTIONS DIRECTES. \u{2014} 14 JANVIER 1936.",
                "(154.-14 janvier. Frères des Ecoles chrétiennes c. ville de Brignoles.-MM. Tardif, rap.) Le Tribunal des conflits, vu l'arrêté.",
            ),
        ];
        assert_eq!(
            rows(&v1936, 1936),
            [
                row(ce, "1936-01-09", "55634", None, "Dame veuve Zenouda"),
                row(ce, "1936-11-06", "41221", Some("Section"), "Sieur Arrighi"),
                row(
                    ce,
                    "1936-03-23",
                    "52288",
                    Some("5e sous-section"),
                    "Elections de Grenoble"
                ),
                row(tc, "1936-01-13", "00821", None, "Consorts Vyt"),
                row(
                    tc,
                    "1936-01-28",
                    "00510",
                    None,
                    "Ville de Périgueux c. Lacoste"
                ),
                row(
                    tc,
                    "1936-04-03",
                    "00487",
                    None,
                    "Dame Larinier c. Syndicat du canal de Gignac"
                ),
                row(
                    tc,
                    "1936-01-14",
                    "00154",
                    None,
                    "Frères des Ecoles chrétiennes c. ville de Brignoles"
                ),
            ]
        );
        let ds = lebon_decisions(&v1936, 1936);
        assert_eq!(ds[0].abstract_text, "TRAVAUX PUBLICS. \u{2014} INDEMNITÉ.");
        assert!(ds[0].text.ends_with("(Rejet.)"));

        let v1954 = [view(
            "40",
            "",
            "(24 février. \u{2014} 6 e Sous-Sect. \u{2014} 4-312, 4.360 et 14.185. Sieur Gouzy. \u{2014} MM. Méric, rapp.). Requêtes du sieur Gouzy ;... (Rejet).",
        )];
        assert_eq!(
            rows(&v1954, 1954),
            [row(
                ce,
                "1954-02-24",
                "4312,4360,14185",
                Some("6e sous-section"),
                "Sieur Gouzy"
            )]
        );
    }

    #[test]
    fn a_cour_des_comptes_chamber_a_spent_year_and_ocr_noise_are_read_or_refused() {
        let views = vec![view(
            "5",
            "",
            "(27 mars. \u{2014} 1'\" Ch. \u{2014} Sieur Gautier. \u{2014} MM. X, rap.) Vu ;... (Rejet).\n\
             (18,874. \u{2014} 17 juin 184Maigne.) Vu ;... (Rejet).\n\
             (16 janv. \u{2014} C. S. C. P. \u{2014} 1\" section. \u{2014} 40.000. Sieur Krée. MM. Maisonobe, rapp.) Vu.\n\
             (29 janvier. \u{2014} Assemblée. 19.718. Caisse primaire. \u{2014} MM. G\u{e9}ny, rapp.) Vu.\n\
             (3 janv. \u{2014} SectioD. \u{2014} 35.146. Sieur Roussel. \u{2014} MM. Toutée, rapp.) Vu.\n\
             (9 janv. \u{2014} S9.667. El. de Chançay. (MM. Bazin, rapp.) Vu.\n\
             (52,111.-4 janvier. Pérusset, -MM. Roze, rap.; Braun, c. dug.) Vu.\n\
             (52,112.-4 janvier. Amenc-UH. Tbirria, rap.; Aucoc, c. du g.) Vu.\n\
             (52,113.-4 janvier. Compagnie de Paris à OrléansMM. Ravarin, rap.) Vu.\n\
             (52,114.-4 janvier. MH. Thirria, rap.; de Belbeuf, c. du g.) Vu.\n\
             (Il févr. \u{2014} 59.275. Commune de Saint-Marc. \u{2014} MM. Varagnac, rapp.) Vu.\n\
             (10 mars. \u{2014} 54.224: Boudenès-Garcin. \u{2014} MM. Jagerschmidt, rapp.) Vu.\n\
             (4 janv. \u{2014} Sect. \u{2014} 98.991. Ville'de Rocroi. \u{2014} MM. Lévy, rapp.; Dayras, c. adj. du g.). Vu.\n\
             (4 janv. \u{2014} ire s,-sect. \u{2014} 14,752. Société des brasseries. \u{2014} MM. de Tinguy, rapp.). Vu.\n\
             (4 janv. \u{2014} l re s.-sect. Cont. \u{2014} 16,932. El. de Coux (Ardèche). . MM. Leger, ragp.) Vu.\n\
             (6 janv, \u{2014}''85.003..Dame veuve Bernard. \u{2014} MM. Ettori, rapp.). Vu.\n\
             (15 janv. -^78.881: Sieurs Givord et autres: \u{2014} MM. Delfau,rapp.). Vu.\n\
             (7 janv. \u{2014} 2e s.-séel. spée. \u{2014}91:097. Elections de Saint-Laurent. \u{2014} MM. Puget, rapp.). Vu.\n\
             (10 juillet. \u{2014} 7 e et 8 e Sous-Sect. r\u{e9}unies \u{2014} 93.575. Sieur Marais (1). \u{2014} MM. P, rapp.) Vu.\n\
             (174.-5,novembre 1848; Bouffier c. pr\u{e9}fet.-MM. T, rap.) Vu.\n\
             (52,115.-4 janvier. Chovin, c. MM. de Montluc, préfet.-MM. Barbier, rap.) Vu.",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1848)
            .into_iter()
            .map(|d| (d.date, d.numbers.join(","), d.formation, d.name))
            .collect();
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            got,
            [
                ("1848-06-17".into(), "18874".into(), None, s("Maigne")),
                (
                    "1848-01-16".into(),
                    "40000".into(),
                    s("Commission spéciale de cassation des pensions"),
                    s("Sieur Krée")
                ),
                (
                    "1848-01-29".into(),
                    "19718".into(),
                    s("Assemblée"),
                    s("Caisse primaire")
                ),
                (
                    "1848-01-03".into(),
                    "35146".into(),
                    s("Section"),
                    s("Sieur Roussel")
                ),
                (
                    "1848-01-09".into(),
                    "89667".into(),
                    None,
                    s("El. de Chançay")
                ),
                ("1848-01-04".into(), "52111".into(), None, s("Pérusset")),
                ("1848-01-04".into(), "52112".into(), None, s("Amenc")),
                (
                    "1848-01-04".into(),
                    "52113".into(),
                    None,
                    s("Compagnie de Paris à Orléans")
                ),
                ("1848-01-04".into(), "52114".into(), None, None),
                (
                    "1848-02-11".into(),
                    "59275".into(),
                    None,
                    s("Commune de Saint-Marc")
                ),
                (
                    "1848-03-10".into(),
                    "54224".into(),
                    None,
                    s("Boudenès-Garcin")
                ),
                (
                    "1848-01-04".into(),
                    "98991".into(),
                    s("Section"),
                    s("Ville'de Rocroi")
                ),
                (
                    "1848-01-04".into(),
                    "14752".into(),
                    s("1re sous-section"),
                    s("Société des brasseries")
                ),
                (
                    "1848-01-04".into(),
                    "16932".into(),
                    s("1re sous-section"),
                    s("El. de Coux (Ardèche)")
                ),
                (
                    "1848-01-06".into(),
                    "85003".into(),
                    None,
                    s("Dame veuve Bernard")
                ),
                (
                    "1848-01-15".into(),
                    "78881".into(),
                    None,
                    s("Sieurs Givord et autres")
                ),
                (
                    "1848-01-07".into(),
                    "91097".into(),
                    None,
                    s("Elections de Saint-Laurent")
                ),
                (
                    "1848-07-10".into(),
                    "93575".into(),
                    s("Sous-sections 7/8 réunies"),
                    s("Sieur Marais")
                ),
                (
                    "1848-11-05".into(),
                    "".into(),
                    None,
                    s("Bouffier c. préfet")
                ),
                (
                    "1848-01-04".into(),
                    "52115".into(),
                    None,
                    s("Chovin, c. MM. de Montluc, préfet")
                ),
            ]
        );
    }

    #[test]
    fn a_qualified_or_damaged_formation_and_a_fragment_are_no_name() {
        let views = vec![view(
            "5",
            "",
            "(13 févr.\u{2014} Sect. Cont. \u{2014} 24,617. El. de Cayenne (Guyane).- MM. de Tinguy du Pouët, rapp.) Vu.\n\
             (11 janv. \u{2014} lre s.-sect. temp. \u{2014} 20,519 et 20,520. Ville de Lyon c. Sieur Mourdon. \u{2014} MM. Basset, rapp.) Vu.\n\
             (17 févr. -- Sect.spéc, \u{2014} 90.071, Elections du canton de Groisilles. \u{2014} MM.Hua, rapp.) Vu.\n\
             (7 janv.-Sect. temp. 2° s.-sect. \u{2014} 97,826. Compagnie de Lyon. -MM. Delesseux, rapp.) Vu.\n\
             (3 juill. -^ 8e s.-sect. \u{2014} Sieur X... \u{2014} MM. Ripert, rapp.) Vu.\n\
             (25,495. \u{2014} 18 mai. \u{2014} AU. \u{2014} M. Lemarié, rapp.) Vu.\n\
             (51,540.-9 mai. Sous.-MM. Roussigné, rap.; Ch. Robert, c. du g.) Vu.\n\
             (4 mars. \u{2014} Sous-seet. spéc. \u{2014} Cont. \u{2014} M. Basset, rapp.) Vu.",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1848)
            .into_iter()
            .map(|d| (d.date, d.numbers.join(","), d.formation, d.name))
            .collect();
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            got,
            [
                (
                    "1848-02-13".into(),
                    "24617".into(),
                    s("Section"),
                    s("El. de Cayenne (Guyane)")
                ),
                (
                    "1848-01-11".into(),
                    "20519,20520".into(),
                    s("1re sous-section"),
                    s("Ville de Lyon c. Sieur Mourdon")
                ),
                (
                    "1848-02-17".into(),
                    "90071".into(),
                    s("Section"),
                    s("Elections du canton de Groisilles")
                ),
                (
                    "1848-01-07".into(),
                    "97826".into(),
                    s("2e sous-section"),
                    s("Compagnie de Lyon")
                ),
                ("1848-07-03".into(), "".into(), None, s("Sieur X")),
                ("1848-05-18".into(), "25495".into(), None, None),
                ("1848-05-09".into(), "51540".into(), None, s("Sous")),
                ("1848-03-04".into(), "".into(), None, None),
            ]
        );
    }

    #[test]
    fn an_accent_the_ocr_misread_names_a_party_under_the_rule_its_plain_letters_do() {
        let names = [
            "cont",
            "lr s sect spec",
            "e et 8 e s sect reunies",
            "l sous sect spec",
            "mi",
            "Seçt. spéç",
            "du Cônt",
            "e sôus-seel",
            "sous",
            "tery",
            "el de cayenne guyane",
        ];
        assert_eq!(
            names.map(lebon_names_a_party),
            [false, false, false, false, false, false, false, false, true, true, true]
        );
    }

    #[test]
    fn an_initialism_an_election_and_a_name_opening_on_spec_name_a_party_but_a_glued_spec_or_the_pensions_commission_does_not(
    ) {
        let names = [
            "Specque",
            "Spechhalm",
            "S. N. C. F",
            "El. de Fa",
            "El. d'Ax",
        ];
        let no_names = [
            "lr» s-sect. spéchle",
            "Sect. spéc. Cont",
            "C. S. G. P",
            "Ç.S.C.P",
            "El. de la Ta&Ze",
            "El. de Lo?my",
            "El. de I",
            "Gy",
        ];
        assert!(names.into_iter().all(lebon_names_a_party));
        assert!(!no_names.into_iter().any(lebon_names_a_party));
    }

    #[test]
    fn a_head_of_short_words_names_the_party_the_text_calls_by_them_and_an_ocr_fragment_no_one() {
        let named = |year: i16, head: &str| {
            let views = vec![view("1", "", &format!("{head} (Rejet).\n"))];
            lebon_decisions(&views, year)
                .into_iter()
                .map(|d| d.name)
                .collect::<Vec<_>>()
        };
        let s = |n: &str| vec![Some(n.to_string())];
        assert_eq!(
            named(1854, "(25,167. \u{2014} 9 mars. \u{2014} Gy. \u{2014} M. Marbeau, rapp. \u{2014} M. deForcade, c. du g.) Le sieur Gy est propri\u{e9}taire, dans la commune de Joinville."),
            s("Gy")
        );
        assert_eq!(
            named(1854, "(25,797.-51 mai.\u{2014}Le Do. \u{2014}M. Lcmari\u{e9}, rapp.\u{2014} M. du Martroy, c.dug.) Vu la requ\u{ea}te du sieur Le Do, enregistr\u{e9}e au secr\u{e9}tariat."),
            s("Le Do")
        );
        assert_eq!(
            named(1851, "(20,823. \u{2014} 4 janvier 1851.\u{2014} Or th.) Le sieur Henri Orth, adjudicataire de la fourniture des mat\u{e9}riaux."),
            s("Orth")
        );
        assert_eq!(
            named(1919, "(5 nov. \u{2014} 49.631. 49.632. Specque. \u{2014} MM. Porche, rapp.; Riperl, c. du g.). Vu la requ\u{ea}te pr\u{e9}sent\u{e9}e pour le sieur Specque, entrepreneur de peinture."),
            s("Specque")
        );
        assert_eq!(
            named(1942, "(15 juin. \u{2014} 8e s.-sect. \u{2014} 65.145. S. N. C. F. MM. Mottin, rapp.; Letourneur, c. du g.). VU LA REQUETE pr\u{e9}sent\u{e9}e par la Soci\u{e9}t\u{e9} nationale des Chemins de fer fran\u{e7}ais."),
            s("S. N. C. F")
        );
        assert_eq!(
            named(1889, "(71,684.-8 juin. El. de Fa.-MM. Roume, rap.; Le Vavasseur de Pr\u{e9}court, c. du g.) (Recours des sieurs Moulis et autres ; Aude ; \u{e9}lections du 6 mai 1888)."),
            s("El. de Fa")
        );
        for (year, head) in [
            (1883, "(58,132.-5 janvier. Mi-MM. Simon, rap.; Le Vavasseur de Pr\u{e9}court, c. du g.) (Recours du sieur Asti\u{e9} contre un arr\u{ea}t\u{e9} du 23 d\u{e9}c. 1880)."),
            (1894, "(71,952.-15 juin. Go)'Ce'.-MM. Wurtz, rap.; Jagerschmidt, c. du g.) Vu LA REQU\u{ca}TE pour le sieur Gorce, entrepreneur de travaux publics."),
            (1865, "(35,338.-9 f\u{e9}vrier. Or\u{ab}.-MM. Le Roy, rap.; L'H\u{f4}pital, c. du g.) Vu LA REQU\u{ca}TE pour le sieur Cri\u{e9}, tendant \u{e0} ce qu'il nous plaise."),
            (1872, "(44,746.-26 f\u{e9}vrier. El. de la Ta&Ze.-MM. Marguerie, rap.; David, c. du g.) Vu LA REQU\u{ca}TE pr\u{e9}sent\u{e9}e par le sieur Bois."),
        ] {
            assert_eq!(named(year, head), vec![None], "{head}");
        }
    }

    #[test]
    fn the_old_style_figures_of_the_1820s_are_read_back_from_the_letters_the_ocr_gives() {
        let views = vec![view(
            "41",
            "",
            "COMMUNES. \u{2014} AUTORISATION DE PLAIDER.\n\
             (48g4. \u{2014} i5 juin 1821. \u{2014} La ville de Metz. )\n\
             LOUIS, etc. \u{2014} Vu la requ\u{ea}te du 28 d\u{e9}cemb. 182o ; Art. i.er L'arr\u{ea}t\u{e9} est annul\u{e9}.\n\
             M. Villemain, m. des req., rap. \u{2014} M.e Marie, avocat.\n\
             COMPTABLE. \u{2014} R\u{c9}CLAMATIONS.\n\
             (5oo5. \u{2014} 3o mai 1821. \u{2014} Alix c. le Ministre de la guerre. ) Vu ;... (Rejet).\n\
             (4727.\u{2014}: 5o mai 1S21.\u{2014} Le baron de Gschray.) Vu ;... (Rejet).\n\
             (5757. \u{2014} 22 janvier 1825. \u{2014} Peytavin c. Peytavin.) Vu ;... (Rejet).\n\
             (6564. \u{2014} ig janvier 1823. -r- De Corneille.) Vu ;... (Rejet).",
        )];
        let ds = lebon_decisions(&views, 1822);
        let got: Vec<_> = ds
            .iter()
            .map(|d| (d.date.as_str(), d.numbers.join(","), d.name.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("1821-06-15", "4894".to_string(), Some("La ville de Metz")),
                (
                    "1821-05-30",
                    "5005".to_string(),
                    Some("Alix c. le Ministre de la guerre")
                ),
                (
                    "1821-05-30",
                    "4727".to_string(),
                    Some("Le baron de Gschray")
                ),
                (
                    "1823-01-22",
                    "5757".to_string(),
                    Some("Peytavin c. Peytavin")
                ),
                ("1823-01-19", "6564".to_string(), Some("De Corneille")),
            ]
        );
        assert!(ds[0].text.contains("1820"));
        assert_eq!(
            ds[1].abstract_text,
            "COMPTABLE. \u{2014} R\u{c9}CLAMATIONS."
        );
    }

    #[test]
    fn a_head_of_the_1830s_reads_through_lettered_thousands_a_doubled_paren_a_hyphen_and_a_line_break(
    ) {
        let views = vec![view(
            "88",
            "",
            "PENSIONS. \u{2014} D\u{c9}LAI. \u{2014} R\u{e9}s. n\u{e9}g. (2)\n\
             (10,474- \u{2014} 24 janvier 1834. \u{2014} Frantz.) Vu ;... (Rejet).\n\
             FORETS. \u{2014} Rés. aff. (Io,544. - 9 mai 1834. \u{2014} Lafond.) Vu ;... (Rejet).\n\
             M\u{c9}DECINS. \u{2014} Rés. aff. (1) ( (10,948.\u{2014}3 janvier 1834.-Fouquet.) Vu ;... (Rejet).\n\
             GARDE NATIONALE. (IO,838.\u{2014} 25 juillet 1834. - de Vaulchier c. le\nministre.) Vu ;... (Rejet).",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1834)
            .into_iter()
            .map(|d| (d.date, d.numbers.join(","), d.name))
            .collect();
        assert_eq!(
            got,
            [
                ("1834-01-24", "10474", "Frantz"),
                ("1834-05-09", "10544", "Lafond"),
                ("1834-01-03", "10948", "Fouquet"),
                ("1834-07-25", "10838", "de Vaulchier c. le ministre"),
            ]
            .map(|(d, n, name)| (d.to_string(), n.to_string(), Some(name.to_string())))
        );
    }

    #[test]
    fn a_day_read_with_a_5_for_its_3_and_dockets_joined_by_a_dash_still_open_a_head() {
        let views = vec![view(
            "209",
            "CONTRIBUTIONS DIRECTES. \u{2014} 31 MARS 1849.",
            "Rés. nég.\n(191. \u{2014} 51 mars 1849. \u{2014} Roland.)\nAU NOM DU PEUPLE FRANÇAIS, Vu ;... (Rejet).\n\
             Rés. aff.\n(20,427\u{2014}20,487. \u{2014} 21 juillet 1849. \u{2014} Thibaut.)\nAU NOM DU PEUPLE FRANÇAIS, Vu ;... (Rejet).\n\
             Rés. aff.\n(20,255. \u{2014} 20,454. \u{2014} 5 février 1849. \u{2014} De la Barthe et consorts.)\nAU NOM DU PEUPLE FRANÇAIS, Vu ;... (Rejet).",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1849)
            .into_iter()
            .map(|d| (d.date, d.numbers.join(","), d.name))
            .collect();
        assert_eq!(
            got,
            [
                ("1849-03-31", "", "Roland"),
                ("1849-07-21", "20427,20487", "Thibaut"),
                ("1849-02-05", "20255,20454", "De la Barthe et consorts"),
            ]
            .map(|(d, n, name)| (d.to_string(), n.to_string(), Some(name.to_string())))
        );
    }

    #[test]
    fn a_public_or_plenary_sitting_is_read_as_the_formation_not_as_the_parties() {
        let views = vec![view(
            "595",
            "COMMUNES. \u{2014} 17 JUIN 1932.",
            "POLICE RURALE. (17juin. \u{2014} Ass. publ. \u{2014} 12.045. Ville de Castelnaudary. MM. Laroque, rapp.) Vu ;... (Annulation).\n\
             ÉLECTIONS. (13 févr. \u{2014} Assemblée publique. \u{2014} 10.714. Sieur Lancre. . MM. Sauvel, rapp.) Vu ;... (Rejet).\n\
             PENSIONS. (22 mars. \u{2014} C. S. C. P. (plénière). \u{2014}3.340. Sieur Griveaud. MM. Elise, rapp.) Vu ;... (Rejet).\n\
             IMPÔTS. (7 juill. \u{2014} Sect. spéc. plén. \u{2014} 89.261. Ministre des Finances c. Dame Bergerot. \u{2014} MM. Le Gouix, rapp.) Vu ;... (Rejet).",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1932)
            .into_iter()
            .map(|d| (d.date, d.numbers.join(","), d.formation, d.name))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "1932-06-17",
                    "12045",
                    Some("Assemblée"),
                    "Ville de Castelnaudary"
                ),
                ("1932-02-13", "10714", Some("Assemblée"), "Sieur Lancre"),
                (
                    "1932-03-22",
                    "3340",
                    Some("Commission spéciale de cassation des pensions"),
                    "Sieur Griveaud"
                ),
                (
                    "1932-07-07",
                    "89261",
                    None,
                    "Ministre des Finances c. Dame Bergerot"
                ),
            ]
            .map(|(d, n, f, name)| (
                d.to_string(),
                n.to_string(),
                f.map(str::to_string),
                Some(name.to_string())
            ))
        );
    }

    #[test]
    fn a_decree_without_a_bracketed_dispositive_ends_where_the_next_abstract_opens() {
        let views = vec![view(
            "783",
            "",
            "(23,147. \u{2014} 12 août 1854. \u{2014} Pierron. \u{2014} M. Robert, rapp.) Vu les requêtes ; Art. 1er. La requête est rejetée.\n\
             TRAVAUX PUBLICS. \u{2014} FORCE MAJEURE. \u{2014} INDEMNITÉ. Décisions sur diverses contestations.\n\
             (23,200. \u{2014} 19 août 1854. \u{2014} Durand. \u{2014} M. X, rapp.) Vu ; Art. 1er. Rejet.\n\
             5e ESP. (23,201. \u{2014} 19 août 1854. \u{2014} Martin.) Vu ;... (Rejet).\n\
             CONTRIB. DIR. (PAT.). \u{2014} COIFFEUR, 6e CLASSE.\n\
             (23,202. \u{2014} 26 août 1854. \u{2014} Sabatier.) Vu ; AU NOM DU PEUPLE FRANÇAIS. \u{2014} Le Conseil ; a commis un excès de pouvoir (Annulation).\n\
             CONTRIBUTIONS DIRECTES ET TAXES ASSIMILÉES.\n\
             (Recours) (23,203. \u{2014} 26 août 1854. \u{2014} Drouin.) Vu.\n\
             M. Thil, auditeur, rapp.\n\
             VOIRIE (Petite). \u{2014} Procédure.\n\
             (167. \u{2014} 26 août 1854. \u{2014} Afchain Huart.) Vu.",
        )];
        let ds = lebon_decisions(&views, 1854);
        assert_eq!(ds.len(), 6);
        assert!(ds[2].text.ends_with("(Rejet)."));
        assert_eq!(
            ds[3].abstract_text,
            "CONTRIB. DIR. (PAT.). \u{2014} COIFFEUR, 6e CLASSE."
        );
        assert!(ds[3].text.ends_with("(Annulation)."));
        assert!(ds[4].abstract_text.starts_with("CONTRIBUTIONS DIRECTES"));
        assert!(ds[4].text.ends_with("M. Thil, auditeur, rapp."));
        assert_eq!(ds[5].abstract_text, "VOIRIE (Petite). \u{2014} Procédure.");
        assert!(ds[0].text.ends_with("La requête est rejetée."));
        assert_eq!(
            ds[1].abstract_text,
            "TRAVAUX PUBLICS. \u{2014} FORCE MAJEURE. \u{2014} INDEMNITÉ. Décisions sur diverses contestations."
        );
        assert!(ds[1].text.ends_with("Art. 1er. Rejet."));
        assert_eq!(ds[2].abstract_text, "");
    }

    #[test]
    fn a_head_whose_bracket_the_ocr_lost_ends_with_its_line() {
        let views = vec![view(
            "906",
            "TRIBUNAL DES CONFLITS. \u{2014} CONFLITS. \u{2014} 28 NOVEMBRE 1885.",
            "(382.-28 novembre. John Rose c. l'Etat.-MM. Petit, rap.; Meyer, av.. '\n\
             Vu L'ARRÊTÉ ;... (Conflit confirmé).\n\
             (377.-ler août. Lalanne.-MM. Chauffour, rap.) Vu.",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1885)
            .into_iter()
            .map(|d| (d.court, d.date, d.numbers.join(","), d.name))
            .collect();
        assert_eq!(
            got,
            [
                (
                    LebonCourt::Tc,
                    "1885-11-28".to_string(),
                    "00382".to_string(),
                    Some("John Rose c. l'Etat".to_string())
                ),
                (
                    LebonCourt::Tc,
                    "1885-08-01".to_string(),
                    "00377".to_string(),
                    Some("Lalanne".to_string())
                ),
            ]
        );
    }

    #[test]
    fn a_year_past_its_volume_takes_back_the_3_its_old_style_figure_was_read_as_a_5() {
        let views = vec![view(
            "26",
            "",
            "PENSIONS. \u{2014} MILITAIRES.\n\
             (11,550. \u{2014} 8 janvier 1856. \u{2014} Barjon c. le ministre de la guerre.)\n\
             LOUIS-PHILIPPE, etc., Vu l'article 55 de la loi du 11 avril 1851 ; Vu notre ordonnance du 19 juillet 1853 ; \
             Vu les lettres des 9, 29 et 30 d\u{e9}cembre 1854 et du 2 mars 1855, la loi du 1er mai 1845 \
             et le d\u{e9}cret du 22 janvier 1806 ; Art. 1er. La requ\u{ea}te est rejet\u{e9}e.",
        )];
        let ds = lebon_decisions(&views, 1836);
        assert_eq!(ds[0].date, "1836-01-08");
        assert!(ds[0].text.contains(
            "loi du 11 avril 1831 ; Vu notre ordonnance du 19 juillet 1833 ; \
             Vu les lettres des 9, 29 et 30 d\u{e9}cembre 1834 et du 2 mars 1835, la loi du 1er mai 1845 \
             et le d\u{e9}cret du 22 janvier 1806"
        ));
        let early = vec![view(
            "41",
            "",
            "COMPTABLE.\n(1855. \u{2014} 22 janvier 1825. \u{2014} Peytavin c. Peytavin.) Vu la requ\u{ea}te du 2 mars 1825 ;... (Rejet).",
        )];
        let ds = lebon_decisions(&early, 1822);
        assert_eq!(
            (ds[0].date.as_str(), ds[0].numbers.join(",")),
            ("1823-01-22", "1855".to_string())
        );
        assert!(ds[0].text.contains("du 2 mars 1823"));
    }

    #[test]
    fn a_dated_bracket_inside_the_text_is_no_head() {
        let views = vec![view(
            "3",
            "",
            "pour la période (1er janv. 1930 au 31 déc. 1932) le sieur X",
        )];
        assert!(lebon_decisions(&views, 1936).is_empty());
    }

    #[test]
    fn a_tribunal_des_conflits_serial_is_read_past_a_lost_dot_or_a_conflit_mark() {
        let views = [view(
            "200",
            "CONFLITS. \u{2014} TRAVAUX PUBLICS. \u{2014} 16 MAI 1903.",
            "(342 -13 janvier. Soeurs de la Charité c. ville de Para. .MM. Verger, rap.) Vu L'ARRÊTÉ, en date du 21 oct. 1902, par lequel le préfet a élevé le conflit ;... (Conflit confirmé).\n\
             (16 mai. \u{2014} Conflit 505. Dame veuve Pancrazi c. département de la Corse. MM. Denis, rapp.). Vu l'arrêté ;... (Conflit confirmé).\n\
             (5 juin. \u{2014} 2 e s.-sect. temp. Cont. \u{2014} 19, 679. El. de Montpezat. \u{2014} MM. Tirard, rapp.). (Requête du sieur Rousset) ;... (Rejet).\n\
             (9 mars. \u{2014} 1\" s.-sect. spéc, siégeant en séance publique. \u{2014} 72.873. Société artistique. MM. Sauvel, rapp.). (Requête) ;... (Rejet).",
        )];
        let got: Vec<_> = lebon_decisions(&views, 1903)
            .into_iter()
            .map(|d| {
                (
                    d.court,
                    d.numbers.join(","),
                    d.formation,
                    d.name.unwrap_or_default(),
                )
            })
            .collect();
        let (ce, tc) = (LebonCourt::Ce, LebonCourt::Tc);
        assert_eq!(
            got,
            [
                (
                    tc,
                    "00342".into(),
                    None,
                    "Soeurs de la Charité c. ville de Para".into()
                ),
                (
                    tc,
                    "00505".into(),
                    None,
                    "Dame veuve Pancrazi c. département de la Corse".into()
                ),
                (ce, "19679".into(), None, "El. de Montpezat".into()),
                (ce, "72873".into(), None, "Société artistique".into()),
            ]
        );
    }

    #[test]
    fn the_first_tribunal_des_conflits_is_read_from_its_page_head_and_numbered_by_its_serial() {
        let views = [
            view(
                "7",
                "CONTRIBUTIONS DIRECTES. \u{2014} 5 JANVIER 1850. \u{2014} CONSEIL D'ÉTAT. 7",
                "(238. \u{2014} 5 janvier 1850. \u{2014} Lecoupeur.) Au NOM DU PEUPLE FRANÇAIS, \u{2014} Le Conseil d'Etat ;... (Rejet).",
            ),
            view(
                "321",
                "TRAVAUX PUBLICS. \u{2014} 29 MARS 1850. \u{2014} TRIB. DES CONFLITS. 321",
                "(14. \u{2014} 29 mars 1850. \u{2014} Séjourné c. la ville de Marseille.) Le sieur Séjourné est propriétaire ;... (Rejet).",
            ),
            view(
                "331",
                "TRAVAUX PUBLICS. \u{2014} 5 AVRIL 1850.",
                "(36.\u{2014}6 mai 1850. \u{2014} Gariel.) Le 29 décembre 1849, conflit motivé comme il suit ;... (Rejet).",
            ),
            view(
                "330",
                "TRAVAUX PUBLICS. \u{2014} 5 AVRIL 1850.",
                "(29. \u{2014} 5 avril 1850. \u{2014} Pradier.) Le sieur Pradier a fait assigner. Au NOM DU PEUPLE FRANÇAIS, \u{2014} Le Tribunal des conflits, \u{2014} Vu ;... (Rejet).",
            ),
        ];
        let got: Vec<_> = lebon_decisions(&views, 1850)
            .into_iter()
            .map(|d| (d.court, d.numbers.join(",")))
            .collect();
        assert_eq!(
            got,
            [
                (LebonCourt::Ce, String::new()),
                (LebonCourt::Tc, "00014".to_string()),
                (LebonCourt::Tc, "00036".to_string()),
                (LebonCourt::Tc, "00029".to_string()),
            ]
        );
    }

    #[test]
    fn a_five_digit_number_under_a_tribunal_des_conflits_page_head_is_the_conseil_d_etat_s() {
        let views = [view(
            "508",
            "TRIBUNAL DES CONFLITS.",
            "(139.-15 mars. Renaud c. ville de Lons-le-Saunier.-MM. de Lavenay, rap.) Vu l'arrêté ;... (Conflit confirmé).\n\
             (51,959.-20 juin. Nérard c. Trayvou.-MM. Le Vavasseur de Précourt, rap.) Vu LA requête... tendant à ce qu'il plaise au Conseil ;... (Rejet).",
        )];
        let courts: Vec<_> = lebon_decisions(&views, 1879)
            .iter()
            .map(|d| (d.court, d.numbers.clone()))
            .collect();
        assert_eq!(
            courts,
            [
                (LebonCourt::Tc, vec!["00139".to_string()]),
                (LebonCourt::Ce, vec!["51959".to_string()]),
            ]
        );
    }
}
