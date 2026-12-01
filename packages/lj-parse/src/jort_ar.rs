//! Tunisia's Journal officiel, its Arabic edition: an issue's day, read from its masthead, and
//! the acts it publishes, cut from the OCR's markdown of each issue.

use std::sync::LazyLock;

use regex::Regex;

use crate::adala_ar::{adala_arabic_articles, adala_arabic_body, adala_arabic_text};
use crate::jort::{JortAct, JortNature};
use crate::ConsolidatedArticle;

/// The Tunisian names of the Gregorian months, folded, and the `ابريل` of the 1950s.
const MONTHS: &str = "جانفي|فيفري|مارس|افريل|ابريل|ماي|جوان|جويلية|اوت|سبتمبر|اكتوبر|نوفمبر|ديسمبر";

fn month(name: &str) -> Option<u32> {
    Some(match name {
        "جانفي" => 1,
        "فيفري" => 2,
        "مارس" => 3,
        "افريل" | "ابريل" => 4,
        "ماي" => 5,
        "جوان" => 6,
        "جويلية" => 7,
        "اوت" => 8,
        "سبتمبر" => 9,
        "اكتوبر" => 10,
        "نوفمبر" => 11,
        "ديسمبر" => 12,
        _ => return None,
    })
}

/// A line as the patterns read it: no vowel marks, one alef, `ى` and `ي` alike.
fn fold(s: &str) -> String {
    s.chars()
        .filter(|c| !('\u{064B}'..='\u{0652}').contains(c) && *c != '\u{0670}')
        .map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            c => c,
        })
        .collect()
}

fn day_of(day: &str, month_name: &str, year: &str) -> Option<String> {
    let day: u32 = match day {
        "غرة" | "اول" => 1,
        d => d.parse().ok()?,
    };
    let iso = format!("{year}-{:02}-{day:02}", month(month_name)?);
    lj_core::dates::parse_date_fr(&iso).map(|d| d.to_string())
}

/// A Gregorian day, or as a masthead's line reversed by the OCR, year first.
static MASTHEAD_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:\b(\d{{1,2}}|غرة|اول)\s+({MONTHS})\s+(\d{{4}})\b|\b(\d{{4}})\s+({MONTHS})\s+(\d{{1,2}})\b)"
    ))
    .expect("regex")
});

/// The issue's day, the first Gregorian day its masthead prints in `year` or the year after:
/// `الثلاثاء 3 شعبان 1437 - 10 ماي 2016`, `1957 أوت 6 1377 محرم 9 الثلاثاء`.
pub fn jort_ar_issue_day(text: &str, year: i32) -> Option<String> {
    let head = fold(&adala_arabic_text(
        &text.chars().take(2500).collect::<String>(),
    ));
    MASTHEAD_DAY.captures_iter(&head).find_map(|c| {
        let (d, m, y) = match c.get(1) {
            Some(d) => (d.as_str(), &c[2], &c[3]),
            None => (&c[6], &c[5], &c[4]),
        };
        let y_num: i32 = y.parse().ok()?;
        (y_num == year || y_num == year + 1)
            .then(|| day_of(d, m, y))
            .flatten()
    })
}

/// The act's day after `مؤرخ في`, the first Gregorian one past a Hegirian day; of several days,
/// `26 و28 جانفي 2005`, the last.
const DATED: &str = r"\s*[،,]?\s*مؤرخ(?:ة|ان|ين|تان)?\s+في\s+[^\n]{0,60}?(?:\d{1,2}\s*(?:و|،|,)\s*)*(\d{1,2}|غرة|اول)\s+(MONTHS)\s+(\d{4})";

/// A numbered heading: `قانون عدد 36 لسنة 2016 مؤرخ في 29 أفريل 2016`, `قانون رقم 6 لسنة 1957
/// مؤرخ في 9 محرم 1377 (6 أوت 1957)`.
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(قانون(?:\s+(?:اساسي|دستوري|تاسيسي))?|مرسوم|امر(?:\s+(?:حكومي|رئاسي))?|قرار\s+جمهوري)\s+(?:عدد|رقم)\s+0*(\d{{1,4}})\s+لسنة\s+(\d{{4}}){}",
        DATED.replace("MONTHS", MONTHS)
    ))
    .expect("regex")
});

/// A heading with no number, its issuer before its day: `قرار من وزير العدل مؤرخ في 2 ماي 2016`,
/// and the decrees of 1957, `أمر مؤرخ في …`.
static UNNUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^(قرار(?:ان|ات)?(?:\s+مشترك)?\s+(?:(?:من|بين)\s+[^\n]{{0,300}}?|(?:ال)?وزير[^\n]{{0,300}}?)|امر){}",
        DATED.replace("MONTHS", MONTHS)
    ))
    .expect("regex")
});

/// What a heading's line opens on.
static OPENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:قانون|مرسوم|امر|قرار)(?:\s|$)").expect("regex"));

/// The line an act's body opens on, which ends its heading.
static BODY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:باسم الشعب|ان\s|نحن\s|بعد\s+(?:الاطلاع|اطلاع)|قرر|يصدر|اصدرنا|الفصل\s)")
        .expect("regex")
});

/// An act's body: an article, or the formula that enacts it.
static ENACTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:الفصل\s+(?:الاول|الوحيد|\d)|باسم الشعب|قرر|يصدر|اصدرنا)").expect("regex")
});

/// A line that closes an act without opening one: a nomination's `بمقتضى أمر …`, an issuer's or
/// a section's heading, an avis.
static CLOSER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:بمقتضى\s|(?:وزارة|رئاسة)\s+[^.،:]{2,60}$)").expect("regex"));
static SECTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#+\s*(?:وزارة|رئاسة|الوزارة|الوزير الاول|كتابة الدولة|كتابات الدولة|كتابة دولة|ولاية|المحكمة العقارية|الهيئة|هيئة|الاوامر والقرارات|القوانين|المراسيم|الاوامر|القرارات|اعلان|اعلام|اعلانات|تسمية|تسميات|اعفاء|مراجعة|مراجعات|اصلاح)")
        .expect("regex")
});

/// The page's furniture: its marker, its rule, its running head, its number, an image.
static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:<!--\s*page:\d+\s*-->|-{3,}|صفحة\s*\d{1,4}|عدد\s*\d{1,3}|الرائد الرسمي للجمهورية التونسية(?:\s*[-\x{2013}\x{2014}][^\n]{0,40})?|!\[[^\]]*\]\([^)]*\))$")
        .expect("regex")
});
static PAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,4}$").expect("regex"));
/// A summary line: its page set apart by dots.
static SUMMARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.{3,}|…|\.\s\.\s\.").expect("regex"));
/// The OCR's superscript, `1$^{er}$`.
static SUPERSCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\^\{([^}$]{1,4})\}\$").expect("regex"));
/// The place and day an act is signed, which ends its last article.
static SIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*تونس\s+في\s").expect("regex"));

fn bare(line: &str) -> String {
    line.replace("**", "")
        .trim_start_matches(['#', ' ', '*', '_'])
        .trim_end_matches(['*', '_', ' '])
        .to_string()
}

struct Line {
    text: String,
    folded: String,
    heading: bool,
}

struct Head {
    line: usize,
    /// The lines the heading spans.
    span: usize,
    nature: JortNature,
    number: Option<String>,
    day: String,
}

fn nature(word: &str) -> JortNature {
    let w: Vec<&str> = word.split_whitespace().collect();
    match w.as_slice() {
        ["قانون", "اساسي"] => JortNature::LoiOrganique,
        ["قانون", "دستوري"] => JortNature::LoiConstitutionnelle,
        ["قانون", ..] => JortNature::Loi,
        ["مرسوم"] => JortNature::DecretLoi,
        ["امر", ..] => JortNature::Decret,
        _ => JortNature::Arrete,
    }
}

/// The number as the French edition prints it: `85-10` up to 1999, `2016-36` after.
fn number(n: &str, year: &str) -> Option<String> {
    let y: i32 = year.parse().ok()?;
    Some(match y < 2000 {
        true => format!("{:02}-{n}", y % 100),
        false => format!("{y}-{n}"),
    })
}

fn closes(line: &Line) -> bool {
    CLOSER.is_match(&line.folded) || (line.heading && SECTION.is_match(&fold(line.text.trim())))
}

/// The heading opening on line `at`, read over it and up to three lines that carry on its title.
fn head(lines: &[Line], at: usize) -> Option<Head> {
    if !OPENS.is_match(&lines[at].folded) {
        return None;
    }
    let mut span = 1;
    let mut joined = lines[at].folded.clone();
    while span < 4 {
        let Some(next) = lines.get(at + span) else {
            break;
        };
        if BODY.is_match(&next.folded) || OPENS.is_match(&next.folded) || closes(next) {
            break;
        }
        joined.push(' ');
        joined.push_str(&next.folded);
        span += 1;
    }
    let window = &lines[at..at + span];
    let after = lines.get(at + span).map_or("", |l| l.folded.as_str());
    if window.iter().any(|l| SUMMARY.is_match(&l.folded)) || PAGE.is_match(after) {
        return None;
    }
    if let Some(c) = NUMBERED.captures(&joined) {
        return Some(Head {
            line: at,
            span,
            nature: nature(&c[1]),
            number: number(&c[2], &c[3]),
            day: day_of(&c[4], &c[5], &c[6])?,
        });
    }
    let c = UNNUMBERED.captures(&joined)?;
    Some(Head {
        line: at,
        span,
        nature: nature(&c[1]),
        number: None,
        day: day_of(&c[2], &c[3], &c[4])?,
    })
}

/// The acts an issue's markdown publishes, each from its heading to the next one or to a line
/// that [`closes`] it, a summary line or a heading with no body under it opening none.
pub fn jort_ar_acts(markdown: &str) -> Vec<JortAct> {
    let markdown = adala_arabic_text(&SUPERSCRIPT.replace_all(markdown, "$1"));
    let lines: Vec<Line> = markdown
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !FURNITURE.is_match(&bare(l)))
        .map(|l| {
            let text = bare(l);
            Line {
                folded: fold(&text),
                heading: l.starts_with('#'),
                text,
            }
        })
        .collect();
    let mut heads: Vec<Head> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        match head(&lines, at) {
            Some(h) => {
                at += h.span;
                heads.push(h);
            }
            None => at += 1,
        }
    }
    let mut acts: Vec<JortAct> = Vec::new();
    for (k, h) in heads.iter().enumerate() {
        let limit = heads.get(k + 1).map_or(lines.len(), |n| n.line);
        let stop = (h.line + h.span..limit)
            .find(|&i| closes(&lines[i]))
            .unwrap_or(limit);
        let body = &lines[h.line + h.span..stop];
        if !body.iter().any(|l| ENACTS.is_match(&l.folded)) {
            continue;
        }
        let title: Vec<&str> = lines[h.line..h.line + h.span]
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        let text: Vec<&str> = lines[h.line..stop]
            .iter()
            .map(|l| l.text.as_str())
            .filter(|t| !PAGE.is_match(t))
            .collect();
        let act = JortAct {
            nature: h.nature,
            number: h.number.clone(),
            day: h.day.clone(),
            title: title.join(" "),
            text: text.join("\n"),
        };
        let same = |a: &JortAct| match (&a.number, &act.number) {
            (Some(x), Some(y)) => a.nature.code() == act.nature.code() && x == y,
            (None, None) => {
                a.nature == act.nature && a.day == act.day && fold(&a.title) == fold(&act.title)
            }
            _ => false,
        };
        if let Some(k) = acts.iter().position(same) {
            acts.remove(k);
        }
        acts.push(act);
    }
    acts
}

/// A title that names a person or decides one case: a nomination, a delegation of signature, a
/// concours, a permit, an expropriation, a land commission's report.
static INDIVIDUAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s(«])[وفبلك]?(?:ال|لل)?(?:تسمية|سمي|تعيين|اعفاء|انهاء|تكليف|ترسيم|ترقية|مناظرة|امتحان|انتداب|مترشح|تفويض|جنسية|تجنيس|وسام|عفو\b|اسناد|رخصة|ترخيص|تقاعد|احالة على|الحاق|نقلة|استقالة|عزل|انتزاع|مصلحة العمومية|قرض|دينار الرمزي|تقارير الاختتامية|تقرير(?:ين)? الاختتامي)")
        .expect("regex")
});
/// A title of an arrêté that lays down rules: `يتعلق`, as the French `relatif`, and its kin.
static GENERAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:يتعلق|يتضمن|ضبط|تنقيح|اتمام|احداث|تنظيم|الغاء|المصادقة على)").expect("regex")
});

pub fn jort_ar_individual(title: &str) -> bool {
    INDIVIDUAL.is_match(&fold(title))
}

pub fn jort_ar_general(title: &str) -> bool {
    GENERAL.is_match(&fold(title))
}

/// The 1957 issues' `فصل وحيد`.
static UNIQUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*فصل\s+وحيد").expect("regex"));

fn signed(text: &str) -> std::borrow::Cow<'_, str> {
    let end = SIGNED.find(text).map_or(text.len(), |m| m.start());
    UNIQUE.replace_all(&text[..end], "الفصل الوحيد")
}

/// An Arabic act's numbered articles up to its signature, `الفصل الأول` read `premier` as the
/// French edition numbers it.
pub fn jort_ar_articles(text: &str) -> Vec<ConsolidatedArticle> {
    adala_arabic_articles(&signed(text))
        .into_iter()
        .map(|mut a| {
            if a.num == "1" {
                a.num = "premier".to_string();
            }
            a
        })
        .collect()
}

/// An Arabic act's body up to its signature, for an act whose articles are not numbered.
pub fn jort_ar_body(text: &str) -> String {
    adala_arabic_body(&signed(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issue_day_is_the_mastheads_gregorian_day_even_reversed() {
        assert_eq!(
            jort_ar_issue_day(
                "عدد 38\nالسنة 159\nالثلاثاء 3 شعبان 1437 - 10 ماي 2016\n# الرائد الرسمي",
                2016
            )
            .as_deref(),
            Some("2016-05-10")
        );
        assert_eq!(
            jort_ar_issue_day(
                "١٩٥٧ أوت ٦ ١٣٧٧ محرم ٩ الثلاثاء\nPRÉSIDENCE DU CONSEIL\nالسنة 101",
                1957
            )
            .as_deref(),
            Some("1957-08-06")
        );
    }

    #[test]
    fn an_issue_is_cut_at_each_dated_heading_its_summary_and_nominations_opening_none() {
        let md = "\
# الرائد الرسمي للجمهورية التونسية

## المحتوى

قانون عدد 36 لسنة 2016 مؤرخ في 29 أفريل 2016 يتعلق بالإجراءات الجماعية ... 1724

قرار من وزير العدل مؤرخ في 2 ماي 2016 يتعلق بالتسجيل العقاري الإجباري ... 1751

# القوانين

قانون عدد 36 لسنة 2016 مؤرخ في 29 أفريل 2016 يتعلق بالإجراءات الجماعية(1).

باسم الشعب،

الفصل الأول - تهدف أحكام هذا القانون إلى مساعدة المؤسسات.

الفصل 2 - تنطبق أحكام هذا القانون على كل شخص طبيعي.

تونس في 29 أفريل 2016.

# الأوامر والقرارات

## وزارة العدل

قرار من وزير العدل مؤرخ في 2 ماي 2016 يتعلق بالتسجيل العقاري الإجباري.

إن وزير العدل،

قرر ما يلي :

الفصل الأول - يجري ابتداء من 1 جويلية 2016 إحصاء جميع العقارات.

## وزارة المالية

**بمقتضى قرار من وزير المالية مؤرخ في 10 ماي 2016.**

كلفت السيدة لبنى، تقني رئيس، بمهام رئيس مصلحة.

قانون رقم ٦ لسنة ١٩٥٧

مؤرخ في ٩ محرم ١٣٧٧ (٦ أوت ١٩٥٧) يتعلق بتنقيح الأمر المتعلق بالجرايات

باسم الشعب

الفصل ١ - ينقح الفصل الثاني من الأمر.

# قرار

من وزير المال مؤرخ في ٨ ذي الحجة ١٣٧٦ (٦ جويلية ١٩٥٧)
يتضمن فتح مناظرة لانتداب متفقدين متدربين للقمارق

ان وزير المال

قرر ما يأتي :

الفصل ١ - ستفتح بوزارة المال مناظرة.

مرسوم عدد 106 لسنة 2011 مؤرخ في 22 أكتوبر 2011 يتعلق بتنقيح مجلة الإجراءات الجزائية.

إن رئيس الجمهورية المؤقت،

يصدر المرسوم الآتي نصه :

الفصل الأول - ينقح.
";
        let acts = jort_ar_acts(md);
        let got: Vec<(JortNature, Option<&str>, &str)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_deref(), a.day.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (JortNature::Loi, Some("2016-36"), "2016-04-29"),
                (JortNature::Arrete, None, "2016-05-02"),
                (JortNature::Loi, Some("57-6"), "1957-08-06"),
                (JortNature::Arrete, None, "1957-07-06"),
                (JortNature::DecretLoi, Some("2011-106"), "2011-10-22"),
            ]
        );
        assert!(acts[0].text.contains("مساعدة المؤسسات"));
        assert!(!acts[0].text.contains("وزارة العدل"));
        assert!(!acts[1].text.contains("لبنى"));
        assert_eq!(
            acts[3].title,
            "قرار من وزير المال مؤرخ في 8 ذي الحجة 1376 (6 جويلية 1957) يتضمن فتح مناظرة لانتداب متفقدين متدربين للقمارق"
        );
        let articles = jort_ar_articles(&acts[0].text);
        let nums: Vec<&str> = articles.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, vec!["premier", "2"]);
        assert!(!articles[1].texte.contains("تونس في"));
    }

    #[test]
    fn the_constitution_of_1959_is_its_laws_text_dated_the_first_of_june() {
        let md = "\
قانون عدد 57 لسنة 1959 مؤرخ في 25 ذي القعدة 1378 وفي أول جوان 1959 في ختم دستور الجمهورية التونسية وإصداره

دستور

الجمهورية التونسية
# دستور

## الجمهورية التونسية

قانون عدد لسنة 1959 مؤرخ في 25 ذي القعدة 1378
وفي أول جوان 1959 في ختم دستور الجمهورية التونسية وصادره

### باسم الشعب

أصدرنا دستور الجمهورية التونسية

الآتي نصه :
# التوطئة

بسم الله الرحمن الرحيم

### الفصل الأول

تونس دولة حرة مستقلة ذات سيادة

### الفصل الثاني

يدخل هذا الدستور في حيز التطبيق ابتداء من تاريخ إصداره

ينفذ هذا القانون كدستور الجمهورية التونسية
";
        let acts = jort_ar_acts(md);
        let got: Vec<(JortNature, Option<&str>, &str)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_deref(), a.day.as_str()))
            .collect();
        assert_eq!(got, vec![(JortNature::Loi, Some("59-57"), "1959-06-01")]);
        let nums: Vec<String> = jort_ar_articles(&acts[0].text)
            .into_iter()
            .map(|a| a.num)
            .collect();
        assert_eq!(nums, vec!["premier", "2"]);
    }
}
