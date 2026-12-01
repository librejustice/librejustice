//! When an amending act's provisions take effect.

use std::sync::LazyLock;

use jiff::civil::Date;
use jiff::ToSpan;
use regex::Regex;

use crate::act::ActArticle;
use crate::refs::{self, DATE};
use crate::simplify::simplify;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    Act,
    /// The act but the articles its exception names.
    ActExcept(Vec<String>),
    Articles(Vec<String>),
    /// The articles a clause leaves out after its start (« entrent en vigueur
    /// le …, à l'exception du 2° de l'article 4 »), whose own start it may give.
    Excepted(Vec<String>),
    /// Provisions the act names otherwise than by article: its titles, their
    /// subject matter, a list that follows.
    Unlisted,
    Parts {
        article: String,
        parts: Vec<String>,
    },
    /// Numbered items of an article of the act (« du 1° de l'article 2 »).
    Items {
        article: String,
        items: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum When {
    On(Date),
    MonthsAfterPublication(u32),
    MonthsAfterSignature(u32),
    DayAfterPublication,
    /// « six mois après sa publication ».
    MonthsFromPublication(i64),
    Publication,
    Signature,
    /// Left to a later act: the provision's start is not known.
    Later,
    /// A start the grammar does not read (« en même temps que la partie
    /// législative »): not known either.
    Unread,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Clause {
    scope: Scope,
    when: When,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Default {
    DayAfterPublication,
    Publication,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Received(Date),
    Computed(Date),
    Unknown,
}

#[derive(Clone, Debug)]
pub struct InForce {
    clauses: Vec<Clause>,
    /// Whether the act's own articles were read, not only those it annexes.
    own: bool,
    /// A budget act's year (« loi de finances pour 2013 »), whose first day
    /// its provisions apply from.
    budget_year: Option<i16>,
}

static VERB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"entre(?:nt|ront|ra)?\s+(?:\w+\s+)?en\s+vigueur|prend(?:ront|ra|nent)?\s+effet|(?:est|sont|sera|seront)\s+applicables?\s*(?:,[^,;]*,\s*)?(?:a compter|a partir|(?:le|au)\s+(?:\d|premier|lendemain|plus tard))|s'appliqu(?:e|ent|era|eront)\s+(?:a compter|a partir)").unwrap()
});
static ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"\b(?:le|du|au|compter du|partir du)\s+{DATE}")).unwrap()
});
static MONTHS_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"premier jour du (?:(\w+(?:-\w+)?) )?mois (?:suivant|qui suit)(?:\s+(?:celui de\s+)?(?:la date de\s+)?(?:sa|leur|la)\s+(publication|promulgation))?").unwrap()
});
static DAY_AFTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\blendemain (?:du jour )?de (?:sa|leur|la) publication").unwrap()
});
/// The publication of another act than this one (« suivant la publication du décret … »).
static OF_ANOTHER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:au journal officiel(?: de la republique francaise)?\s+)?(?:du decret|des decrets|de l'arrete|des arretes|de l'ordonnance|du reglement|de la loi|des textes|d'un|d'une|du traite)\b").unwrap()
});
/// A date that is a text's, in its reference (« la loi n° 2025-127 du 14 février 2025 »).
static REFERENCE_BEFORE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\bn°\s*|\bno\s+|\bn\.\s*)[\w\-/.]+\s*$|\b(?:loi|decret|ordonnance|arrete|directive|reglement|code|convention|accord)\s*$").unwrap()
});
static AT_LATEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bau plus tard\s*,?\s*$").unwrap());
/// An article of another text, which the act's own provisions do not number.
static OTHER_TEXT_ARTICLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\barticles?\b[^,;]*\b(?:du code|de la loi|du decret|de l'ordonnance|du meme code|dudit code|de la meme loi)\b").unwrap()
});
static ARTICLE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\barticles?\b").unwrap());
static ITEM_OR_LETTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d+\s?°|\b(?:du|le|les|des|au|aux|et)\s+[a-h]\)?(?:\s+(?:du|de|et)\b|,)").unwrap()
});
static LETTER_UNIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:du|le|les|des|au|aux|et)\s+[a-h]\)?(?:\s+(?:du|de|et)\b|,)").unwrap()
});
static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d+)\s?°(?:\s+(bis|ter|quater))?(?:\s+a\s+(\d+)\s?°)?").unwrap()
});
static ROMAN_UNIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:du|le|les|des|au|aux|et|,)\s+[ivx]+\b").unwrap());
static LATER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"date fixee par|dates fixees par|une date qui sera fixee|des dates fixees").unwrap()
});
static PUBLICATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:des|a la date de|le jour de)\s+(?:sa|leur)\s+publication|immediatement|publication par voie radiodiffusee").unwrap()
});
static SIGNATURE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:date de (?:sa|leur) )?signature").unwrap());
static WHOLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:presente (?:loi|ordonnance|deliberation)|present (?:decret|arrete|texte))\b|^les autres dispositions\b")
        .unwrap()
});
static THIS_ARTICLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:le present article|du present article)\b").unwrap());
static PARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:les dispositions (?:du|des)\s+|le\s+|les\s+)((?:[ivx]+)(?:\s*(?:,|et|a)\s*[ivx]+)*)\b").unwrap()
});
static ROMAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[ivx]+\b").unwrap());
static MONTHS_FROM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(\d+|un|deux|trois|quatre|cinq|six|sept|huit|neuf|dix|onze|douze|dix-huit|vingt-quatre) (mois|ans?) (?:apres|a compter de|suivant) (?:(?:sa|leur) |la (?:date de (?:sa |leur )?)?)publication").unwrap()
});
static EXCEPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\ba l'exception d|\bsauf\b").unwrap());
/// A reserve opening the clause, before the subject it leaves the rest to
/// (« Sous réserve des articles 6 et 7, les dispositions de la présente ordonnance »).
static EXCEPTED_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bqui\s+(?:entre(?:nt|ront|ra)?|prend(?:nent|ront|ra)?)\b").unwrap()
});
static DIVISION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:titres?|chapitres?|sections?|sous-sections?|livres?)\s+(?:[ivxlc]+|\d+|premier|ier)\b").unwrap()
});
static LABEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z]\s*\.\s*-?\s*").unwrap());
/// A journal's notice on the act (« Entrée en vigueur : le texte entre en vigueur … »).
static NOTICE_SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|:\s*)(?:le texte|le decret|l'arrete|la loi|l'ordonnance)\s*$").unwrap()
});
/// Provisions the act names by their subject matter (« les dispositions relatives à la formation »).
static BY_MATTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:relatives?|relatifs?|concernant|portant sur|en tant qu)\b|\bdispositions\b.*\bqui\b",
    )
    .unwrap()
});
/// A start for the cases a condition names, not for the provisions.
static CONDITION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\blorsqu").unwrap());
static RESERVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^sous reserve (?:de|des|du)\b.*,\s*").unwrap());

fn cardinal(s: &str) -> Option<i64> {
    const WORDS: [&str; 12] = [
        "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "onze",
        "douze",
    ];
    match s {
        "dix-huit" => Some(18),
        "vingt-quatre" => Some(24),
        _ => s
            .parse()
            .ok()
            .or_else(|| WORDS.iter().position(|w| *w == s).map(|i| i as i64 + 1)),
    }
}

/// A simplified text cut at its stops, not at an abbreviation's (« l. 1434-1 », « art. 4 »).
fn sentences(text: &str) -> Vec<&str> {
    static ABBREVIATED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|[^\p{L}])(?:[a-z]|art|no|al)$").unwrap());
    let mut out = Vec::new();
    let mut from = 0;
    for (i, c) in text.char_indices() {
        let stop = match c {
            ';' | '\n' => true,
            '.' => !ABBREVIATED.is_match(&text[from..i]),
            _ => false,
        };
        if stop {
            out.push(&text[from..i]);
            from = i + 1;
        }
    }
    out.push(&text[from..]);
    out.retain(|s| !s.trim().is_empty());
    out
}

/// The start a clause gives after its verb: the first one it states.
fn when(rest: &str) -> When {
    let mut found: Vec<(usize, When)> = Vec::new();
    if let Some(m) = LATER.find(rest) {
        found.push((m.start(), When::Later));
    }
    for c in ON.captures_iter(rest) {
        let m = c.get(0).unwrap();
        let before = &rest[..m.start()];
        if REFERENCE_BEFORE.is_match(before) {
            continue;
        }
        if let Some(d) = refs::date_of(&c[1], &c[2], &c[3]) {
            let w = match AT_LATEST.is_match(before) {
                true => When::Later,
                false => When::On(d),
            };
            found.push((m.start(), w));
        }
        break;
    }
    let own = |m: regex::Match| !OF_ANOTHER.is_match(&rest[m.end()..]);
    if let Some(c) = MONTHS_AFTER.captures(rest) {
        let m = c.get(0).unwrap();
        let rank = c
            .get(1)
            .map_or(Some(refs::Rank::Nth(1)), |r| refs::rank(r.as_str()));
        let w = match (rank, c.get(2).map(|x| x.as_str())) {
            (_, _) if !own(m) => When::Later,
            (Some(refs::Rank::Nth(n)), Some("promulgation")) => When::MonthsAfterSignature(n),
            (Some(refs::Rank::Nth(n)), _) => When::MonthsAfterPublication(n),
            _ => When::Unread,
        };
        found.push((m.start(), w));
    }
    if let Some(c) = MONTHS_FROM.captures(rest) {
        let m = c.get(0).unwrap();
        let per = if &c[2] == "mois" { 1 } else { 12 };
        let w = match cardinal(&c[1]) {
            Some(n) if own(m) => When::MonthsFromPublication(n * per),
            _ => When::Later,
        };
        found.push((m.start(), w));
    }
    if let Some(m) = DAY_AFTER.find(rest) {
        let w = match own(m) {
            true => When::DayAfterPublication,
            false => When::Later,
        };
        found.push((m.start(), w));
    }
    if let Some(m) = PUBLICATION.find(rest) {
        found.push((m.start(), When::Publication));
    }
    if let Some(m) = SIGNATURE.find(rest) {
        found.push((m.start(), When::Signature));
    }
    found
        .into_iter()
        .min_by_key(|(at, _)| *at)
        .map_or(When::Unread, |(_, w)| w)
}

impl InForce {
    pub fn read(articles: &[ActArticle]) -> Self {
        let mut clauses = Vec::new();
        for a in articles {
            let notice = matches!(a.num, "notice" | "visas");
            // A quoted line is the new text the act writes, not its own clause.
            let own: Vec<&str> = a
                .text
                .lines()
                .filter(|l| !l.trim_start().starts_with(['«', '"', '\u{201c}', '<']))
                .collect();
            let text = simplify(&own.join("\n"));
            for s in sentences(&text) {
                let Some(verb) = VERB.find(s) else { continue };
                let subject = s[..verb.start()].trim_start_matches(|c: char| !c.is_alphanumeric());
                let subject = &subject[LABEL.find(subject).map_or(0, |m| m.end())..];
                let (reserved, subject) = match RESERVE.find(subject) {
                    Some(m) => (
                        refs::articles(m.as_str())
                            .into_iter()
                            .filter_map(|(_, k)| k.ok())
                            .flatten()
                            .collect(),
                        &subject[m.end()..],
                    ),
                    None => (Vec::new(), subject),
                };
                let rest = &s[verb.start()..];
                let mut when = when(rest);
                let own_parts = PARTS
                    .captures(subject)
                    .filter(|_| THIS_ARTICLE.is_match(subject) || !subject.contains("article"));
                // « L'article 71, à l'exception des IV et VIII, … » excepts parts of the articles it lists.
                let listed_before = EXCEPT
                    .find(subject)
                    .is_some_and(|m| !refs::articles(&subject[..m.start()]).is_empty());
                let except = EXCEPT.find(subject).filter(|_| !listed_before).map(|m| {
                    refs::articles(&subject[m.start()..])
                        .into_iter()
                        .filter_map(|(_, k)| k.ok())
                        .flatten()
                        .collect::<Vec<_>>()
                });
                let named: Vec<String> = refs::articles(subject)
                    .into_iter()
                    .filter_map(|(_, k)| k.ok())
                    .flatten()
                    .collect();
                // The units before the first article named are that article's.
                let units = ARTICLE_WORD
                    .find(subject)
                    .map_or("", |m| &subject[..m.start()]);
                if except.as_ref().is_some_and(|k| k.is_empty()) {
                    // An exception of units the grammar does not read leaves the start unknown.
                    when = When::Unread;
                }
                if !(OTHER_TEXT_ARTICLE.is_match(subject)
                    || CONDITION.is_match(rest)
                    || EXCEPT.is_match(subject))
                {
                    if let Some(groups) = items_of_articles(subject) {
                        for (article, items) in groups {
                            clauses.push(Clause {
                                scope: Scope::Items { article, items },
                                when: when.clone(),
                            });
                        }
                        continue;
                    }
                }
                let (scope, when) =
                    if OTHER_TEXT_ARTICLE.is_match(subject) || CONDITION.is_match(rest) {
                        continue;
                    } else if let Some(keys) = except.filter(|k| !k.is_empty()) {
                        // « à l'exception de l'article 4, qui entre en vigueur le … » dates the exception.
                        match subject.trim_end().ends_with(" qui") {
                            true => (Scope::Articles(keys), when),
                            false => (Scope::ActExcept(keys), when),
                        }
                    } else if listed_before {
                        (Scope::Articles(named), When::Unread)
                    } else if let Some(c) = own_parts {
                        let parts = ROMAN
                            .find_iter(&c[1])
                            .map(|m| m.as_str().to_uppercase())
                            .collect();
                        (
                            Scope::Parts {
                                article: refs::article_key(a.num),
                                parts,
                            },
                            when,
                        )
                    } else if THIS_ARTICLE.is_match(subject) {
                        (Scope::Articles(vec![refs::article_key(a.num)]), when)
                    } else if !named.is_empty() && ITEM_OR_LETTER.is_match(units) {
                        // Items of the article, which an instruction's place does not name.
                        (Scope::Articles(named), When::Unread)
                    } else if named.len() == 1 && ROMAN_UNIT.is_match(units) {
                        let parts = ROMAN
                            .find_iter(units)
                            .map(|m| m.as_str().to_uppercase())
                            .collect();
                        (
                            Scope::Parts {
                                article: named[0].clone(),
                                parts,
                            },
                            when,
                        )
                    } else if !named.is_empty() {
                        (Scope::Articles(named), when)
                    } else if DIVISION.is_match(subject)
                        || (WHOLE.is_match(subject) && BY_MATTER.is_match(subject))
                        || (subject.trim().is_empty() && rest.trim_end().ends_with(':'))
                    {
                        (Scope::Unlisted, when)
                    } else if !reserved.is_empty() && WHOLE.is_match(subject) {
                        (Scope::ActExcept(reserved), when)
                    } else if WHOLE.is_match(subject)
                        || subject.trim().is_empty()
                        || (notice && NOTICE_SUBJECT.is_match(subject))
                    {
                        (Scope::Act, when)
                    } else {
                        continue;
                    };
                if let Some(m) = EXCEPT.find(rest) {
                    let tail = &rest[m.start()..];
                    let keys: Vec<String> = refs::articles(tail)
                        .into_iter()
                        .filter_map(|(_, k)| k.ok())
                        .flatten()
                        .collect();
                    if !keys.is_empty() && !OTHER_TEXT_ARTICLE.is_match(tail) {
                        let at = EXCEPTED_START.find(tail);
                        let own = at.map_or(When::Unread, |v| self::when(&tail[v.end()..]));
                        match items_of_articles(&tail[..at.map_or(tail.len(), |v| v.start())]) {
                            Some(groups) => {
                                for (article, items) in groups {
                                    clauses.push(Clause {
                                        scope: Scope::Items { article, items },
                                        when: own.clone(),
                                    });
                                }
                            }
                            None => clauses.push(Clause {
                                scope: Scope::Excepted(keys),
                                when: own,
                            }),
                        }
                    }
                }
                clauses.push(Clause { scope, when });
            }
        }
        InForce {
            clauses,
            own: articles.iter().any(|a| {
                a.num.starts_with(|c: char| c.is_ascii_digit())
                    || matches!(a.num, "unique" | "premier" | "visas" | "notice")
            }),
            budget_year: None,
        }
    }

    pub fn titled(mut self, title: &str) -> Self {
        static BUDGET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\bloi\b.*\bde finances pour (?:l'annee )?(\d{4})\b").unwrap()
        });
        let t = simplify(title);
        if !t.contains("rectificative") {
            self.budget_year = BUDGET.captures(&t).and_then(|c| c[1].parse().ok());
        }
        self
    }

    /// The narrowest clause wins: a part of the article, the article, the act;
    /// provisions named otherwise leave the act's start unknown when theirs differs.
    pub fn start(
        &self,
        article: &str,
        part: Option<&str>,
        item: Option<&str>,
        published: Option<Date>,
        signed: Option<Date>,
        default: Default,
    ) -> Start {
        if !self.own {
            return Start::Unknown;
        }
        let key = refs::article_key(article);
        let rank = |c: &Clause| match &c.scope {
            Scope::Parts { article: a, parts }
                if *a == key && part.is_some_and(|p| parts.iter().any(|x| x == p)) =>
            {
                Some(0)
            }
            Scope::Items { article: a, items }
                if *a == key && item.is_some_and(|i| items.iter().any(|x| x == i)) =>
            {
                Some(0)
            }
            Scope::Excepted(keys) if keys.contains(&key) => Some(1),
            Scope::Articles(keys) if keys.contains(&key) => Some(2),
            Scope::Act => Some(3),
            Scope::ActExcept(keys) if !keys.contains(&key) => Some(3),
            _ => None,
        };
        let best = self
            .clauses
            .iter()
            .filter_map(|c| rank(c).map(|r| (r, c)))
            .min_by_key(|(r, _)| *r);
        let budget = self
            .budget_year
            .filter(|y| published.is_some_and(|p| p.year() < *y))
            .and_then(|y| Date::new(y, 1, 1).ok());
        let start = match best {
            Some((_, c)) => on(&c.when, published, signed),
            None => match (budget, default, published) {
                (Some(first), _, _) => Start::Computed(first),
                (None, Default::DayAfterPublication, Some(p)) => {
                    p.tomorrow().map_or(Start::Unknown, Start::Computed)
                }
                (None, Default::Publication, Some(p)) => Start::Computed(p),
                (None, _, None) => signed.map_or(Start::Unknown, Start::Computed),
            },
        };
        let day = |s: Start| match s {
            Start::Received(d) | Start::Computed(d) => Some(d),
            Start::Unknown => None,
        };
        let unlisted = self.clauses.iter().filter(|c| c.scope == Scope::Unlisted);
        match best.is_none_or(|(r, _)| r == 3)
            && unlisted
                .into_iter()
                .any(|c| day(on(&c.when, published, signed)).is_none_or(|d| Some(d) != day(start)))
        {
            true => Start::Unknown,
            false => start,
        }
    }
}

/// « des 4° et 5° de l'article 1er et du 1° de l'article 2 »: the items before each article
/// named, when every one names its items and nothing finer or coarser.
fn items_of_articles(subject: &str) -> Option<Vec<(String, Vec<String>)>> {
    let named = refs::articles(subject);
    if named.is_empty() || ROMAN_UNIT.is_match(subject) || LETTER_UNIT.is_match(subject) {
        return None;
    }
    let mut from = 0;
    let mut out = Vec::new();
    for (at, keys) in named {
        let units = &subject[from..at];
        from = at;
        let [article] = keys.ok()?.try_into().ok()?;
        let mut items = Vec::new();
        for c in ITEM.captures_iter(units) {
            let first: u32 = c[1].parse().ok()?;
            match (c.get(2), c.get(3)) {
                (Some(latin), _) => items.push(format!("{first} {}", latin.as_str())),
                (None, Some(last)) => {
                    items.extend((first..=last.as_str().parse().ok()?).map(|n| n.to_string()))
                }
                (None, None) => items.push(first.to_string()),
            }
        }
        if items.is_empty() {
            return None;
        }
        out.push((article, items));
    }
    Some(out)
}

fn on(when: &When, published: Option<Date>, signed: Option<Date>) -> Start {
    match when {
        When::On(d) => Start::Received(*d),
        When::MonthsAfterPublication(n) => published
            .and_then(|p| p.first_of_month().checked_add((*n as i64).months()).ok())
            .map_or(Start::Unknown, Start::Received),
        When::MonthsAfterSignature(n) => signed
            .and_then(|p| p.first_of_month().checked_add((*n as i64).months()).ok())
            .map_or(Start::Unknown, Start::Received),
        When::DayAfterPublication => published
            .and_then(|p| p.tomorrow().ok())
            .map_or(Start::Unknown, Start::Received),
        When::MonthsFromPublication(n) => published
            .and_then(|p| p.checked_add(n.months()).ok())
            .map_or(Start::Unknown, Start::Received),
        When::Publication => published.map_or(Start::Unknown, Start::Received),
        When::Signature => signed.map_or(Start::Unknown, Start::Received),
        When::Later | When::Unread => Start::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn provisions_named_otherwise_only_block_a_start_that_differs() {
        let p = Some(d(2019, 7, 31));
        let fr = Default::DayAfterPublication;
        let read = |texts: &[&'static str]| {
            let arts: Vec<ActArticle> = texts
                .iter()
                .map(|t| ActArticle { num: "34", text: t })
                .collect();
            InForce::read(&arts)
        };
        let f = read(&["Le ministre de l'intérieur est chargé de l'exécution du présent décret, qui sera publié au Journal officiel de la République française et entrera en vigueur immédiatement."]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(2019, 7, 31))
        );
        let f = read(&[
            "Les dispositions du titre IV du livre IV de la présente partie relatives aux jugements par défaut sont applicables au tribunal contraventionnel.",
            "5° Les dispositions de la sous-section 1 du code de la construction et de l'habitation sont applicables à compter du 1er juillet 2012 lorsque les organismes collecteurs sont des organismes d'habitations à loyer modéré ;",
        ]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Computed(d(2019, 8, 1))
        );
        let f = read(&["I. - Entrent en vigueur le lendemain de la publication du présent décret :\n1° Les dispositions de l'article 33 ;"]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Computed(d(2019, 8, 1))
        );
        let f = read(&[
            "I. - Entrent en vigueur le lendemain de la publication du présent décret :\n1° Les dispositions de l'article 33 ;\nII. - Entrent en vigueur le 1er septembre 2019 :\n1° Les dispositions des articles 1er à 32 du présent décret.",
            "Les articles 3 et 4 entrent en vigueur le 1er janvier 2020.",
        ]);
        assert_eq!(f.start("2", None, None, p, None, fr), Start::Unknown);
        assert_eq!(
            f.start("4", None, None, p, None, fr),
            Start::Received(d(2020, 1, 1))
        );
        let f = read(&["I. - Les dispositions du titre II de la présente loi sont applicables à compter du 1er juillet 1995."]);
        assert_eq!(f.start("2", None, None, p, None, fr), Start::Unknown);
    }

    #[test]
    fn a_start_after_an_incise_or_for_the_rest_none_for_cases_or_without_the_acts_own_articles() {
        let p = Some(d(2018, 12, 5));
        let fr = Default::DayAfterPublication;
        let read = |texts: &[&'static str]| {
            let arts: Vec<ActArticle> = texts
                .iter()
                .map(|t| ActArticle { num: "20", text: t })
                .collect();
            InForce::read(&arts)
        };
        let f = read(&["I. - Les dispositions de la présente ordonnance s'appliquent aux marchés publics ainsi qu'aux contrats relevant de l'ordonnance n° 2015-899 du 23 juillet 2015 pour lesquels une consultation est engagée à compter du 1er avril 2019."]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Computed(d(2018, 12, 6))
        );
        let f = read(&["Les dispositions de la présente loi sont applicables, sous réserve de l'entrée en vigueur des dispositions relevant de la loi de finances, à compter du 1er janvier 2005."]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(2005, 1, 1))
        );
        let f = read(&[
            "L'article 3 entre en vigueur le 1er mai 1990.",
            "Les autres dispositions entreront en vigueur le 1er juillet 1990.",
        ]);
        assert_eq!(
            f.start("3", None, None, p, None, fr),
            Start::Received(d(1990, 5, 1))
        );
        assert_eq!(
            f.start("5", None, None, p, None, fr),
            Start::Received(d(1990, 7, 1))
        );
        let f = InForce::read(&[ActArticle {
            num: "r1111-1",
            text: "Le présent code s'applique aux employeurs de droit privé.",
        }]);
        assert_eq!(f.start("annexe", None, None, p, None, fr), Start::Unknown);
    }

    #[test]
    fn a_reserve_an_exception_after_the_start_and_the_journals_notice() {
        let p = Some(d(2021, 12, 5));
        let fr = Default::DayAfterPublication;
        let f = InForce::read(&[ActArticle {
            num: "11",
            text: "Sous réserve des dispositions des articles 6, 7 et 8, les dispositions de la présente ordonnance entrent en vigueur le 1er mars 2022.",
        }]);
        assert_eq!(
            f.start("annexe", None, None, p, None, fr),
            Start::Received(d(2022, 3, 1))
        );
        assert_eq!(
            f.start("7", None, None, p, None, fr),
            Start::Computed(d(2021, 12, 6))
        );
        let f = InForce::read(&[ActArticle {
            num: "7",
            text: "Les articles 1er à 6 de la présente ordonnance entrent en vigueur le 1er janvier 2016, à l'exception des dispositions du 1° de l'article 1er, du 1° de l'article 3 et du 2° de l'article 4.",
        }]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(2016, 1, 1))
        );
        assert_eq!(f.start("4", None, Some("2"), p, None, fr), Start::Unknown);
        assert_eq!(
            f.start("4", None, Some("1"), p, None, fr),
            Start::Received(d(2016, 1, 1))
        );
        let f = InForce::read(&[ActArticle {
            num: "notice",
            text: "Entrée en vigueur : le texte entre en vigueur le lendemain du jour de sa publication à l'exception des articles 1er et 2 qui entrent en vigueur le 1er janvier 2020.",
        }]);
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(2020, 1, 1))
        );
        assert_eq!(
            f.start("3", None, None, p, None, fr),
            Start::Received(d(2021, 12, 6))
        );
        let f = InForce::read(&[
            ActArticle {
                num: "55",
                text: "G.-Le I, à l'exception des B, C et F, s'applique à compter du 1er janvier 2024.",
            },
            ActArticle {
                num: "7",
                text: "I. - Les dispositions des titres Ier et II entrent en vigueur six mois à compter de la date de promulgation de la présente loi.",
            },
        ]);
        assert_eq!(f.start("55", Some("I"), None, p, None, fr), Start::Unknown);
        assert_eq!(f.start("3", None, None, p, None, fr), Start::Unknown);
        let f = InForce::read(&[ActArticle {
            num: "3",
            text: "I. ― Le présent décret entre en vigueur le premier jour du mois suivant celui de sa publication, à l'exception de l'article R. 313-1 du code de l'action sociale et des familles, qui entre en vigueur dès sa publication.",
        }]);
        assert_eq!(
            f.start("1", None, None, p, None, fr),
            Start::Received(d(2022, 1, 1))
        );
        for text in [
            "Entrée en vigueur : le décret entre en vigueur le lendemain de sa publication.\nEntrent toutefois en vigueur le 1er septembre 2014 :",
            "- les dispositions relatives à la formation du présent décret entrent en vigueur le 1er juillet 2016",
        ] {
            let f = InForce::read(&[ActArticle { num: "visas", text }]);
            assert_eq!(f.start("1", None, None, p, None, fr), Start::Unknown, "{text}");
        }
    }

    #[test]
    fn the_narrowest_clause_wins() {
        let arts = [
            ActArticle { num: "1", text: "I.-Le code est ainsi modifié.\nII.-Le I entre en vigueur le 1er janvier 2017." },
            ActArticle { num: "2", text: "L'article 3 du code est abrogé." },
            ActArticle {
                num: "9",
                text: "Les articles 2 et 4 entrent en vigueur le premier jour du sixième mois suivant la publication de la présente loi.",
            },
            ActArticle {
                num: "10",
                text: "L'article 7 entre en vigueur à une date fixée par décret en Conseil d'Etat, et au plus tard le 1er janvier 2019.",
            },
        ];
        let f = InForce::read(&arts);
        let p = Some(d(2016, 11, 19));
        let fr = Default::DayAfterPublication;
        assert_eq!(
            f.start("1", Some("I"), None, p, None, fr),
            Start::Received(d(2017, 1, 1))
        );
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(2017, 5, 1))
        );
        assert_eq!(f.start("7", None, None, p, None, fr), Start::Unknown);
        assert_eq!(
            f.start("5", None, None, p, None, fr),
            Start::Computed(d(2016, 11, 20))
        );
    }

    #[test]
    fn the_provisions_of_the_act_and_an_applying_article() {
        let arts = [
            ActArticle {
                num: "4",
                text: "Les dispositions du présent décret entrent en vigueur le 1er mars 1999.",
            },
            ActArticle {
                num: "6",
                text: "Le présent article s'applique à compter du 1er janvier 2005.",
            },
        ];
        let f = InForce::read(&arts);
        let p = Some(d(1998, 12, 9));
        let fr = Default::DayAfterPublication;
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Received(d(1999, 3, 1))
        );
        assert_eq!(
            f.start("6", None, None, p, None, fr),
            Start::Received(d(2005, 1, 1))
        );
    }

    #[test]
    fn an_exception_a_delay_and_a_start_not_read() {
        let arts = [
            ActArticle {
                num: "6",
                text: "A l'exception de l'article 2, les dispositions du présent décret entrent en vigueur le 1er juillet 2014.",
            },
            ActArticle {
                num: "7",
                text: "L'article 4 entre en vigueur six mois après sa publication au Journal officiel.",
            },
            ActArticle {
                num: "8",
                text: "L'article 5 entre en vigueur en même temps que la partie législative du code du travail.\n« Art. L. 9. - Le pacte prend effet le 1er mars 2015. »",
            },
        ];
        let f = InForce::read(&arts);
        let p = Some(d(2014, 6, 22));
        let fr = Default::DayAfterPublication;
        assert_eq!(
            f.start("3", None, None, p, None, fr),
            Start::Received(d(2014, 7, 1))
        );
        assert_eq!(
            f.start("2", None, None, p, None, fr),
            Start::Computed(d(2014, 6, 23))
        );
        assert_eq!(
            f.start("4", None, None, p, None, fr),
            Start::Received(d(2014, 12, 22))
        );
        assert_eq!(f.start("5", None, None, p, None, fr), Start::Unknown);
        assert_eq!(f.clauses.len(), 3);
        let f = InForce::read(&[ActArticle {
            num: "43",
            text: "III. - Les dispositions du présent article entrent en vigueur un an après la date de publication de la présente loi.",
        }]);
        assert_eq!(
            f.start("43", None, None, p, None, fr),
            Start::Received(d(2015, 6, 22))
        );
        let f = InForce::read(&[ActArticle {
            num: "109",
            text: "VI. - L'article 71, à l'exception des IV, VIII, XI, XIII et XIX, les I à III de l'article 73, les articles 74, 80, 81 et 82 ainsi que les XIII à XV de l'article 85 entrent en vigueur un an après la publication de la présente loi.",
        }]);
        assert_eq!(
            f.start("10", None, None, p, None, fr),
            Start::Computed(d(2014, 6, 23))
        );
        assert_eq!(f.start("71", None, None, p, None, fr), Start::Unknown);
        let f = InForce::read(&[ActArticle {
            num: "52",
            text: "Les dispositions de la présente ordonnance entrent en vigueur le lendemain de la publication au Journal officiel de la République française du décret en Conseil d'Etat relatif à la partie réglementaire du code des juridictions financières, et au plus tard le 1er juillet 2017.",
        }]);
        assert_eq!(f.start("28", None, None, p, None, fr), Start::Unknown);
        let f = InForce::read(&[ActArticle {
            num: "47",
            text: "I. - A l'exception de l'abrogation prévue par le 2° de l'article 39, qui ne peut prendre effet avant l'entrée en vigueur des dispositions réglementaires nécessaires à l'application de la présente loi, celle-ci entre en vigueur le 1er janvier 2015.",
        }]);
        assert_eq!(
            f.start("29", None, Some("38"), p, None, fr),
            Start::Received(d(2015, 1, 1))
        );
    }

    #[test]
    fn the_first_start_stated_and_never_another_texts() {
        let read = |text: &'static str| InForce::read(&[ActArticle { num: "26", text }]);
        let fr = Default::DayAfterPublication;
        let p = Some(d(2011, 4, 15));
        let f = read("La présente loi entre en vigueur le premier jour du deuxième mois suivant sa publication au Journal officiel et au plus tard le 1er juillet 2011.");
        assert_eq!(
            f.start("18", None, None, p, None, fr),
            Start::Received(d(2011, 6, 1))
        );
        let f = read("Le présent décret entre en vigueur dans les conditions prévues au premier alinéa du IV de l'article 19 de la loi n° 2025-127 du 14 février 2025 de finances pour 2025.");
        assert_eq!(f.start("1", None, None, p, None, fr), Start::Unknown);
        let f = read("Entrée en vigueur : application immédiate à l'exception de l'article 4 relatif à la conduite d'une motocyclette légère qui entre en vigueur au 1er janvier 2011.");
        assert_eq!(
            f.start("4", None, None, p, None, fr),
            Start::Received(d(2011, 1, 1))
        );
        assert_eq!(
            f.start("12", None, None, p, None, fr),
            Start::Computed(d(2011, 4, 16))
        );
        let f = read("VIII.-A.-Les projets régionaux de santé prévus à l'article L. 1434-1 du code de la santé publique, dans sa rédaction résultant de la présente loi, entrent en vigueur au plus tard le 1er janvier 2018.");
        assert_eq!(
            f.start("114", None, None, p, None, fr),
            Start::Computed(d(2011, 4, 16))
        );
        let f = read(
            "2° Du 8° et du 12° de l'article 4 qui entrent en vigueur le 1er septembre 2022 ;",
        );
        assert_eq!(
            f.start("4", None, Some("12"), p, None, fr),
            Start::Received(d(2022, 9, 1))
        );
        assert_eq!(
            f.start("4", None, Some("1"), p, None, fr),
            Start::Computed(d(2011, 4, 16))
        );
        let f =
            read("Le I entre en vigueur le lendemain de la publication du décret mentionné au II.");
        assert_eq!(f.start("26", Some("I"), None, p, None, fr), Start::Unknown);
    }

    #[test]
    fn a_budget_act_applies_from_its_year() {
        let arts = [ActArticle {
            num: "51",
            text: "L'article L. 3211-21 du code est ainsi modifié.\nII. - Le présent article entre en vigueur le 1er juillet 2013.",
        }];
        let f = InForce::read(&arts)
            .titled("LOI n° 2012-1509 du 29 décembre 2012 de finances pour 2013 (1)");
        let p = Some(d(2012, 12, 30));
        let fr = Default::DayAfterPublication;
        assert_eq!(
            f.start("9", None, None, p, None, fr),
            Start::Computed(d(2013, 1, 1))
        );
        assert_eq!(
            f.start("51", None, None, p, None, fr),
            Start::Received(d(2013, 7, 1))
        );
        let f = InForce::read(&arts)
            .titled("LOI n° 2015-1786 du 29 décembre 2015 de finances rectificative pour 2015");
        assert_eq!(
            f.start("9", None, None, p, None, fr),
            Start::Computed(d(2012, 12, 31))
        );
    }

    #[test]
    fn a_malagasy_decree_in_force_on_broadcast() {
        let arts = [ActArticle {
            num: "4",
            text: "En raison de l'urgence, le présent décret entre immédiatement en vigueur dès qu'il aura reçu une publication par voie radiodiffusée.",
        }];
        let f = InForce::read(&arts);
        let start = f.start(
            "2",
            None,
            None,
            Some(d(2026, 5, 2)),
            Some(d(2026, 4, 28)),
            Default::Publication,
        );
        assert_eq!(start, Start::Received(d(2026, 5, 2)));
    }

    #[test]
    fn the_items_of_an_article_of_the_act_start_apart() {
        let p = Some(d(2014, 9, 14));
        let fr = Default::DayAfterPublication;
        let arts = [ActArticle {
            num: "3",
            text: "Les dispositions des 4° et 5° de l'article 1er et du 1° de l'article 2 du présent décret sont applicables à compter du 1er janvier 2015.",
        }];
        let f = InForce::read(&arts);
        let jan = Start::Received(d(2015, 1, 1));
        assert_eq!(f.start("2", None, Some("1"), p, None, fr), jan);
        assert_eq!(f.start("1", None, Some("5"), p, None, fr), jan);
        assert_eq!(
            f.start("2", None, Some("2"), p, None, fr),
            Start::Computed(d(2014, 9, 15))
        );
        assert_eq!(
            f.start("1", None, Some("3"), p, None, fr),
            Start::Computed(d(2014, 9, 15))
        );
        let arts = [ActArticle {
            num: "notice",
            text: "Entrée en vigueur : les dispositions du présent décret entrent en vigueur au lendemain de sa publication à l'exception des 4° et 5° de l'article 1er et du 1° de l'article 2 qui entrent en vigueur au 1er janvier 2015.",
        }];
        let f = InForce::read(&arts);
        assert_eq!(f.start("2", None, Some("1"), p, None, fr), jan);
        assert_eq!(
            f.start("2", None, Some("2"), p, None, fr),
            Start::Received(d(2014, 9, 15))
        );
        let arts = [ActArticle {
            num: "3",
            text: "Les 1° à 3° de l'article 2 entrent en vigueur le 1er janvier 2015.",
        }];
        assert_eq!(
            InForce::read(&arts).start("2", None, Some("2"), p, None, fr),
            jan
        );
        let arts = [ActArticle {
            num: "3",
            text:
                "Les dispositions du a du 1° de l'article 2 entrent en vigueur le 1er janvier 2015.",
        }];
        assert_eq!(
            InForce::read(&arts).start("2", None, Some("1"), p, None, fr),
            Start::Unknown
        );
    }
}
