//! A journal-only country's articles derived, act after act, from the acts
//! whose title amends them.

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;

use crate::act::{read_act, ActArticle, Instruction, Op, Stop};
use crate::apply::{apply_in_act, Shift};
use crate::in_force::{Default, InForce, Start};
use crate::refs::TextRef;
use crate::resolve::{is_pseudo, Index, Resolved};
use crate::simplify::{canonical, simplify};
use crate::wording::Wording;

/// Stamped on every state written: bump it when what is derived changes.
pub const DERIVER_VERSION: &str = "1";

pub struct Text<'a> {
    pub uid: &'a str,
    pub title: &'a str,
    pub published: Option<Date>,
    pub signed: Option<Date>,
}

/// An article's first version in the base.
pub struct Article<'a> {
    pub text_uid: &'a str,
    pub num_key: &'a str,
    pub text: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Wording(Wording),
    Repealed,
    /// The derivation ends: what the act does is not read or not applied.
    Stopped(String),
}

/// A state an act gives an article; the article's states follow in the
/// order of the acts.
#[derive(Clone, Debug)]
pub struct Derived {
    pub text_uid: String,
    pub num_key: String,
    pub start: Start,
    pub state: State,
    pub act_uid: String,
    pub act_article: String,
}

/// What befell an act or an instruction, for the dry run's counts.
pub struct Note<'a> {
    pub section: &'static str,
    pub key: String,
    pub act: &'a Text<'a>,
    pub instruction: Option<&'a Instruction>,
    /// The text the instruction resolves to, when it does.
    pub target: Option<&'a str>,
    pub article: Option<&'a str>,
}

static AMENDING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:modifi|complet|abrog|rempla)").unwrap());

/// An act whose title says it amends, completes, repeals or replaces.
pub fn amends(title: &str) -> bool {
    AMENDING.is_match(&simplify(title))
}

pub fn index(texts: &[Text]) -> Index {
    Index::new(texts.iter().map(|t| (t.uid, t.title, t.signed)))
}

fn group<'a>(articles: &'a [Article<'a>]) -> HashMap<&'a str, Vec<ActArticle<'a>>> {
    let mut by: HashMap<&str, Vec<ActArticle>> = HashMap::new();
    for x in articles {
        by.entry(x.text_uid).or_default().push(ActArticle {
            num: x.num_key,
            text: x.text,
        });
    }
    by
}

/// The texts the amending acts' instructions resolve to, the acts' own articles given.
pub fn targets(texts: &[Text], acts_articles: &[Article], index: &Index) -> BTreeSet<String> {
    let by_act = group(acts_articles);
    let mut out = BTreeSet::new();
    for t in texts.iter().filter(|t| amends(t.title)) {
        let Some(arts) = by_act.get(t.uid) else {
            continue;
        };
        for i in read_act(t.title, arts) {
            if let Some(Resolved::One(uid)) = i.target.text.as_ref().map(|x| index.resolve(x)) {
                out.insert(uid.to_string());
            }
        }
    }
    out
}

/// A title without the act's own number (« n° 2009-1079 », « n° 2020-1079 »).
fn stem(title: &str) -> String {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bn\s*°\s*[\w./-]+").unwrap());
    NUMBER
        .replacen(&simplify(title), 1, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn head(s: String) -> String {
    s.split(['(', ' ', '{'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// « est abrogé et remplacé par les dispositions suivantes », « est désormais rédigé »:
/// never « est modifié », which may keep what it does not quote.
static WORDED_ANEW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^:]*?(?:est|sont)\s+(?:(?:abrogee?s?\s+et\s+)?remplacee?s?\s+(?:par\s+(?:les|la)\s+dispositions?\s+suivantes?|comme suit|ainsi qu'il suit)|(?:desormais|ainsi|nouvellement)\s+redigee?s?)").unwrap()
});

pub fn op_kind(op: &Op) -> &'static str {
    match op {
        Op::Rewrite(_) => "rewrite",
        Op::Replace { .. } => "replace words",
        Op::InsertWords { .. } => "insert words",
        Op::DeleteWords(_) => "delete words",
        Op::RewriteEnd { .. } => "rewrite the end",
        Op::AppendWords(_) => "append words",
        Op::AppendPhrases(_) => "append phrase",
        Op::InsertPhraseAfter(_) => "insert phrase",
        Op::InsertParasAfter(_) | Op::InsertParasBefore(_) => "insert alinea",
        Op::InsertLabelled(_) => "insert item",
        Op::Delete => "delete unit",
        Op::CreateArticle(_) => "create article",
        Op::RepealArticle => "repeal article",
        Op::RepealText => "repeal text",
        Op::ReplacePassages(_) => "replace passages",
    }
}

/// The year a reference names: its date, else the year its number opens on
/// (« 2016-095 », « 61-689 ») or the one after the first group (« 2775/70 »).
pub fn named_year(t: &TextRef) -> Option<i16> {
    let TextRef::Act { number, date, .. } = t else {
        return None;
    };
    if let Some(d) = date {
        return Some(d.year());
    }
    let year = |s: &str| -> Option<i16> {
        let y: i16 = s.parse().ok()?;
        match s.len() {
            4 => (1890..=2030).contains(&y).then_some(y),
            2 => Some(if y > 30 { 1900 + y } else { 2000 + y }),
            _ => None,
        }
    };
    let groups: Vec<&str> = number
        .as_deref()?
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    match groups.as_slice() {
        [first, ..] if year(first).is_some() && first.len() == 4 => year(first),
        [first, _, ..] if first.len() == 2 => year(first),
        [_, second, ..] => year(second),
        _ => None,
    }
}

/// Every article's states, the acts taken in the order of their journal;
/// `articles` holds the acts' articles and the first version of their targets'.
pub fn derive<'a>(
    texts: &'a [Text<'a>],
    articles: &'a [Article<'a>],
    note: &mut dyn FnMut(Note<'_>),
) -> Vec<Derived> {
    let index = index(texts);
    let by_text = group(articles);
    let dated: HashMap<&str, Option<Date>> = texts.iter().map(|t| (t.uid, t.signed)).collect();
    let uids: BTreeSet<&'a str> = texts.iter().map(|t| t.uid).collect();
    let mut acts: Vec<&Text> = texts.iter().filter(|t| amends(t.title)).collect();
    acts.sort_by_key(|t| (t.published.or(t.signed), t.uid));
    let body = |uid: &str| -> Option<Vec<&str>> {
        Some(by_text.get(uid)?.iter().map(|a| a.text).collect())
    };
    let mut sharing: HashMap<Vec<&str>, Vec<&Text>> = HashMap::new();
    for &t in &acts {
        if let Some(b) = body(t.uid) {
            sharing.entry(b).or_default().push(t);
        }
    }
    let mut current: HashMap<(String, String), State> = HashMap::new();
    let mut out = Vec::new();
    for act in acts {
        let n = |section, key: &str| Note {
            section,
            key: key.to_string(),
            act,
            instruction: None,
            target: None,
            article: None,
        };
        note(n("acts", "with an amending title"));
        let Some(arts) = by_text.get(act.uid) else {
            note(n("acts", "no article in the base"));
            continue;
        };
        let mut ins = read_act(act.title, arts);
        if ins.is_empty() {
            note(n("acts", "no instruction read"));
            continue;
        }
        note(n("acts", "instructions read"));
        if let Some(group) = body(act.uid).map(|b| &sharing[&b]).filter(|g| g.len() > 1) {
            // Uids that differ by their number alone hold one act, read once.
            if group.iter().all(|t| stem(t.title) == stem(group[0].title)) {
                if group[0].uid != act.uid {
                    note(n("acts", "body read under another uid"));
                    continue;
                }
            } else {
                note(n("acts", "body shared with another act"));
                for i in &mut ins {
                    i.op = Err(Stop::SharedBody);
                }
            }
        }
        let forced = InForce::read(arts).titled(act.title);
        let start_of = |i: &Instruction| {
            forced.start(
                &i.in_article,
                i.in_part.as_deref(),
                i.in_item.as_deref(),
                act.published,
                act.signed,
                Default::Publication,
            )
        };
        // An article's states chain in the order they start, an instruction deferred applying last.
        ins.sort_by_key(|i| match start_of(i) {
            Start::Received(d) | Start::Computed(d) => (false, Some(d)),
            Start::Unknown => (true, None),
        });
        let mut shifts: HashMap<(String, String), Shift> = HashMap::new();
        for i in &ins {
            let n = |section, key: &str, target: Option<&'a str>| Note {
                section,
                key: key.to_string(),
                act,
                instruction: Some(i),
                target,
                article: None,
            };
            note(n("instructions", "read", None));
            let mut via = "";
            let target: &str = match i.target.text.as_ref().map(|x| {
                let (r, how) = index.resolve_via(x);
                via = how;
                (x, r)
            }) {
                None => {
                    note(n("targets", "no text named", None));
                    continue;
                }
                Some((
                    TextRef::Act {
                        number: Some(num), ..
                    },
                    _,
                )) if is_pseudo(num) => {
                    note(n("targets", "a journal reference, no act number", None));
                    continue;
                }
                Some((_, Resolved::One(uid))) if uid == act.uid => {
                    note(n("targets", "the act itself", None));
                    continue;
                }
                Some((_, Resolved::One(uid)))
                    if dated[uid].zip(act.signed).is_some_and(|(t, a)| t > a) =>
                {
                    note(n("targets", "a text the base dates after the act", None));
                    continue;
                }
                Some((_, Resolved::One(uid))) => uids.get(uid).copied().unwrap(),
                Some((x, Resolved::Several)) => {
                    let why = match x {
                        TextRef::Code(_) => "several texts, a code",
                        TextRef::Act {
                            number: Some(_), ..
                        } => "several texts, one number",
                        TextRef::Act { .. } => "several texts, one date",
                    };
                    note(n("targets", why, None));
                    continue;
                }
                Some((x, Resolved::None)) => {
                    let why = match named_year(x) {
                        Some(y) => format!("absent from the base, named {}0s", y / 10),
                        None => "absent from the base, no year named".to_string(),
                    };
                    note(n("targets", &why, None));
                    continue;
                }
            };
            note(n("targets", &format!("resolved {via}"), Some(target)));
            let start = start_of(i);
            let derived = |num_key: &str, state: State| Derived {
                text_uid: target.to_string(),
                num_key: num_key.to_string(),
                start,
                state,
                act_uid: act.uid.to_string(),
                act_article: i.in_article.clone(),
            };
            let op = match &i.op {
                Ok(op) => op,
                Err(stop) => {
                    let why = format!("stop {}", head(format!("{stop:?}")));
                    note(n("operations", &why, Some(target)));
                    for k in &i.target.articles {
                        let slot = (target.to_string(), k.clone());
                        if !matches!(current.get(&slot), Some(State::Stopped(_))) {
                            let s = State::Stopped(why.clone());
                            out.push(derived(k, s.clone()));
                            current.insert(slot, s);
                        }
                    }
                    continue;
                }
            };
            note(n("operations", op_kind(op), Some(target)));
            let keys: Vec<String> = match op {
                Op::RepealText => {
                    for x in by_text.get(target).into_iter().flatten() {
                        let slot = (target.to_string(), x.num.to_string());
                        if !matches!(current.get(&slot), Some(State::Stopped(_))) {
                            out.push(derived(x.num, State::Repealed));
                            current.insert(slot, State::Repealed);
                        }
                    }
                    note(n("outcomes", "text repealed", Some(target)));
                    continue;
                }
                _ if i.target.articles.is_empty() => {
                    note(n("outcomes", "no article named", Some(target)));
                    continue;
                }
                _ => i.target.articles.clone(),
            };
            // An article a head words anew whole no longer depends on the state a stop left.
            let restarts = i.target.paths.is_empty()
                && matches!(op, Op::Rewrite(_))
                && WORDED_ANEW.is_match(&simplify(&i.line));
            for k in keys {
                let slot = (target.to_string(), k.clone());
                let stopped = matches!(current.get(&slot), Some(State::Stopped(_)));
                let before = match current.get(&slot) {
                    Some(State::Stopped(_)) if restarts => None,
                    Some(State::Stopped(_)) => {
                        note(n("outcomes", "after a stop, left", Some(target)));
                        continue;
                    }
                    Some(State::Repealed) => None,
                    Some(State::Wording(w)) => Some(w.clone()),
                    None => by_text
                        .get(target)
                        .and_then(|v| v.iter().find(|x| x.num == k))
                        .map(|x| Wording::parse(&canonical(x.text))),
                };
                let next = match (op, before) {
                    (Op::CreateArticle(paras), _) => Ok(State::Wording(Wording {
                        paras: paras.clone(),
                    })),
                    (Op::RepealArticle, _) => Ok(State::Repealed),
                    (Op::Rewrite(paras), None) if stopped => Ok(State::Wording(Wording {
                        paras: paras.clone(),
                    })),
                    (_, None) => Err("article absent from the text".to_string()),
                    (op, Some(w)) => {
                        let mut shift = shifts.get(&slot).copied();
                        let next = apply_in_act(&w, &i.target, op, &mut shift);
                        if let Some(s) = shift {
                            shifts.insert(slot.clone(), s);
                        }
                        next.map(State::Wording)
                            .map_err(|f| format!("fail {}", head(format!("{f:?}"))))
                    }
                };
                let (key, state) = match next {
                    Ok(s) => ("state derived".to_string(), s),
                    Err(why) => (why.clone(), State::Stopped(why)),
                };
                note(Note {
                    article: Some(&k),
                    ..n("outcomes", &key, Some(target))
                });
                if matches!(state, State::Wording(_) | State::Repealed) {
                    note(n(
                        "starts",
                        match start {
                            Start::Received(_) => "received",
                            Start::Computed(_) => "computed",
                            Start::Unknown => "unknown",
                        },
                        Some(target),
                    ));
                }
                out.push(derived(&k, state.clone()));
                current.insert(slot, state);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_article_a_head_words_anew_whole_restarts_after_a_stop() {
        let d = |y, m| Date::new(y, m, 1).ok();
        let texts = [
            Text {
                uid: "XX/DECRET-2001-10",
                title: "Décret n° 2001-10 portant organisation du service",
                published: d(2001, 1),
                signed: d(2001, 1),
            },
            Text {
                uid: "XX/DECRET-2002-1",
                title: "Décret n° 2002-1 modifiant le décret n° 2001-10",
                published: d(2002, 1),
                signed: d(2002, 1),
            },
            Text {
                uid: "XX/DECRET-2003-1",
                title: "Décret n° 2003-1 modifiant le décret n° 2001-10",
                published: d(2003, 1),
                signed: d(2003, 1),
            },
            Text {
                uid: "XX/DECRET-2004-1",
                title: "Décret n° 2004-1 modifiant le décret n° 2001-10",
                published: d(2004, 1),
                signed: d(2004, 1),
            },
        ];
        let articles = [
            Article { text_uid: "XX/DECRET-2001-10", num_key: "1", text: "Le service comprend deux bureaux." },
            Article { text_uid: "XX/DECRET-2002-1", num_key: "1", text: "L'article 1er du décret n° 2001-10 est modifié comme suit :\n« Le service comprend … »" },
            Article { text_uid: "XX/DECRET-2003-1", num_key: "1", text: "L'article 1er du décret n° 2001-10 est modifié comme suit :\n« Le service comprend trois bureaux. »" },
            Article { text_uid: "XX/DECRET-2004-1", num_key: "1", text: "L'article 1er du décret n° 2001-10 est abrogé et remplacé par les dispositions suivantes :\n« Le service comprend quatre bureaux. »" },
        ];
        let got: Vec<(String, State)> = derive(&texts, &articles, &mut |_| {})
            .into_iter()
            .map(|d| (d.act_uid, d.state))
            .collect();
        assert_eq!(got.len(), 2);
        assert!(matches!(&got[0], (a, State::Stopped(_)) if a == "XX/DECRET-2002-1"));
        assert_eq!(
            got[1],
            (
                "XX/DECRET-2004-1".to_string(),
                State::Wording(Wording {
                    paras: vec!["Le service comprend quatre bureaux.".into()]
                })
            )
        );
    }

    #[test]
    fn a_body_two_acts_carry_amends_for_neither() {
        let d = |y, m| Date::new(y, m, 1).ok();
        let text = |uid, title, y| Text {
            uid,
            title,
            published: d(y, 1),
            signed: d(y, 1),
        };
        let texts = [
            text(
                "XX/DECRET-71-860",
                "Décret n° 71-860 relatif au séjour des étrangers",
                1971,
            ),
            text(
                "XX/DECRET-2023-463",
                "Décret n° 2023-463 modifiant le décret n° 71-860",
                2023,
            ),
            text(
                "XX/DECRET-2023-687",
                "Décret n° 2023-687 modifiant le décret n° 99-908",
                2023,
            ),
        ];
        let body = "L'article 2 du décret n° 71-860 est modifié ainsi qu'il suit :\n« Les visas sont délivrés à l'arrivée. »";
        let articles = [
            Article {
                text_uid: "XX/DECRET-71-860",
                num_key: "2",
                text: "Les visas sont délivrés par les consulats.",
            },
            Article {
                text_uid: "XX/DECRET-2023-463",
                num_key: "1",
                text: body,
            },
            Article {
                text_uid: "XX/DECRET-2023-687",
                num_key: "1",
                text: body,
            },
        ];
        let got = derive(&texts, &articles, &mut |_| {});
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].state, State::Stopped("stop SharedBody".into()));
        let texts = [
            text(
                "XX/DECRET-71-860",
                "Décret n° 71-860 relatif au séjour des étrangers",
                1971,
            ),
            text(
                "XX/DECRET-2023-463",
                "Décret n° 2023-463 du 3 juin 2023 modifiant le décret n° 71-860",
                2023,
            ),
            text(
                "XX/DECRET-2023-0463",
                "Décret n° 2023-0463 du 3 juin 2023 modifiant le décret n° 71-860",
                2023,
            ),
        ];
        let articles = [
            Article {
                text_uid: "XX/DECRET-71-860",
                num_key: "2",
                text: "Les visas sont délivrés par les consulats.",
            },
            Article {
                text_uid: "XX/DECRET-2023-463",
                num_key: "1",
                text: body,
            },
            Article {
                text_uid: "XX/DECRET-2023-0463",
                num_key: "1",
                text: body,
            },
        ];
        let got = derive(&texts, &articles, &mut |_| {});
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].act_uid, "XX/DECRET-2023-0463");
        assert!(matches!(got[0].state, State::Wording(_)));
    }
}
