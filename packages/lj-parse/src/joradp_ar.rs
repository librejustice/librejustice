//! Algeria's Journal officiel, Arabic edition: an issue's text from the OCR's blocks, its columns
//! read right then left, the acts it publishes, and each act's French counterpart.

use std::sync::LazyLock;

use regex::Regex;

use crate::adala_ar::{adala_arabic_text, month, ordinal};
use crate::court_summary_ocr::{OcrBlock, OcrPage};
use crate::joradp::{bare, JoradpAct, JoradpNature};

static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(قانون\s+عضوي|قوانين\s+عضوية|قانون|قوانين|أمر|أوامر|مرسوم\s+تشريعي|مراسيم\s+تشريعية|مرسوم\s+رئاسي|مراسيم\s+رئاسية|مرسوم\s+تنفيذي|مراسيم\s+تنفيذية|مرسوم|مراسيم|قرار\s+وزاري\s+مشترك|قرارات\s+وزارية\s+مشتركة|قرار|قرارات|مقرر|مقررات|رأي|آراء|مداولة|مداولات)\s+(?:رقم\s+(.+?)\s+)?(?:ال)?مؤرخ",
    )
    .expect("regex")
});

/// A day, `6 فبراير سنة 2022`; a Hijri one, `5 رجب عام 1443`, names no Gregorian month.
static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{1,2}|أول)\s+(\p{Arabic}+)\s+(?:سنة\s+)?(\d{4})").expect("regex")
});

/// What opens an act's preamble or an individual act's text, the line after its heading.
static PREAMBLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:إن|ان|بموجب|يقرر|يرسم|-)\s").expect("regex"));

static UNOFFICIAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^إعلانات\s+و\s*بلاغات").expect("regex"));

static ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^المادة\s+(?:(\d+)|(ال\p{Arabic}+(?:\s+(?:عشرة|عشر|وال\p{Arabic}+))?))(\s+مكرر[ةا]?)?\s*[:.\-]")
        .expect("regex")
});

static SIGNED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^و?حرر\s+ب").expect("regex"));

/// The harakat, the shadda and the dagger alif, which the OCR writes on some words only.
fn mark(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{0652}' | '\u{0670}')
}

fn plain(s: &str) -> String {
    s.chars().filter(|&c| !mark(c)).collect()
}

/// `line` past its first `n` characters [`plain`] keeps.
fn past(line: &str, n: usize) -> &str {
    let mut kept = 0;
    for (at, c) in line.char_indices() {
        if kept == n {
            return &line[at..];
        }
        kept += usize::from(!mark(c));
    }
    ""
}

/// A page's text band by band, a block across the gutter a band of its own, the right column's
/// blocks before the left's, each top to bottom; the running heads dropped. The gutter lies between
/// the median edges of each side's column-wide blocks, off the page's middle on some pages.
pub fn joradp_ar_page(page: &OcrPage) -> String {
    let w = page.width;
    let mut blocks: Vec<&OcrBlock> = page
        .blocks
        .iter()
        .filter(|b| !matches!(b.kind.as_str(), "header" | "footer"))
        .collect();
    blocks.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let columns = |right: bool| {
        let mut edges: Vec<f64> = blocks
            .iter()
            .filter(|b| (0.25 * w..=0.55 * w).contains(&(b.x1 - b.x0)))
            .filter(|b| (b.x0 + b.x1 >= w) == right)
            .map(|b| if right { b.x0 } else { b.x1 })
            .collect();
        edges.sort_by(f64::total_cmp);
        edges.get(edges.len() / 2).copied()
    };
    let gutter = match (columns(false), columns(true)) {
        (Some(left), Some(right)) if left < right => (left + right) / 2.0,
        _ => w / 2.0,
    };
    let margin = w / 200.0;
    let mut out: Vec<&str> = Vec::new();
    let mut band: Vec<&OcrBlock> = Vec::new();
    for b in &blocks {
        if b.x0 < gutter - margin && b.x1 > gutter + margin {
            flush(&mut band, &mut out, gutter);
            out.push(&b.content);
        } else {
            band.push(b);
        }
    }
    flush(&mut band, &mut out, gutter);
    out.join("\n\n")
}

fn flush<'a>(band: &mut Vec<&'a OcrBlock>, out: &mut Vec<&'a str>, gutter: f64) {
    let (right, left): (Vec<&OcrBlock>, Vec<&OcrBlock>) =
        band.drain(..).partition(|b| b.x0 + b.x1 >= 2.0 * gutter);
    out.extend(right.into_iter().chain(left).map(|b| b.content.as_str()));
}

/// An issue's text, its pages in order, as the Arabic parsers read it.
pub fn joradp_ar_text(pages: &[OcrPage]) -> String {
    let text: Vec<String> = pages.iter().map(joradp_ar_page).collect();
    adala_arabic_text(&text.join("\n\n"))
}

fn nature(words: &str) -> JoradpNature {
    let words: Vec<&str> = words.split_whitespace().collect();
    match words.as_slice() {
        [_, "عضوي" | "عضوية", ..] => JoradpNature::LoiOrganique,
        ["قانون" | "قوانين", ..] => JoradpNature::Loi,
        ["أمر" | "أوامر", ..] => JoradpNature::Ordonnance,
        [_, "تشريعي" | "تشريعية", ..] => JoradpNature::DecretLegislatif,
        [_, "رئاسي" | "رئاسية", ..] => JoradpNature::DecretPresidentiel,
        [_, "تنفيذي" | "تنفيذية", ..] => JoradpNature::DecretExecutif,
        ["مرسوم" | "مراسيم", ..] => JoradpNature::Decret,
        ["قرار" | "قرارات", ..] => JoradpNature::Arrete,
        ["مقرر" | "مقررات", ..] => JoradpNature::Decision,
        ["رأي" | "آراء", ..] => JoradpNature::Avis,
        _ => JoradpNature::Other,
    }
}

/// The number as the French edition prints it: the Arabic line lays `22-60` out as `60-22`, its
/// year's two digits last, and `مكرر` is `bis`.
fn number(raw: &str, day: Option<&str>) -> String {
    let raw = raw.replace(char::is_whitespace, "");
    let (raw, again) = match raw.strip_suffix("مكرر") {
        Some(raw) => (raw.to_string(), " bis"),
        None => (raw, ""),
    };
    let yy = day.map(|d| &d[2..4]);
    let number = match raw.split_once('-') {
        Some((a, b)) if Some(b) == yy && Some(a) != yy && a.bytes().all(|c| c.is_ascii_digit()) => {
            format!("{b}-{a}")
        }
        _ => raw,
    };
    format!("{number}{again}")
}

/// The heading's first Gregorian day and where it ends.
fn gregorian(heading: &str) -> Option<(String, usize)> {
    DAY.captures_iter(heading).find_map(|c| {
        let d = match &c[1] {
            "أول" => 1,
            d => d.parse().ok()?,
        };
        let m = month(&c[2])?;
        let iso = format!("{}-{m:02}-{d:02}", &c[3]);
        let end = c.get(0).map_or(0, |m| m.end());
        lj_core::dates::parse_date_fr(&iso).map(|d| (d.to_string(), end))
    })
}

fn day(heading: &str) -> Option<String> {
    gregorian(heading).map(|(d, _)| d)
}

/// The acts an issue publishes, each from its heading, joined to its day, to the next one; the
/// official part ends at the first « إعلانات وبلاغات » past an act. A summary's line, its page
/// before or dots after it, opens none, nor a law's or a decree's heading that stops at its day,
/// nor a heading followed by no preamble, article or signature before the next heading or
/// « إعلانات وبلاغات », as a summary's lines are when the OCR drops their pages.
pub fn joradp_ar_acts(text: &str) -> Vec<JoradpAct> {
    let lines: Vec<String> = text.lines().map(|l| plain(bare(l))).collect();
    let unofficial: Vec<usize> = (0..lines.len())
        .filter(|&k| UNOFFICIAL.is_match(&lines[k]))
        .collect();
    let mut heads: Vec<(usize, usize, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        let summary = line.starts_with(|c: char| c.is_ascii_digit())
            || line.contains("..")
            || line.contains('…');
        let Some(c) = HEADING.captures(line).filter(|_| !summary) else {
            i += 1;
            continue;
        };
        let mut title = line.clone();
        let mut end = i + 1;
        while end < lines.len() && end <= i + 3 {
            let next = &lines[end];
            let closed = day(&title).is_some() && title.ends_with('.');
            if closed || (!next.is_empty() && (PREAMBLE.is_match(next) || HEADING.is_match(next))) {
                break;
            }
            if !next.is_empty() {
                title = format!("{title} {next}");
            }
            end += 1;
        }
        let Some((_, at)) = gregorian(&title) else {
            i += 1;
            continue;
        };
        let object = title[at..]
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '،' | ',' | '.' | '؛'));
        let ruling = matches!(
            nature(&c[1]),
            JoradpNature::Decision | JoradpNature::Avis | JoradpNature::Other
        );
        if !ruling && object.is_empty() {
            i += 1;
            continue;
        }
        heads.push((i, end, title.trim_end_matches(['.', ' ']).to_string()));
        i = end;
    }
    let unofficial_from = |k: usize| unofficial.iter().copied().find(|&u| u >= k);
    let bodied: Vec<&(usize, usize, String)> = heads
        .iter()
        .enumerate()
        .filter(|&(k, &(_, end, _))| {
            let next = heads.get(k + 1).map_or(lines.len(), |h| h.0);
            let to = unofficial_from(end).map_or(next, |u| u.min(next));
            lines[end.min(to)..to]
                .iter()
                .any(|l| PREAMBLE.is_match(l) || ARTICLE.is_match(l) || SIGNED.is_match(l))
        })
        .map(|(_, h)| h)
        .collect();
    let close = bodied
        .first()
        .and_then(|h| unofficial_from(h.0))
        .unwrap_or(lines.len());
    let bodied: Vec<_> = bodied.into_iter().filter(|h| h.0 < close).collect();
    let raw: Vec<&str> = text.lines().collect();
    bodied
        .iter()
        .enumerate()
        .map(|(k, (start, _, title))| {
            let next = bodied.get(k + 1).map_or(close, |h| h.0);
            let c = HEADING.captures(title).expect("a heading's own line");
            let d = day(title);
            JoradpAct {
                nature: nature(&c[1]),
                number: c.get(2).map(|m| number(m.as_str(), d.as_deref())),
                day: d,
                title: title.clone(),
                text: raw[*start..next].join("\n"),
            }
        })
        .collect()
}

/// An act's articles, `(number, text)`, each opened by `المادة` and the number next in sequence,
/// so an article an amending act quotes stays in the article quoting it; to the signature. An act
/// without articles is one `("", body)`.
pub fn joradp_ar_articles(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut body: Vec<String> = Vec::new();
    let mut last: Option<(u32, usize)> = None;
    for line in text.lines().skip(1) {
        let line = bare(line).replace("**", "");
        let line = line.trim_start_matches(['-', ' ']);
        if SIGNED.is_match(&plain(line)) {
            break;
        }
        let bare_line = plain(line);
        if let Some(c) = ARTICLE.captures(&bare_line) {
            let n = match (c.get(1), c.get(2)) {
                (Some(d), _) => d.as_str().parse().ok(),
                (None, Some(w)) => ordinal(w.as_str()),
                _ => None,
            };
            let again = c.get(3).is_some();
            let next = match (n, last) {
                (Some(n), None) => n == 1,
                (Some(n), Some((was, times))) => {
                    (!again && n == was + 1) || (again && n == was && times < 3)
                }
                (None, _) => false,
            };
            if let (true, Some(n)) = (next, n) {
                let times = match (again, last) {
                    (true, Some((_, t))) => t + 1,
                    _ => 0,
                };
                let num = match times {
                    0 => n.to_string(),
                    1 => format!("{n} bis"),
                    2 => format!("{n} ter"),
                    _ => format!("{n} quater"),
                };
                last = Some((n, times));
                let label = bare_line[..c.get(0).map_or(0, |m| m.end())].chars().count();
                out.push((num, vec![past(line, label).trim().to_string()]));
                continue;
            }
        }
        match out.last_mut() {
            Some((_, lines)) => lines.push(line.to_string()),
            None => body.push(line.to_string()),
        }
    }
    let join = |lines: &[String]| {
        lines
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    match out.is_empty() {
        true => vec![(String::new(), join(&body))],
        false => out
            .iter()
            .map(|(n, lines)| (n.clone(), join(lines)))
            .collect(),
    }
}

fn kin(a: JoradpNature, f: JoradpNature) -> bool {
    let class = |n: JoradpNature| match n {
        JoradpNature::Loi | JoradpNature::LoiOrganique => 0,
        JoradpNature::Ordonnance => 1,
        JoradpNature::DecretLegislatif => 2,
        JoradpNature::DecretPresidentiel => 3,
        JoradpNature::DecretExecutif => 4,
        JoradpNature::Decret => 5,
        JoradpNature::Arrete
        | JoradpNature::Decision
        | JoradpNature::Avis
        | JoradpNature::Other => 6,
    };
    class(a) == class(f)
}

fn same_number(a: &str, f: &str) -> bool {
    let key = |n: &str| n.replace(char::is_whitespace, "").to_lowercase();
    let (a, f) = (key(a), key(f));
    let reversed = |n: &str| n.split('-').rev().collect::<Vec<_>>().join("-");
    a == f || reversed(&a) == f
}

/// Whether an Arabic act is the French one: the same nature, the same day, and for a law, an
/// ordinance or a decree the same number, read either way.
fn pairs(a: &JoradpAct, f: &JoradpAct) -> bool {
    if !kin(a.nature, f.nature) || a.day.is_none() || a.day != f.day {
        return false;
    }
    match a.nature {
        JoradpNature::Arrete
        | JoradpNature::Decision
        | JoradpNature::Avis
        | JoradpNature::Other => true,
        _ => match (&a.number, &f.number) {
            (Some(x), Some(y)) => same_number(x, y),
            (None, None) => true,
            _ => false,
        },
    }
}

/// For each Arabic act of an issue, the rank of its French counterpart in the French edition's
/// issue: the most acts paired in order, then a numbered act the OCR read out of order by its key.
pub fn joradp_ar_pairs(arabic: &[JoradpAct], french: &[JoradpAct]) -> Vec<Option<usize>> {
    let (n, m) = (arabic.len(), french.len());
    let mut best = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = match pairs(&arabic[i], &french[j]) {
                true => best[i + 1][j + 1] + 1,
                false => best[i + 1][j].max(best[i][j + 1]),
            };
        }
    }
    let mut out = vec![None; n];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if pairs(&arabic[i], &french[j]) && best[i][j] == best[i + 1][j + 1] + 1 {
            out[i] = Some(j);
            i += 1;
            j += 1;
        } else if best[i + 1][j] >= best[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    let mut taken: Vec<bool> = vec![false; m];
    out.iter().flatten().for_each(|&j| taken[j] = true);
    for (i, a) in arabic.iter().enumerate() {
        if out[i].is_some() || a.number.is_none() {
            continue;
        }
        let mut free =
            (0..m).filter(|&j| !taken[j] && french[j].number.is_some() && pairs(a, &french[j]));
        if let (Some(j), None) = (free.next(), free.next()) {
            out[i] = Some(j);
            taken[j] = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(x0: f64, y0: f64, x1: f64, content: &str) -> OcrBlock {
        OcrBlock {
            kind: "text".to_string(),
            x0,
            y0,
            x1,
            y1: y0 + 10.0,
            content: content.to_string(),
        }
    }

    #[test]
    fn a_page_is_read_band_by_band_its_right_column_first() {
        let page = OcrPage {
            width: 720.0,
            blocks: vec![
                OcrBlock {
                    kind: "header".to_string(),
                    ..block(
                        175.0,
                        37.0,
                        448.0,
                        "الجريدة الرسمية للجمهورية الجزائرية / العدد 10",
                    )
                },
                block(34.0, 83.0, 324.0, "المادة 9 : يسري"),
                block(34.0, 130.0, 324.0, "المادة 10 : ينشر"),
                block(351.0, 83.0, 641.0, "المادة 4 : يحدد"),
                block(351.0, 130.0, 641.0, "المادة 5 : يتعين"),
                block(203.0, 30.0, 474.0, "# مراسيم تنظيمية"),
                block(330.0, 400.0, 435.0, "# مراسيم فردية"),
                block(34.0, 450.0, 324.0, "ثانيا"),
                block(351.0, 450.0, 641.0, "أولا"),
            ],
        };
        assert_eq!(
            joradp_ar_page(&page),
            "# مراسيم تنظيمية\n\nالمادة 4 : يحدد\n\nالمادة 5 : يتعين\n\nالمادة 9 : يسري\n\nالمادة 10 : ينشر\n\n# مراسيم فردية\n\nأولا\n\nثانيا"
        );
    }

    #[test]
    fn an_issue_is_cut_at_each_heading_its_number_as_the_french_edition_prints_it() {
        let text = "\
# فهرس
5 مرسوم رئاسي رقم 60-22 مؤرخ في 5 رجب عام 1443 الموافق 6 فبراير سنة 2022، يتضمن تحويل اعتماد.
مرسوم تنفيذي رقم 14 - 75 مؤرخ في 17 ربيع الثاني عام 1435 الموافق 17 فبراير سنة 2014، يحدد قائمة وثائق الحالة المدنية.
# إعلانات وبلاغات
قرار مؤرخ في 15 جمادى الثانية عام 1443 الموافق 18 جانفي سنة 2022، يتضمن تعيين أعضاء... 25
# مراسيم تنظيمية
مرسوم رئاسي رقم 60-22 مؤرّخ في 5 رجب عام 1443 الموافق 6 فبراير سنة 2022، يتضمن تحويل اعتماد إلى ميزانية تسيير رئاسة الجمهورية.
إنّ رئيس الجمهورية،
- وبمقتضى القانون رقم 17-84 المؤرخ في 8 شوال عام 1404 الموافق 7 يوليو سنة 1984 والمتعلق بقوانين المالية،
يرسم ما يأتي :
المادّة الأولى : يلغى من ميزانية سنة 2022 اعتماد قدره مائة مليون دينار.
**المادة 2 :** تعدل المادة 8 من المرسوم وتحرر كما يأتي :
المادة 8 : نص معدل.
المادة 3 : ينشر هذا المرسوم في الجريدة الرسمية.
حرر بالجزائر في 5 رجب عام 1443 الموافق 6 فبراير سنة 2022.
عبد المجيد تبون
# مرسوم تنفيذي رقم 14 - 75 مؤرخ في 17 ربيع الثاني عام 1435 الموافق 17 فبراير سنة 2014، يحدد قائمة
وثائق الحالة المدنية.
إن الوزير الأول،
مراسيم رئاسية مؤرخة في أول رجب عام 1443 الموافق 2 فبراير سنة 2022، تتضمن إنهاء مهام.
بموجب مرسوم رئاسي مؤرخ في أول رجب عام 1443 الموافق 2 فبراير سنة 2022، تنهى مهام السيد.
قانون رقم 64-185 مكرر مؤرخ في 22 يونيو سنة 1964، يتضمن إحداث لجنة.
إن رئيس الجمهورية،
إعلانات وبلاغات
قانون رقم 99-99 مؤرخ في أول يناير سنة 1999، مذكور في إعلان.
";
        let acts = joradp_ar_acts(text);
        let got: Vec<(JoradpNature, Option<&str>, Option<&str>)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_deref(), a.day.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    JoradpNature::DecretPresidentiel,
                    Some("22-60"),
                    Some("2022-02-06")
                ),
                (
                    JoradpNature::DecretExecutif,
                    Some("14-75"),
                    Some("2014-02-17")
                ),
                (JoradpNature::DecretPresidentiel, None, Some("2022-02-02")),
                (JoradpNature::Loi, Some("64-185 bis"), Some("1964-06-22")),
            ]
        );
        assert!(acts[1].title.ends_with("يحدد قائمة وثائق الحالة المدنية"));
        assert!(!acts[3].text.contains("مذكور في إعلان"));
        let articles = joradp_ar_articles(&acts[0].text);
        let nums: Vec<&str> = articles.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nums, ["1", "2", "3"]);
        assert_eq!(
            articles[0].1,
            "يلغى من ميزانية سنة 2022 اعتماد قدره مائة مليون دينار."
        );
        assert_eq!(
            articles[1].1,
            "تعدل المادة 8 من المرسوم وتحرر كما يأتي :\nالمادة 8 : نص معدل."
        );
        assert_eq!(articles[2].1, "ينشر هذا المرسوم في الجريدة الرسمية.");
    }

    #[test]
    fn each_arabic_act_is_paired_in_order_with_the_french_act_of_its_day_and_number() {
        let act = |nature, number: Option<&str>, day: &str| JoradpAct {
            nature,
            number: number.map(str::to_string),
            day: Some(day.to_string()),
            title: String::new(),
            text: String::new(),
        };
        let french = [
            act(
                JoradpNature::DecretPresidentiel,
                Some("22-60"),
                "2022-02-06",
            ),
            act(
                JoradpNature::DecretPresidentiel,
                Some("22-61"),
                "2022-02-06",
            ),
            act(JoradpNature::DecretExecutif, Some("22-58"), "2022-02-02"),
            act(JoradpNature::Arrete, None, "2021-11-29"),
            act(JoradpNature::Arrete, None, "2021-11-29"),
        ];
        let arabic = [
            act(
                JoradpNature::DecretPresidentiel,
                Some("60-22"),
                "2022-02-06",
            ),
            act(JoradpNature::DecretExecutif, Some("22-58"), "2022-02-02"),
            act(JoradpNature::DecretExecutif, Some("22-63"), "2022-02-10"),
            act(JoradpNature::Arrete, None, "2021-11-29"),
            act(JoradpNature::Decision, None, "2021-11-29"),
            act(
                JoradpNature::DecretPresidentiel,
                Some("61-22"),
                "2022-02-06",
            ),
        ];
        assert_eq!(
            joradp_ar_pairs(&arabic, &french),
            vec![Some(0), Some(2), None, Some(3), Some(4), Some(1)]
        );
    }
}
