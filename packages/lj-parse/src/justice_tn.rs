//! Tunisia's codes as justice.gov.tn serves them: the French cut from its PDF's text layer, the
//! Arabic from the OCR's markdown, each Arabic article given to the French one of its number.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// How a code's two editions are cut.
pub struct JusticeTnCut {
    /// The line past which the code's heading is searched, the promulgating act's first article
    /// unless set.
    pub after: Option<&'static str>,
    pub start_at: &'static str,
    /// Blocks of the printed text no article holds, each met once.
    pub drop: &'static [&'static str],
    pub ar_title: &'static str,
    /// The numbers whose Arabic articles are other articles than the French ones.
    pub ar_apart: Option<(u64, u64)>,
    pub ar_withhold: &'static [&'static str],
}

pub struct JusticeTnArticle {
    pub num: String,
    pub texte: String,
    /// Empty when the article carries none.
    pub nota: String,
    pub arabic: Option<String>,
}

pub struct JusticeTnCode {
    pub articles: Vec<JusticeTnArticle>,
    /// The day the Arabic edition says it was revised, `9 mars 2017`.
    pub ar_revised: Option<String>,
    /// French articles no Arabic article has the number of.
    pub lacking: Vec<String>,
    /// French articles whose Arabic is withheld.
    pub withheld: Vec<String>,
    /// Arabic articles no French article has the number of.
    pub alone: Vec<String>,
}

const NUM: &str = r"(?:premier|Premier|1er|\d+(?:\s*-\s*\d+)?)(?:\s*[-\x{2013}]?\s*(?:bis|ter|quater|quarter|quinquies|quinter|sexies|septies|octies|nonies|decies|undecies|duodecies))?";
const ANN: &str = r"\((?:[^()]|\([^()]*\))*\)";
const DASH: &str = r"[-\x{2013}\x{2014}]";
const AFTER: &str = r"^Article premier";
/// A footnote's rule, its notes printed below it.
const RULE: &str = "__________";
const AR_SUF: [(&str, &str); 9] = [
    ("مكرر", "bis"),
    ("ثالثا", "ter"),
    ("رابعا", "quater"),
    ("خامسا", "quinquies"),
    ("سادسا", "sexies"),
    ("سابعا", "septies"),
    ("ثامنا", "octies"),
    ("تاسعا", "nonies"),
    ("عاشرا", "decies"),
];
const AR_NUM: &str = r"(?:الأول|الاول|\d+(?:\s*-\s*\d+)?)(?:\s*\(?\s*(?:مكرر|ثالثا|رابعا|خامسا|سادسا|سابعا|ثامنا|تاسعا|عاشرا)\x{064B}?\s*\)?)?";
const AR_ENDS: &str = "(?:الملاحق|ملاحق|الملحق|الفهرس|فهرس|المحتوى|النصوص التطبيقية)";
const AR_CLAUSE_END: [char; 7] = ['.', ':', ';', '؛', '!', '?', '|'];
const AR_MONTHS: [(&str, &str); 12] = [
    ("جانفي", "janvier"),
    ("فيفري", "février"),
    ("مارس", "mars"),
    ("أفريل", "avril"),
    ("ماي", "mai"),
    ("جوان", "juin"),
    ("جويلية", "juillet"),
    ("أوت", "août"),
    ("سبتمبر", "septembre"),
    ("أكتوبر", "octobre"),
    ("نوفمبر", "novembre"),
    ("ديسمبر", "décembre"),
];

fn re(parts: &[&str]) -> Regex {
    Regex::new(&parts.concat()).unwrap()
}

static ANNOTATION: LazyLock<Regex> = LazyLock::new(|| re(&[ANN]));
static SPACED: LazyLock<Regex> = LazyLock::new(|| re(&[r"^(?:\S )*\S$"]));
static EDGE_BLANKS: LazyLock<Regex> = LazyLock::new(|| re(&[r"(?m)^[ \t]+|[ \t]+$"]));
static END: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?m)^(?:TABLE DES? MATI|Sujets?\s*$|Pages?\s*$|ANNEXES?\s*:?\s*$|Annexes?\s*:?\s*$|Textes d'application\s*$)",
    ])
});
// `$` stands for a lookahead on a line break: every text a header is searched in ends on one.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?m)^(?:Article|ARTICLE|Art\.?)\s*(?P<num>",
        NUM,
        r")\s*(?:\(\s*nouveau\s*\)\s*)?(?P<ann>(?:",
        ANN,
        r"\s*)*)(?:[.:]?\s*",
        DASH,
        r"+|[.:]|$)[ \t]*",
    ])
});
static GROUP: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?m)^Articles\s+(?P<nums>(?:",
        NUM,
        r")(?:\s*(?:,|et|à|-)\s*(?:",
        NUM,
        r"))+)\s*\.?\s*",
        DASH,
        r"?\s*(?P<ann>",
        ANN,
        r")[ .\t]*",
        DASH,
        r"*[ \t]*$",
    ])
});
static FOOTNOTE_CALL: LazyLock<Regex> = LazyLock::new(|| re(&[r"^\(\s*[0-9*]+\s*\)$"]));
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"^(?:LIVRE|Livre|TITRE|Titre|CHAPITRE|Chapitre|SECTION|Section|Sous-section|SOUS-SECTION|PARAGRAPHE|Paragraphe|DISPOSITIONS?\b|PARTIE)\b",
    ])
});
static PAGE: LazyLock<Regex> = LazyLock::new(|| re(&[r"^\s*\d{1,4}\s*$"]));
static NOTE: LazyLock<Regex> = LazyLock::new(|| re(&[r"^\(\s*[0-9*]{1,3}\s*\)\s*\S"]));
/// A footnote's call, dropped where it follows text.
static CALL: LazyLock<Regex> =
    LazyLock::new(|| re(&[r" ?(?:\(\s*(?:\d{1,2}|\*{1,3})\s*\)|\)\s*\d\s*\()"]));
static DASH_DIGIT: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s*-\s*(\d)"]));
static NUM_SPACE: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s*[-\x{2013}]?\s+"]));
static NUM_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s*(?:,|et)\s*"]));
static RANGE: LazyLock<Regex> = LazyLock::new(|| re(&[r"^(\d+)\s*(?:à|-)\s*(\d+)$"]));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s+"]));
static REPEALED: LazyLock<Regex> = LazyLock::new(|| re(&[r"(?i)abrog"]));
static PARA_START: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?i)^(?:\d+\s*[°)]|\d+\.\s|[a-z]\s*[°)]|[ivxlc]+\s*[°).]\s|[-\x{2013}\x{2014}\x{2022}*]\s)",
    ])
});
static NUM_KEY: LazyLock<Regex> = LazyLock::new(|| re(&[r"^(\d+)(?:-(\d+)| (\w+))?$"]));

static AR_PRINTER: LazyLock<Regex> = LazyLock::new(|| re(&[r"(?m)^Imprimerie Officielle\b.*$"]));
static AR_SUPERSCRIPT: LazyLock<Regex> = LazyLock::new(|| re(&[r"\$\^\{[^}]{1,6}\}\$"]));
static AR_CALLED_HEADER: LazyLock<Regex> =
    LazyLock::new(|| re(&[r"(?m)^(#*[ \t]*الفصل)[ \t]*\(\d{1,2}\)[ \t]*(\d)"]));
static AR_RUN_IN: LazyLock<Regex> =
    LazyLock::new(|| re(&[r"([.:؛])[ \t]+(الفصل[ \t]+\d+[ \t]*\.?[ \t]*-)"]));
static AR_AFTER: LazyLock<Regex> = LazyLock::new(|| re(&[r"(?m)^#*\s*الفصل\s+الأول"]));
static AR_END: LazyLock<Regex> =
    LazyLock::new(|| re(&[r"(?m)^(?:#+\s*", AR_ENDS, r".*|", AR_ENDS, r"\s*:?\s*)$"]));
static AR_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?m)^#*[ \t]*الفصل[ \t]+(?P<num>",
        AR_NUM,
        r")[ \t]*(?:\(\s*جديد\s*\)[ \t]*)?(?P<ann>(?:",
        ANN,
        r"[ \t]*)*)(?:[.:،]?[ \t]*",
        DASH,
        r"+|[.:،]|$)[ \t]*",
    ])
});
static AR_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"(?m)^#*[ \t]*(?:الفصول|الفصلان|الفصلين)[ \t]+(?:من[ \t]+)?(?P<nums>",
        AR_NUM,
        r"(?:\s*(?:،|,|و|إلى|الى|-)\s*",
        AR_NUM,
        r")+)[ \t]*(?P<ann>",
        ANN,
        r")[ .\t]*",
        DASH,
        r"*[ \t]*$",
    ])
});
/// A part of the code; a heading inside an article numbers its items, « ## I - … ».
static AR_PART: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"^(?:#+\s*(?:الباب|القسم|الكتاب|الجزء|العنوان|الفرع|الفقرة|المادة|أحكام|في)\b|#+\s*[^IVX\d\s#]|(?:الباب|القسم|الكتاب|الجزء|العنوان|الفرع)\s+[^\s.:،-]+(?:\s+[^\s.:،-]+)?\s*$)",
    ])
});
/// A footnote's call: a superscript, or a bracketed number dropped where it follows text.
static AR_CALL: LazyLock<Regex> =
    LazyLock::new(|| re(&[r"\$\^\{\(?[0-9*]{1,3}\)?\}\$|\((?:\d{1,2}|\*{1,3})\)"]));
/// An edition's footnote says what amended the text, where an article's « (1) » opens an item.
static AR_NOTE: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"^\((?:\*{1,3}\)|\d{1,2}\)\s*(?:وقد\s+)?(?:الأعمال التحضيرية|عو\x{0651}?ضت|عوض|نقح|أضيف|وردت?|إصلاح غلط|نص الفصل|ألغي|حذف|تمم|أدرج))",
    ])
});
static AR_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    re(&[
        r"^(?:\d+\s*[.)\-]|\((?:\d{1,2}|[\x{0621}-\x{064A}])\)|[\x{0621}-\x{064A}]{1,2}\s*[)\-]|[-*\x{2022}|])",
    ])
});
static AR_REPEALED: LazyLock<Regex> = LazyLock::new(|| re(&[r"[أا]ل[غفق][يى]|حذف"]));
static AR_MARKS: LazyLock<Regex> = LazyLock::new(|| re(&[r"[\x{064B}-\x{0652}]"]));
static AR_REVISED: LazyLock<Regex> = LazyLock::new(|| {
    re(&[r"تم الانتهاء من المراجعة\S*(?:\s+و\S+)*\s+يوم\s+(\d{1,2})\s+(\S+)\s+(\d{4})"])
});
static AR_NUM_BRACKETS: LazyLock<Regex> = LazyLock::new(|| re(&[r"[()\x{064B}]"]));
static AR_NUM_PARTS: LazyLock<Regex> = LazyLock::new(|| re(&[r"^(\d+(?:\s*-\s*\d+)?)\s*(\S+)?$"]));
static DASH_SPACES: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s*-\s*"]));
static AR_NUM_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(&[r"\s*(?:،|,|و)\s*"]));
static AR_RANGE: LazyLock<Regex> = LazyLock::new(|| re(&[r"^(\d+)\s*(?:إلى|الى|-)\s*(\d+)$"]));

/// `s` without the whitespace Python's `str.strip` drops, the separators U+001C to U+001F with it.
fn strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// The value of a run of decimal digits, Latin or Arabic-Indic.
fn int(digits: &str) -> u64 {
    digits.chars().fold(0u64, |n, c| {
        let d = c
            .to_digit(10)
            .or_else(|| {
                ['\u{660}', '\u{6f0}']
                    .iter()
                    .find_map(|&zero| (c as u32).checked_sub(zero as u32).filter(|d| *d < 10))
            })
            .unwrap_or_else(|| panic!("{c:?} is a digit no code prints"));
        n.saturating_mul(10).saturating_add(u64::from(d))
    })
}

/// `text` without the matches of `re`, a `guarded` one only where it follows a character other
/// than a space, as Python's `(?<=\S)` asks.
fn drop_calls(re: &Regex, text: &str, guarded: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut kept, mut at) = (0, 0);
    while let Some(m) = re.find_at(text, at) {
        let after_text = text[..m.start()]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace());
        if guarded(m.as_str()) && !after_text {
            at = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        out.push_str(&text[kept..m.start()]);
        (kept, at) = (m.end(), m.end());
    }
    out.push_str(&text[kept..]);
    out
}

/// Drops the watermark's lines: letters spaced one by one, met on a third of the pages or more.
fn unwatermark(raw: &str, pages: usize) -> String {
    let lines: Vec<&str> = raw.split('\n').collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for line in &lines {
        let line = strip(line);
        if line.chars().count() <= 30 && SPACED.is_match(line) {
            *seen.entry(line).or_default() += 1;
        }
    }
    let floor = 3.max(pages / 3);
    let marks: HashSet<&str> = seen
        .into_iter()
        .filter(|&(_, n)| n >= floor)
        .map(|(line, _)| line)
        .collect();
    lines
        .iter()
        .map(|l| match marks.contains(strip(l)) {
            true => "",
            false => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A `pdftotext -raw` output's lines, the watermark and each line's edge blanks dropped.
fn text_of(raw: &str) -> String {
    let pages = raw.matches('\u{c}').count();
    let text = unwatermark(&raw.replace('\u{c}', "\n"), pages);
    EDGE_BLANKS.replace_all(&text, "").into_owned()
}

/// An article's lines glued back into paragraphs: a line opens one after a clause's end or on an
/// item's marker, and a word cut at the line's end is joined.
fn reflow(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    for line in text.split('\n') {
        let line = strip(line);
        if line.is_empty() {
            continue;
        }
        if PARA_START.is_match(line) || buf.ends_with([';', '.', ':']) {
            if !buf.is_empty() {
                out.push(std::mem::take(&mut buf));
            }
            buf = line.to_string();
        } else if buf.is_empty() {
            buf = line.to_string();
        } else if buf.ends_with('-') && line.chars().next().is_some_and(char::is_lowercase) {
            buf.pop();
            buf.push_str(line);
        } else {
            buf.push(' ');
            buf.push_str(line);
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out.join("\n")
}

/// The article numbers a grouped header names: « 2, 3 et 4 », « 23 à 26 ».
fn numbers(group: &str) -> Vec<String> {
    let mut out = Vec::new();
    for p in NUM_SPLIT.split(strip(group)) {
        if let Some(c) = RANGE.captures(p) {
            let (from, to) = (int(&c[1]), int(&c[2]));
            if from < to {
                out.extend((from..=to).map(|n| n.to_string()));
                continue;
            }
        }
        out.push(p.to_string());
    }
    out
}

/// `(text, notes)` of an article's lines: a page's footnotes, « (1) Publié au … », run down to
/// the next page's number, which the raw order prints at the head of the next page.
fn notes<'a>(lines: &[&'a str]) -> (Vec<&'a str>, Vec<&'a str>) {
    let (mut text, mut said, mut i) = (Vec::new(), Vec::new(), 0);
    while i < lines.len() {
        if NOTE.is_match(lines[i]) || lines[i] == RULE {
            let (mut j, mut seen) = (i + 1, 1);
            while j < lines.len() && seen <= 25 && !PAGE.is_match(lines[j]) {
                seen += usize::from(!lines[j].is_empty());
                j += 1;
            }
            if j == lines.len() || PAGE.is_match(lines[j]) {
                said.extend(lines[i..j].iter().filter(|l| !l.is_empty() && **l != RULE));
                i = j;
                continue;
            }
        }
        if !PAGE.is_match(lines[i]) {
            text.push(lines[i]);
        }
        i += 1;
    }
    (text, said)
}

/// The annotations of a header, a footnote's call left out.
fn annotations(ann: Option<regex::Match>) -> Vec<String> {
    ANNOTATION
        .find_iter(ann.map_or("", |m| m.as_str()))
        .map(|m| m.as_str())
        .filter(|a| !FOOTNOTE_CALL.is_match(a))
        .map(str::to_string)
        .collect()
}

/// `(num, body, nota)` of each article in the order printed, a grouped repeal expanded to each.
fn cut(text: &str) -> Vec<(String, String, String)> {
    let text = GROUP.replace_all(text, |c: &Captures| {
        numbers(&c["nums"])
            .iter()
            .map(|n| format!("Article {n}.- {}", &c["ann"]))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let heads: Vec<Captures> = HEADER.captures_iter(&text).collect();
    let mut out = Vec::with_capacity(heads.len());
    for (i, h) in heads.iter().enumerate() {
        let end = heads
            .get(i + 1)
            .map_or(text.len(), |n| n.get(0).unwrap().start());
        let body = &text[h.get(0).unwrap().end()..end];
        let mut ann = annotations(h.name("ann"));
        let num = DASH_DIGIT.replace_all(&h["num"], "-${1}");
        let num = NUM_SPACE
            .replace_all(&num, " ")
            .replace("Premier", "premier")
            .replace("quarter", "quater")
            .replace("quinter", "quinquies");
        let (mut lines, said) = notes(&body.split('\n').collect::<Vec<_>>());
        if let Some(k) = (1..lines.len()).find(|&k| HEADING.is_match(lines[k])) {
            lines.truncate(k);
        }
        let mut body = drop_calls(&CALL, &reflow(&lines.join("\n")), |_| true);
        for a in &mut ann {
            *a = SPACES.replace_all(a, " ").into_owned();
        }
        if !said.is_empty() {
            ann.push(reflow(&said.join("\n")));
        }
        if body.is_empty() && ann.iter().any(|a| REPEALED.is_match(a)) {
            body = ann.pop().unwrap();
        }
        out.push((num, body, ann.join("\n")));
    }
    out
}

fn regex(pattern: &str) -> Result<Regex, String> {
    Regex::new(pattern).map_err(|e| format!("{pattern}: {e}"))
}

/// The code's articles cut from its French edition's `pdftotext -raw` output.
fn french(raw: &str, c: &JusticeTnCut) -> Result<Vec<(String, String, String)>, String> {
    let text = text_of(raw);
    let after = regex(&format!("(?m){}", c.after.unwrap_or(AFTER)))?;
    let from = after.find(&text).map_or(0, |m| m.end());
    let start = regex(&format!("(?m){}", c.start_at))?
        .find_at(&text, from)
        .ok_or_else(|| format!("no heading {:?}", c.start_at))?;
    let end = END
        .find_at(&text, start.end())
        .map_or(text.len(), |m| m.start());
    let mut body = text[start.start()..end].to_string();
    for block in c.drop {
        let block_re = regex(&format!("(?ms){block}"))?;
        let n = block_re.find_iter(&body).count();
        if n != 1 {
            return Err(format!("{n} blocks match {block:?}"));
        }
        body = block_re.replace(&body, "").into_owned();
    }
    let articles = cut(&body);
    let mut seen = HashSet::new();
    let mut twice: Vec<&str> = articles
        .iter()
        .filter(|(n, _, _)| !seen.insert(n.as_str()))
        .map(|(n, _, _)| n.as_str())
        .collect();
    twice.sort_unstable();
    twice.dedup();
    if !twice.is_empty() {
        return Err(format!("numbers cut twice: {twice:?}"));
    }
    let empty: Vec<&str> = articles
        .iter()
        .filter(|(_, b, _)| b.is_empty())
        .map(|(n, _, _)| n.as_str())
        .collect();
    if !empty.is_empty() {
        return Err(format!("articles without text: {empty:?}"));
    }
    Ok(articles)
}

/// The French number of an Arabic header's: « الأول » premier, « 13 مكرر » 13 bis.
fn ar_num(num: &str) -> Result<String, String> {
    let bare = AR_NUM_BRACKETS.replace_all(num, " ");
    let bare = strip(&bare);
    if bare == "الأول" || bare == "الاول" {
        return Ok("premier".to_string());
    }
    let c = AR_NUM_PARTS
        .captures(bare)
        .ok_or_else(|| format!("no article number in {num:?}"))?;
    let base = DASH_SPACES.replace_all(&c[1], "-");
    Ok(match c.get(2) {
        Some(suffix) => {
            let (_, latin) = AR_SUF
                .iter()
                .find(|(ar, _)| *ar == suffix.as_str())
                .ok_or_else(|| format!("no suffix {:?}", suffix.as_str()))?;
            format!("{base} {latin}")
        }
        None => base.into_owned(),
    })
}

/// The numbers a grouped Arabic header names: « 2 و3 و4 », « من 23 إلى 26 ».
fn ar_numbers(group: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for p in AR_NUM_SPLIT.split(strip(group)) {
        if let Some(c) = AR_RANGE.captures(p) {
            let (from, to) = (int(&c[1]), int(&c[2]));
            if from < to {
                out.extend((from..=to).map(|n| n.to_string()));
                continue;
            }
        }
        if !p.is_empty() {
            out.push(ar_num(p)?);
        }
    }
    Ok(out)
}

/// The Arabic edition cut from the OCR's markdown.
struct ArabicEdition {
    /// `(num, text)` of its « الفصل » articles in the order printed.
    articles: Vec<(String, String)>,
    revised: Option<String>,
}

fn arabic(md: &str, title: &str) -> Result<ArabicEdition, String> {
    let md = AR_PRINTER.replace_all(md, "");
    let md = AR_SUPERSCRIPT.replace_all(&md, "").replace("**", "");
    let md = AR_CALLED_HEADER.replace_all(&md, "${1} ${2}");
    let md = AR_RUN_IN.replace_all(&md, "${1}\n${2}");
    let md: String = md
        .chars()
        .map(|c| match c {
            '\u{660}'..='\u{669}' => char::from(b'0' + (c as u32 - 0x660) as u8),
            c => c,
        })
        .collect();
    let from = AR_AFTER.find(&md).map_or(0, |m| m.end());
    let heading = regex(&format!(
        r"(?m)^#*\s*{}(?:\s*\(\d\))?\s*$",
        regex::escape(title)
    ))?;
    let start = heading
        .find_at(&md, from)
        .ok_or_else(|| format!("no Arabic heading {title:?}"))?;
    let end = AR_END
        .find_at(&md, start.end())
        .map_or(md.len(), |m| m.start());
    let body = &md[start.end()..end];
    let mut grouped = String::with_capacity(body.len());
    let mut kept = 0;
    for g in AR_GROUP.captures_iter(body) {
        let whole = g.get(0).unwrap();
        grouped.push_str(&body[kept..whole.start()]);
        let lines: Vec<String> = ar_numbers(&g["nums"])?
            .iter()
            .map(|n| format!("الفصل {n} - {}", &g["ann"]))
            .collect();
        grouped.push_str(&lines.join("\n"));
        kept = whole.end();
    }
    grouped.push_str(&body[kept..]);
    let body = grouped;
    let heads: Vec<Captures> = AR_HEADER.captures_iter(&body).collect();
    let mut out: Vec<(String, String)> = Vec::with_capacity(heads.len());
    let mut nums = HashSet::new();
    for (i, h) in heads.iter().enumerate() {
        let end = heads
            .get(i + 1)
            .map_or(body.len(), |n| n.get(0).unwrap().start());
        let mut lines: Vec<String> = Vec::new();
        let mut open = false;
        for line in body[h.get(0).unwrap().end()..end].split('\n') {
            if AR_PART.is_match(line) {
                break;
            }
            let heading = line.starts_with('#');
            let line = drop_calls(&AR_CALL, line, |m| m.starts_with('('));
            let line = strip(line.trim_start_matches('#'));
            if line.is_empty() || AR_NOTE.is_match(line) {
                continue;
            }
            match lines.last_mut() {
                Some(last) if open && !AR_ITEM.is_match(line) => {
                    last.push(' ');
                    last.push_str(line);
                }
                _ => lines.push(line.to_string()),
            }
            open = !heading && !line.ends_with(AR_CLAUSE_END);
        }
        let mut text = lines.join("\n");
        let ann = annotations(h.name("ann"));
        if let Some(last) = ann.last() {
            if text.is_empty() && AR_REPEALED.is_match(&AR_MARKS.replace_all(last, "")) {
                text = SPACES.replace_all(last, " ").into_owned();
            }
        }
        let num = ar_num(&h["num"])?;
        if !nums.insert(num.clone()) {
            return Err(format!("Arabic numbers cut twice: {num}"));
        }
        out.push((num, text));
    }
    let revised = match AR_REVISED.captures(&md) {
        Some(d) => {
            let (_, month) = AR_MONTHS
                .iter()
                .find(|(ar, _)| *ar == &d[2])
                .ok_or_else(|| format!("no month {:?}", &d[2]))?;
            let day = match int(&d[1]) {
                1 => "1er".to_string(),
                day => day.to_string(),
            };
            Some(format!("{day} {month} {}", &d[3]))
        }
        None => None,
    };
    Ok(ArabicEdition {
        articles: out,
        revised,
    })
}

/// An article's number as the two editions agree on it: « 342-3 » is « 342 ter ».
#[derive(Clone, PartialEq, Eq, Hash)]
enum NumKey {
    At(u64, u64),
    Unread(String),
}

impl NumKey {
    fn of(num: &str) -> Self {
        if num == "premier" {
            return Self::At(1, 1);
        }
        let Some(c) = NUM_KEY.captures(num) else {
            return Self::Unread(num.to_string());
        };
        let rank = match (c.get(2), c.get(3)) {
            (Some(n), _) => int(n.as_str()),
            (None, Some(suffix)) => AR_SUF
                .iter()
                .position(|(_, latin)| *latin == suffix.as_str())
                .map_or(1, |k| k as u64 + 2),
            (None, None) => 1,
        };
        Self::At(int(&c[1]), rank)
    }

    fn base(&self) -> u64 {
        match self {
            Self::At(n, _) => *n,
            Self::Unread(_) => 0,
        }
    }
}

/// Each French article's Arabic text by number, and the numbers [`JusticeTnCode`] reports.
struct Pairing {
    texts: HashMap<String, String>,
    lacking: Vec<String>,
    withheld: Vec<String>,
    alone: Vec<String>,
}

/// An article whose Arabic header is missing may have run into the one before it, whose Arabic is
/// then withheld, as are `withhold` and each number within `apart`.
fn pair(
    nums: &[&str],
    ar: &[(String, String)],
    apart: Option<(u64, u64)>,
    withhold: &[&str],
) -> Result<Pairing, String> {
    let apart = |k: &NumKey| apart.is_some_and(|(lo, hi)| (lo..=hi).contains(&k.base()));
    let mut by_key: HashMap<NumKey, &str> = HashMap::new();
    for (n, t) in ar {
        let k = NumKey::of(n);
        if !t.is_empty() && !apart(&k) {
            by_key.insert(k, t);
        }
    }
    let mut texts: HashMap<String, String> = nums
        .iter()
        .filter_map(|n| Some((n.to_string(), by_key.get(&NumKey::of(n))?.to_string())))
        .collect();
    let lacking: Vec<String> = nums
        .iter()
        .filter(|n| !texts.contains_key(**n))
        .map(|n| n.to_string())
        .collect();
    let headed: HashSet<NumKey> = ar.iter().map(|(n, _)| NumKey::of(n)).collect();
    let mut withheld = Vec::new();
    for n in &lacking {
        if headed.contains(&NumKey::of(n)) {
            continue;
        }
        let at = nums.iter().position(|x| x == n).unwrap();
        if let Some(before) = at.checked_sub(1).map(|b| nums[b]) {
            if texts.remove(before).is_some() {
                withheld.push(before.to_string());
            }
        }
    }
    for n in withhold {
        texts
            .remove(*n)
            .ok_or_else(|| format!("no Arabic text to withhold for {n}"))?;
        withheld.push(n.to_string());
    }
    let keys: HashSet<NumKey> = nums.iter().map(|n| NumKey::of(n)).collect();
    let alone = ar
        .iter()
        .filter(|(n, _)| !keys.contains(&NumKey::of(n)))
        .map(|(n, _)| n.clone())
        .collect();
    Ok(Pairing {
        texts,
        lacking,
        withheld,
        alone,
    })
}

/// A code cut from its French edition's `pdftotext -raw` output and its Arabic edition's OCR
/// markdown.
pub fn justice_tn_code(
    raw: &str,
    arabic_md: &str,
    c: &JusticeTnCut,
) -> Result<JusticeTnCode, String> {
    let french = french(raw, c)?;
    let ar = arabic(arabic_md, c.ar_title)?;
    let nums: Vec<&str> = french.iter().map(|(n, _, _)| n.as_str()).collect();
    let Pairing {
        mut texts,
        lacking,
        withheld,
        alone,
    } = pair(&nums, &ar.articles, c.ar_apart, c.ar_withhold)?;
    let articles = french
        .into_iter()
        .map(|(num, texte, nota)| JusticeTnArticle {
            arabic: texts.remove(&num),
            num,
            texte,
            nota,
        })
        .collect();
    Ok(JusticeTnCode {
        articles,
        ar_revised: ar.revised,
        lacking,
        withheld,
        alone,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grouped_repeal_gives_each_article_its_repeal_and_a_header_its_nota() {
        let text = "Article premier.- Le texte\npremier.\n\
                    Articles 2, 3 et 5 à 6 (Abrogés par la loi n° 2005-12).\n\
                    Article 7 (Modifié par la loi n° 2010-4) .- Une phrase cou-\npée (1) ici.\n\
                    (1) Publié au JORT.\n12\nArticle 8 bis.- Fin.\nCHAPITRE II\n";
        let arts = cut(text);
        let got: Vec<(&str, &str, &str)> = arts
            .iter()
            .map(|(n, b, a)| (n.as_str(), b.as_str(), a.as_str()))
            .collect();
        let repealed = "(Abrogés par la loi n° 2005-12)";
        assert_eq!(
            got,
            [
                ("premier", "Le texte premier.", ""),
                ("2", repealed, ""),
                ("3", repealed, ""),
                ("5", repealed, ""),
                ("6", repealed, ""),
                (
                    "7",
                    "Une phrase coupée ici.",
                    "(Modifié par la loi n° 2010-4)\n(1) Publié au JORT."
                ),
                ("8 bis", "Fin.", ""),
            ]
        );
    }

    #[test]
    fn the_watermark_s_spaced_letters_are_dropped_and_a_line_met_once_is_kept() {
        let raw = "I m\np r i m\nArticle 1.- Texte.\nB\n\u{c}I m\np r i m\nsuite\n\u{c}\
                   I m\np r i m\nfin\n\u{c}";
        let text = text_of(raw);
        assert!(!text.contains("p r i m"));
        assert!(text.contains("Article 1.- Texte.\nB\n"));
    }

    #[test]
    fn an_arabic_header_s_suffix_and_a_grouped_repeal_take_the_french_numbers() {
        let md = "الفصل الأول - تصدر مجلة التحكيم.\n# مجلة التحكيم\n\
                  الفصل الأول - نص\nيتواصل.\n\
                  الفصل 13 (مكرر) : نص ثان\n(1) نقح بالقانون\n\
                  الفصول من 14 إلى 15 (ألغيت بالقانون عدد 5) .\n\
                  ## الباب الثاني\n\
                  الفصل 16 -\n";
        let ar = arabic(md, "مجلة التحكيم").unwrap();
        let got: Vec<(&str, &str)> = ar
            .articles
            .iter()
            .map(|(n, t)| (n.as_str(), t.as_str()))
            .collect();
        let repealed = "(ألغيت بالقانون عدد 5)";
        assert_eq!(
            got,
            [
                ("premier", "نص يتواصل."),
                ("13 bis", "نص ثان"),
                ("14", repealed),
                ("15", repealed),
                ("16", ""),
            ]
        );
        assert_eq!(ar.revised, None);
    }

    #[test]
    fn an_article_whose_arabic_header_is_missing_withholds_the_one_before() {
        let ar: Vec<(String, String)> = [("1", "a"), ("2", "b"), ("4", "d"), ("5", "e")]
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect();
        let p = pair(&["premier", "2", "3", "4-2", "5"], &ar, None, &["5"]).unwrap();
        assert_eq!(p.texts.get("premier").map(String::as_str), Some("a"));
        assert_eq!(p.texts.len(), 1);
        assert_eq!(p.lacking, ["3", "4-2"]);
        assert_eq!(p.withheld, ["2", "5"]);
        assert_eq!(p.alone, ["4"]);
        let ar = vec![("342 ter".to_string(), "c".to_string())];
        let p = pair(&["342-3"], &ar, None, &[]).unwrap();
        assert_eq!(p.texts.get("342-3").map(String::as_str), Some("c"));
    }
}
