//! What an instruction names, read on its simplified form: a text, articles,
//! and the units inside an article.

use std::sync::LazyLock;

use regex::Regex;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Nature {
    Loi,
    LoiOrganique,
    Ordonnance,
    Decret,
    Arrete,
    Deliberation,
    Decision,
}

impl Nature {
    pub(crate) fn parse(word: &str) -> Option<Nature> {
        Some(match word {
            "loi" => Nature::Loi,
            "loi organique" => Nature::LoiOrganique,
            "ordonnance" => Nature::Ordonnance,
            "decret" | "decret-loi" => Nature::Decret,
            "arrete" => Nature::Arrete,
            "deliberation" => Nature::Deliberation,
            "decision" => Nature::Decision,
            _ => return None,
        })
    }
}

/// A code is the simplified words from `code` to the next stop, which the
/// caller matches on a title's prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextRef {
    Code(String),
    Act {
        nature: Nature,
        number: Option<String>,
        date: Option<jiff::civil::Date>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rank {
    Nth(u32),
    /// 0 is the last, 1 the one before it.
    FromEnd(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unit {
    Part(String),
    Item(String),
    Letter(String),
    Alinea(Rank),
    Phrase(Rank),
}

const MONTHS: [&str; 12] = [
    "janvier",
    "fevrier",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "aout",
    "septembre",
    "octobre",
    "novembre",
    "decembre",
];

pub fn month(word: &str) -> Option<i8> {
    MONTHS.iter().position(|m| *m == word).map(|i| i as i8 + 1)
}

pub(crate) const DATE: &str = r"(\d{1,2})(?:er|re)?\s+(janvier|fevrier|mars|avril|mai|juin|juillet|aout|septembre|octobre|novembre|decembre)\s+(\d{4})";

pub fn date_of(day: &str, month_word: &str, year: &str) -> Option<jiff::civil::Date> {
    jiff::civil::Date::new(year.parse().ok()?, month(month_word)?, day.parse().ok()?).ok()
}

static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b(loi organique|loi|ordonnance|decret-loi|decret|arrete|deliberation|decision)(?:\s+(?:interministeriel|ministeriel|presidentiel|organique|modificatif))?(?:\s+sus-?\s?vise)?(?:\s+(?:n\s*[°o]|no\.?|numero)\s*([0-9](?:[0-9a-z\./]|\s?-\s*[0-9]|-)*(?:\s*/\s*[0-9a-z\-\.]+)*(?:\s+(?:l|bis|ter|quater)\b)?))?(?:,?\s+(?:du|en date du)\s+(?:{DATE}|(\d{{1,2}})/(\d{{1,2}})/(\d{{4}}|\d{{2}})\b))?"
    ))
    .unwrap()
});

/// « du 20/07/70 »: a two-digit year up to 30 is of this century.
fn numeric_date(
    d: Option<regex::Match>,
    m: Option<regex::Match>,
    y: Option<regex::Match>,
) -> Option<jiff::civil::Date> {
    let y: i16 = y?.as_str().parse().ok()?;
    let y = match y {
        0..=30 => 2000 + y,
        31..=99 => 1900 + y,
        1800..=2040 => y,
        _ => return None,
    };
    jiff::civil::Date::new(y, m?.as_str().parse().ok()?, d?.as_str().parse().ok()?).ok()
}

/// A day number the journal keys as an act number (« n° 26 mars 1937 »).
static DATE_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s+(?:janvier|fevrier|mars|avril|mai|juin|juillet|aout|septembre|octobre|novembre|decembre)\s+\d{4}").unwrap()
});

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bcode\s+[^,;:\.\(]+").unwrap());

static SAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:du meme|de la meme|de ce|dudit|de ladite|ledit|ladite|au meme|a la meme|meme)\s+(code|loi organique|loi|ordonnance|decret|arrete)\b|\b(code|loi|ordonnance|decret|arrete)\s+(?:precitee?|susvisee?|sus-visee?|sus visee?)\b").unwrap()
});

/// The texts a simplified line names, in order, with their byte offsets; a
/// text named as before (« du même code ») is the last of `last` of its kind.
pub fn texts(line: &str, last: &[TextRef]) -> Vec<(usize, TextRef)> {
    let mut out: Vec<(usize, TextRef)> = Vec::new();
    for m in CODE.find_iter(line) {
        let padded = format!("{} ", m.as_str().trim());
        let words = cut_at_words(&padded, &[" est ", " sont ", " ainsi ", " qq"]);
        if words.split_whitespace().count() >= 2 && !words.starts_with("code precite") {
            out.push((m.start(), TextRef::Code(words.to_string())));
        }
    }
    for c in ACT.captures_iter(line) {
        let whole = c.get(0).unwrap();
        let nature = Nature::parse(&c[1]).unwrap();
        let number = c.get(2).map(|n| {
            let n = n.as_str().trim_end_matches(['.', '-']);
            match DATE_AFTER.find(&line[c.get(2).unwrap().end()..]) {
                Some(d) => format!("{n}{}", d.as_str()),
                None => n.to_string(),
            }
        });
        let date = match (c.get(3), c.get(4), c.get(5)) {
            (Some(d), Some(m), Some(y)) => date_of(d.as_str(), m.as_str(), y.as_str()),
            _ => numeric_date(c.get(6), c.get(7), c.get(8)),
        };
        if number.is_some() || date.is_some() {
            out.push((
                whole.start(),
                TextRef::Act {
                    nature,
                    number,
                    date,
                },
            ));
        }
    }
    for c in SAME.captures_iter(line) {
        let start = c.get(0).unwrap().start();
        if out.iter().any(|(at, _)| *at <= start && start < *at + 80) {
            continue;
        }
        let word = c.get(1).or(c.get(2)).unwrap().as_str();
        let found = last.iter().rev().find(|t| match (word, t) {
            ("code", TextRef::Code(_)) => true,
            (w, TextRef::Act { nature, .. }) => Nature::parse(w).as_ref() == Some(nature),
            _ => false,
        });
        if let Some(t) = found {
            out.push((start, t.clone()));
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out
}

fn cut_at_words<'a>(s: &'a str, stops: &[&str]) -> &'a str {
    let mut end = s.len();
    for stop in stops {
        if let Some(i) = s.find(stop) {
            end = end.min(i);
        }
    }
    s[..end].trim()
}

/// What follows an article's number: a Latin adverb and a capital letter, each
/// with its own numbers (« 371 bis H », « R* 98 B-1 », « 56 J novodecies »).
pub(crate) const NUM_TAIL: &str = r"(?:[\s\-]?(?:bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies|undecies|duodecies|terdecies|quaterdecies|quindecies|sexdecies|septdecies|septiesdecies|octodecies|novodecies|vicies|unvicies|duovicies|tervicies|quatervicies|quinvicies|sexvicies|septvicies|octovicies|novovicies|tricies)\b)?(?:\s?[b-k](?:\s?-\s?\d+)*\b|\s?a(?:\s?-\s?\d+)+\b)?(?:\s(?:bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies|undecies|duodecies|terdecies|quaterdecies|quindecies|sexdecies|septdecies|septiesdecies|octodecies|novodecies|vicies)\b)?(?:[a-z]\b)?";
const NUM_HEAD: &str = r"(?:l\.?\s?o\.?|l\.?\s?p\.?|l\.?|r\.?\s?\*{0,2}|d\.?\s?\*{0,2}|a\.)?\s?\*{0,2}\s?\d+(?:\s?[\-\.]\s?\d+)*";
pub(crate) static ARTICLE_NUM: LazyLock<String> =
    LazyLock::new(|| format!(r"1er|premier|{NUM_HEAD}{NUM_TAIL}|unique"));

static ARTICLES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b(?:articles?|art\.)\s*((?:{n})(?:\s*(?:,|et|a|ou)\s*(?:l'article\s+|les articles\s+)?(?:{n}))*)",
        n = *ARTICLE_NUM
    ))
    .unwrap()
});

static ONE_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"({})", *ARTICLE_NUM)).unwrap());

/// The article keys a simplified line names, with the offset of each list. A
/// range is expanded between plain integers, and is `Err` between other keys.
/// The keys after `from` up to `to`, both sharing all but their last number
/// (« R. 5142-21 à R. 5142-30 »).
fn range(from: &str, to: &str) -> Option<Vec<String>> {
    let split = |k: &str| match k.rfind(|c: char| !c.is_ascii_digit()) {
        Some(at) => (k[..=at].to_string(), k[at + 1..].parse::<u32>().ok()),
        None => (String::new(), k.parse::<u32>().ok()),
    };
    match (split(from), split(to)) {
        ((stem, Some(a)), (stem_to, Some(b))) if stem == stem_to && a < b && b - a < 200 => {
            Some((a + 1..=b).map(|n| format!("{stem}{n}")).collect())
        }
        _ => None,
    }
}

/// A line with its article mentions blanked, for the units around them.
pub fn without_articles(line: &str) -> String {
    ARTICLES.replace_all(line, " ").into_owned()
}

pub fn articles(line: &str) -> Vec<(usize, Result<Vec<String>, String>)> {
    let mut out = Vec::new();
    for c in ARTICLES.captures_iter(line) {
        let list = c.get(1).unwrap();
        let mut keys: Vec<String> = Vec::new();
        let mut previous: Option<String> = None;
        let mut bad = None;
        let mut rest = list.as_str();
        while let Some(m) = ONE_NUM.find(rest) {
            let between = &rest[..m.start()];
            let key = article_key(m.as_str());
            if between.contains(" a ") || between.trim() == "a" {
                match previous.as_deref().and_then(|from| range(from, &key)) {
                    Some(more) => keys.extend(more),
                    None => bad = Some(format!("article range {}", list.as_str())),
                }
            } else {
                keys.push(key.clone());
            }
            previous = Some(key);
            rest = &rest[m.end()..];
        }
        out.push((list.start(), bad.map_or(Ok(keys), Err)));
    }
    out
}

/// « 333bis », « 11quinquies »: a suffix glued to the number.
static GLUED_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\d)(bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies)\b").unwrap()
});

pub fn article_key(num: &str) -> String {
    let t = GLUED_TAIL.replace_all(num.trim(), "$1 $2");
    let t = t.as_ref();
    if t == "unique" {
        return "unique".to_string();
    }
    let key = lj_norm::article_key::identity_key(t);
    let trimmed = key.trim_start_matches('0');
    if key.starts_with('0') && trimmed.starts_with(|c: char| c.is_ascii_digit()) {
        return trimmed.to_string();
    }
    key
}

const ORD: &str = r"premier|premiere|1er|1re|deuxieme|second|seconde|troisieme|quatrieme|cinquieme|sixieme|septieme|huitieme|neuvieme|dixieme|onzieme|douzieme|treizieme|quatorzieme|quinzieme|seizieme|dix-septieme|dix-huitieme|dix-neuvieme|vingtieme|vingt-et-unieme|vingt-deuxieme|vingt-troisieme|vingt-quatrieme|vingt-cinquieme|dernier|derniere|avant-dernier|avant-derniere|antepenultieme|\d+e|\d+eme|\d+er";

pub fn rank(word: &str) -> Option<Rank> {
    let n = match word {
        "premier" | "premiere" | "1er" | "1re" => 1,
        "deuxieme" | "second" | "seconde" => 2,
        "troisieme" => 3,
        "quatrieme" => 4,
        "cinquieme" => 5,
        "sixieme" => 6,
        "septieme" => 7,
        "huitieme" => 8,
        "neuvieme" => 9,
        "dixieme" => 10,
        "onzieme" => 11,
        "douzieme" => 12,
        "treizieme" => 13,
        "quatorzieme" => 14,
        "quinzieme" => 15,
        "seizieme" => 16,
        "dix-septieme" => 17,
        "dix-huitieme" => 18,
        "dix-neuvieme" => 19,
        "vingtieme" => 20,
        "vingt-et-unieme" => 21,
        "vingt-deuxieme" => 22,
        "vingt-troisieme" => 23,
        "vingt-quatrieme" => 24,
        "vingt-cinquieme" => 25,
        "dernier" | "derniere" => return Some(Rank::FromEnd(0)),
        "avant-dernier" | "avant-derniere" => return Some(Rank::FromEnd(1)),
        "antepenultieme" => return Some(Rank::FromEnd(2)),
        w => w
            .trim_end_matches(|c: char| c.is_ascii_alphabetic())
            .parse()
            .ok()?,
    };
    Some(Rank::Nth(n))
}

static ALINEAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"\b((?:{ORD})(?:\s*(?:,|et|au?)\s*(?:(?:au|aux|le|la|les|du|de la)\s+)?(?:{ORD}))*)\s+(alineas?|phrases?)\b|\b(alinea|al\.)\s*(\d+|premier)\b"
    ))
    .unwrap()
});
/// « les trois premiers alinéas », « les deux dernières phrases ».
static COUNTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(deux|trois|quatre|cinq|six|sept|huit|neuf|dix)\s+(premier|dernier)e?s\s+(alineas|phrases)\b").unwrap()
});
/// « du deuxième au quatrième », « premier a troisième »: a range, not a list.
static RANK_RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\b(?:{ORD})\s+au?\s+(?:{ORD})\b")).unwrap());
/// What stands between two units listed rather than nested: « , », « et au ».
static LISTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:,\s*)?(?:(?:et|ou|ainsi que)\s*)?(?:(?:au|aux|le|la|les|a la|a l')\s*)?$")
        .unwrap()
});
static RANGED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^au?$").unwrap());
static ORD_ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\b({ORD})\b")).unwrap());
static ITEMS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+)\s?°(?:\s(bis|ter|quater|quinquies|sexies|septies|octies|nonies|decies)\b)?")
        .unwrap()
});
static PARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:le|du|au|des|les|aux|et|,)\s+([ivx]+)(?:\s(bis|ter|quater))?(?:\s*(?:,|et|du|de|est|sont|a|au|$))").unwrap()
});
static LETTERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:le|du|au|des|les|aux|et|,)\s+([a-h])(?:\s(bis|ter|quater))?\s*\)?\s*(?:,|et|du|de l|des|est|sont|$)").unwrap()
});

#[derive(Debug)]
struct Mention {
    at: usize,
    end: usize,
    kind: u8,
    units: Vec<Unit>,
    range: bool,
}

/// The unit paths a simplified locator names, outer unit first: units of one
/// kind listed give a path each, units of different kinds nest, the last outer.
pub fn unit_paths(locator: &str) -> Result<Vec<Vec<Unit>>, String> {
    let mut mentions: Vec<Mention> = Vec::new();
    for c in ALINEAS.captures_iter(locator) {
        let whole = c.get(0).unwrap();
        if let Some(n) = c.get(4) {
            let r = match n.as_str() {
                "premier" => Rank::Nth(1),
                d => Rank::Nth(d.parse().unwrap_or(0)),
            };
            mentions.push(Mention {
                at: whole.start(),
                end: whole.end(),
                kind: 4,
                units: vec![Unit::Alinea(r)],
                range: false,
            });
            continue;
        }
        let list = c.get(1).unwrap().as_str();
        let phrase = c.get(2).unwrap().as_str().starts_with("phrase");
        let units = ORD_ONE
            .find_iter(list)
            .filter_map(|m| rank(m.as_str()))
            .map(|r| {
                if phrase {
                    Unit::Phrase(r)
                } else {
                    Unit::Alinea(r)
                }
            })
            .collect();
        mentions.push(Mention {
            at: whole.start(),
            end: whole.end(),
            kind: if phrase { 5 } else { 4 },
            units,
            range: RANK_RANGE.is_match(list),
        });
    }
    for c in COUNTED.captures_iter(locator) {
        let n = [
            "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix",
        ]
        .iter()
        .position(|w| *w == &c[1])
        .unwrap() as u32
            + 2;
        let ranks: Vec<Rank> = match &c[2] {
            "premier" => (1..=n).map(Rank::Nth).collect(),
            _ => (0..n).rev().map(Rank::FromEnd).collect(),
        };
        let phrase = &c[3] == "phrases";
        mentions.push(Mention {
            at: c.get(0).unwrap().start(),
            end: c.get(0).unwrap().end(),
            kind: if phrase { 5 } else { 4 },
            units: ranks
                .into_iter()
                .map(|r| {
                    if phrase {
                        Unit::Phrase(r)
                    } else {
                        Unit::Alinea(r)
                    }
                })
                .collect(),
            range: false,
        });
    }
    for c in ITEMS.captures_iter(locator) {
        let name = match c.get(2) {
            Some(s) => format!("{} {}", &c[1], s.as_str()),
            None => c[1].to_string(),
        };
        mentions.push(Mention {
            at: c.get(0).unwrap().start(),
            end: c.get(0).unwrap().end(),
            kind: 2,
            units: vec![Unit::Item(name)],
            range: false,
        });
    }
    // The pattern's tail is the next unit's head (« aux I, II et III »): each search resumes after the name.
    for (rx, kind) in [(&*PARTS, 1), (&*LETTERS, 3)] {
        let mut from = 0;
        while let Some(c) = rx.captures_at(locator, from) {
            let named = c.get(2).or(c.get(1)).unwrap();
            from = named.end();
            let first = &c[1];
            let unit = match kind {
                1 if !crate::wording::is_roman(&first.to_uppercase()) => continue,
                1 => first.to_uppercase(),
                _ => first.to_string(),
            };
            let name = match c.get(2) {
                Some(s) => format!("{unit} {}", s.as_str()),
                None => unit,
            };
            mentions.push(Mention {
                at: c.get(1).unwrap().start(),
                end: named.end(),
                kind,
                units: vec![match kind {
                    1 => Unit::Part(name),
                    _ => Unit::Letter(name),
                }],
                range: false,
            });
        }
    }
    mentions.sort_by_key(|m| m.at);
    let mut groups: Vec<Mention> = Vec::new();
    for m in mentions {
        match groups.last_mut() {
            Some(g) if g.kind == m.kind && LISTED.is_match(locator[g.end..m.at].trim()) => {
                g.end = m.end;
                g.units.extend(m.units);
            }
            Some(g) if g.kind == m.kind && RANGED.is_match(locator[g.end..m.at].trim()) => {
                g.range = true;
            }
            Some(g) if g.kind == m.kind => {
                return Err("units of one kind neither listed nor nested".to_string());
            }
            Some(g) if g.end < m.at && LISTED.is_match(locator[g.end..m.at].trim()) => {
                return Err("units of different kinds listed".to_string());
            }
            _ => groups.push(m),
        }
    }
    if groups.iter().any(|g| g.range) {
        return Err("a range of units".to_string());
    }
    let mut paths: Vec<Vec<Unit>> = vec![Vec::new()];
    for g in groups.iter().rev() {
        let mut next = Vec::new();
        for p in &paths {
            for u in &g.units {
                let mut q = p.clone();
                q.push(u.clone());
                next.push(q);
            }
        }
        paths = next;
    }
    if paths.len() == 1 && paths[0].is_empty() {
        return Ok(Vec::new());
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_code_and_an_act() {
        let t = texts(
            "i.-le livre ier du code de l'organisation judiciaire est ainsi modifie :",
            &[],
        );
        assert_eq!(
            t[0].1,
            TextRef::Code("code de l'organisation judiciaire".into())
        );
        let t = texts("l'article 1953 du code civil est", &[]);
        assert_eq!(t[0].1, TextRef::Code("code civil".into()));
        let t = texts("ii.-la loi n° 91-647 du 10 juillet 1991 relative a l'aide juridique est ainsi modifiee :", &[]);
        assert_eq!(
            t[0].1,
            TextRef::Act {
                nature: Nature::Loi,
                number: Some("91-647".into()),
                date: jiff::civil::Date::new(1991, 7, 10).ok()
            }
        );
        let t = texts(
            "l'article 8 du decret n°2016-072/pr/met est complete comme suit :",
            &[],
        );
        assert!(matches!(&t[0].1, TextRef::Act { number: Some(n), .. } if n == "2016-072/pr/met"));
        let t = texts("l'arrete n°2775/70 du 20/07/70 fixant les modalites", &[]);
        assert_eq!(
            t[0].1,
            TextRef::Act {
                nature: Nature::Arrete,
                number: Some("2775/70".into()),
                date: jiff::civil::Date::new(1970, 7, 20).ok()
            }
        );
        let t = texts("loi n° 100/an/05/5eme l du 10 avril 2005", &[]);
        assert!(matches!(&t[0].1, TextRef::Act { number: Some(n), .. } if n == "100/an/05/5eme l"));
    }

    #[test]
    fn same_text_is_the_last_named() {
        let code = TextRef::Code("code civil".into());
        let t = texts(
            "l'article 3 du meme code est abroge",
            std::slice::from_ref(&code),
        );
        assert_eq!(t[0].1, code);
    }

    #[test]
    fn article_lists_and_ranges() {
        let a = articles("aux articles l. 9 et l. 11 du code");
        assert_eq!(a[0].1, Ok(vec!["l9".to_string(), "l11".to_string()]));
        let a = articles("les articles 278 a 281 du decret");
        assert_eq!(
            a[0].1,
            Ok(vec!["278", "279", "280", "281"]
                .into_iter()
                .map(String::from)
                .collect())
        );
        let a = articles("les articles r. 5142-21 a r. 5142-23 du code");
        assert_eq!(
            a[0].1,
            Ok(vec!["r5142-21", "r5142-22", "r5142-23"]
                .into_iter()
                .map(String::from)
                .collect())
        );
        let a = articles("l'article premier du decret");
        assert_eq!(a[0].1, Ok(vec!["1".to_string()]));
        let a = articles("l'article 02 du decret");
        assert_eq!(a[0].1, Ok(vec!["2".to_string()]));
        let a = articles("les articles 1er, 2 et 20 sont abroges");
        assert_eq!(
            a[0].1,
            Ok(vec!["1".to_string(), "2".to_string(), "20".to_string()])
        );
        let a = articles("a l'article l. 111-4, a la fin");
        assert_eq!(a[0].1, Ok(vec!["l111-4".to_string()]));
        for (line, key) in [
            ("apres l'article r* 98 b-1 du livre", "r98-b-1"),
            ("l'article 371 bis h de l'annexe", "371-bis-h"),
            ("l'article 56 j novodecies de l'annexe", "56-j-novodecies"),
            ("l'article 199 sexdecies du code", "199-sexdecies"),
        ] {
            assert_eq!(articles(line)[0].1, Ok(vec![key.to_string()]), "{line}");
        }
    }

    #[test]
    fn units_nest_outer_first() {
        assert_eq!(
            unit_paths("le premier alinea du i"),
            Ok(vec![vec![
                Unit::Part("I".into()),
                Unit::Alinea(Rank::Nth(1))
            ]])
        );
        assert_eq!(
            unit_paths("au debut des 1°, 2° et 4°"),
            Ok(vec![
                vec![Unit::Item("1".into())],
                vec![Unit::Item("2".into())],
                vec![Unit::Item("4".into())]
            ])
        );
        assert_eq!(
            unit_paths("les treizieme et avant-dernier alineas"),
            Ok(vec![
                vec![Unit::Alinea(Rank::Nth(13))],
                vec![Unit::Alinea(Rank::FromEnd(1))]
            ])
        );
        assert_eq!(
            unit_paths("la deuxieme phrase du dernier alinea"),
            Ok(vec![vec![
                Unit::Alinea(Rank::FromEnd(0)),
                Unit::Phrase(Rank::Nth(2))
            ]])
        );
        assert_eq!(
            unit_paths("l'alinea 6 de l'article 78"),
            Ok(vec![vec![Unit::Alinea(Rank::Nth(6))]])
        );
        assert_eq!(
            unit_paths("le a du 2°"),
            Ok(vec![vec![Unit::Item("2".into()), Unit::Letter("a".into())]])
        );
    }

    #[test]
    fn units_listed_ranged_or_of_kinds_listed() {
        assert_eq!(
            unit_paths("au premier et au second alinea"),
            Ok(vec![
                vec![Unit::Alinea(Rank::Nth(1))],
                vec![Unit::Alinea(Rank::Nth(2))]
            ])
        );
        assert_eq!(
            unit_paths("aux i, ii et iii"),
            Ok(vec![
                vec![Unit::Part("I".into())],
                vec![Unit::Part("II".into())],
                vec![Unit::Part("III".into())]
            ])
        );
        assert!(unit_paths("du deuxieme au quatrieme alinea").is_err());
        assert!(
            unit_paths("a la fin de la premiere phrase du premier alinea et aux 1° et 2°").is_err()
        );
    }
}
