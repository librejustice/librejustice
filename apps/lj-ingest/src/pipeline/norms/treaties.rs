//! A collection's treaties, Swiss, Union or Dutch, each matched to the `INTL` record the base holds
//! for the same instrument: the same signature day, and the same instrument named.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDate};
use lj_extract::instrument_mint::{derive_instrument, Derivation};
use lj_fold::fold;
use lj_norm::text_aliases::{self, TextAlias, TextAliasKind};
use lj_sources::coe::{CoeClient, CoeTreaty};
use lj_sources::eu_agreements::{Agreement, EuAgreementsClient};
use lj_sources::fedlex::{CompilationAct, ListedAct};
use lj_sources::gac::{GacClient, GacTreaty};
use lj_sources::legilux::LuTreaty;
use lj_sources::untc::{UnTreaty, UntcClient};
use lj_store::repository::TreatyRecord;
use regex::Regex;

use super::Target;

/// The uid prefix of a treaty only Switzerland's collection gives the base.
pub(super) const RS_PREFIX: &str = "INTL/RS-";
/// The uid prefix of an agreement only the Union's collection gives the base.
pub(super) const CELEX_PREFIX: &str = "INTL/CELEX-";
/// The uid prefix of a treaty only the Netherlands' collection gives the base.
pub(super) const BWB_PREFIX: &str = "INTL/BWBV";
/// The uid prefix of a treaty only the Council of Europe's series gives the base.
pub(super) const STCE_PREFIX: &str = "INTL/STCE-";
/// The uid prefix of a treaty only the UN Secretary-General's deposit gives the base.
pub(super) const MTDSG_PREFIX: &str = "INTL/MTDSG-";
/// The uid prefix of a treaty only Canada's treaty site gives the base.
pub(super) const GAC_PREFIX: &str = "INTL/GAC-";
/// The uid prefix of a treaty only Luxembourg's Mémorial gives the base.
pub(super) const LU_PREFIX: &str = "INTL/LU-";

/// The first five letters of the words every treaty title holds, in English or in French, and of
/// the months.
const COMMON: &[&str] = &[
    "accor", "agree", "amend", "annex", "april", "augus", "avril", "betwe", "conce", "conve",
    "decem", "ensem", "entre", "europ", "febru", "feder", "fevri", "gover", "inter", "janua",
    "janvi", "juill", "kingd", "march", "membe", "natio", "nethe", "novem", "octob", "parti",
    "proto", "relat", "repub", "royau", "septe", "signe", "trait", "treat",
];

/// An English title's head words, in the base's vocabulary of kinds.
const ENGLISH_KINDS: &[(&str, &str)] = &[
    ("agreement", "ACCORD"),
    ("amendment", "AMENDEMENT"),
    ("amendments", "AMENDEMENT"),
    ("arrangement", "ARRANGEMENT"),
    ("charter", "CHARTE"),
    ("code", "CODE"),
    ("constitution", "CONSTITUTION"),
    ("convention", "CONVENTION"),
    ("covenant", "PACTE"),
    ("declaration", "DECLARATION"),
    ("exchange", "ECHANGE"),
    ("memorandum", "MEMORANDUM"),
    ("protocol", "PROTOCOLE"),
    ("statute", "STATUT"),
    ("treaty", "TRAITE"),
];

/// Words that name neither the instrument nor what it rules: determiners, the parties' governments,
/// the months and the words of a signature.
const STOPS: &[&str] = &[
    "and",
    "aout",
    "aux",
    "avec",
    "avril",
    "ces",
    "concernant",
    "confederation",
    "conseil",
    "dans",
    "decembre",
    "des",
    "entre",
    "etat",
    "etats",
    "faite",
    "faits",
    "fevrier",
    "federal",
    "federale",
    "france",
    "francais",
    "francaise",
    "gouvernement",
    "janvier",
    "juillet",
    "juin",
    "les",
    "leur",
    "mai",
    "mars",
    "novembre",
    "octobre",
    "par",
    "part",
    "portant",
    "pour",
    "relatif",
    "relatifs",
    "relative",
    "relatives",
    "republique",
    "septembre",
    "signe",
    "signee",
    "signees",
    "signes",
    "sous",
    "suisse",
    "sur",
    "une",
];

/// A listed treaty and the record of another instrument of its day that the title rule reads as its own.
const DISTINCT: &[(&str, &str)] = &[
    (
        "GAC 103161",
        "INTL/AMENDEMENT-ANNEXES-CONVENTION-WASHINGTON-COMMERCE-1983",
    ),
    ("GAC 103902", "INTL/PROTOCOLE-ACCORD-TCHAD-1959"),
    (
        "GAC 104151",
        "INTL/TRAITE-PAIX-VERSAILLES-UNIS-AMERIQUE-1919",
    ),
    (
        "GAC 104493",
        "INTL/CONVENTION-AMELIORATION-SORT-BLESSES-MALADES-1929",
    ),
    (
        "GAC 104952",
        "INTL/PROTOCOLE-TRAITE-ATLANTIQUE-NORD-ACCESSION-2003",
    ),
    (
        "GAC 105307",
        "INTL/AMENDEMENT-ANNEXE-CONVENTION-CONTRE-DOPAGE-2010-2",
    ),
    ("0.742.403.12", "INTL/ANNEXE-COTIF-APPENDICE-G-VILNIUS-2015"),
    (
        "21999A0313(01)",
        "INTL/PROTOCOLE-ADDITIONNEL-ACCORD-COMMUNAUTE-EUROPEENNE-1998",
    ),
    ("BWBV0005620", "INTL/ANNEXE-COTIF-APPENDICE-G-VILNIUS-2015"),
    (
        "MTDSG XI-A-15",
        "INTL/CONVENTION-INTERNATIONALE-SECURITE-CONTENEURS-CSC-1972",
    ),
    (
        "MTDSG XI-B-15",
        "INTL/ACCORD-EUROPEEN-REGIME-CIRCULATION-PERSONNES-1957",
    ),
    (
        "LU ST1969014",
        "INTL/CONVENTION-INTERNATIONALE-INTERVENTION-HAUTE-MER-1969",
    ),
    (
        "LU ST1973001-1",
        "INTL/AMENDEMENT-ANNEXES-CONVENTION-WASHINGTON-COMMERCE-1983",
    ),
    ("LU ST1973008", "INTL/RS-0.192.110.942.9"),
    ("LU ST1973036", "INTL/RS-0.211.213.01"),
    (
        "LU ST1980011-2",
        "INTL/ANNEXE-COTIF-APPENDICE-G-VILNIUS-2015",
    ),
    (
        "LU ST1998065",
        "INTL/PROTOCOLE-ADDITIONNEL-ACCORD-COMMUNAUTE-EUROPEENNE-1998",
    ),
    (
        "LU ST2008048",
        "INTL/ACCORD-GRAND-DUCHE-LUXEMBOURG-COOPERATION-2008",
    ),
    ("LU ST2018027", "INTL/CELEX-22019A1114-01"),
    ("LU ST2018040", "INTL/CELEX-22019A1114-01"),
    ("LU ST2019031", "INTL/CELEX-22020A0612-01"),
];

/// Two titles name one instrument when they share at least two of their words and half of the
/// shorter one's, name the same kind of instrument, carry the same number when both carry one,
/// and list the same parties when both list them.
const SHARED: f64 = 0.5;

fn words(title: &str) -> HashSet<String> {
    fold(title)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 3 && !w.bytes().all(|b| b.is_ascii_digit()))
        .filter(|w| !STOPS.contains(w))
        .map(str::to_string)
        .collect()
}

static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(\d{1,2})(?:er)? (janvier|fevrier|mars|avril|mai|juin|juillet|aout|septembre|octobre|novembre|decembre) (\d{4})\b|\b(\d{2})-(\d{2})-(\d{4})\b").unwrap()
});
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

/// The day a title anchors its signature to, else the first day it names.
fn signed_in(title: &str) -> Option<NaiveDate> {
    let anchored = match derive_instrument(title) {
        Derivation::Mint(m) | Derivation::MintWhole(m) => m.signed,
        Derivation::Detag { .. } | Derivation::Review => None,
    };
    if let Some(day) = anchored.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()) {
        return Some(day);
    }
    let folded = fold(title);
    let c = DAY.captures(&folded)?;
    let (day, month, year) = match c.get(1) {
        Some(day) => (
            day.as_str(),
            MONTHS.iter().position(|m| *m == &c[2])? as u32 + 1,
            &c[3],
        ),
        None => (&c[4], c[5].parse().ok()?, &c[6]),
    };
    NaiveDate::from_ymd_opt(year.parse().ok()?, month, day.parse().ok()?)
}

/// The nature of a treaty its title gives, `TRAITE` when it names none of the vocabulary.
fn nature(title: &str) -> String {
    match derive_instrument(title) {
        Derivation::Mint(m) | Derivation::MintWhole(m) => m.nature,
        Derivation::Detag { .. } | Derivation::Review => "TRAITE".to_string(),
    }
}

static NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bn(?:°|º|o\.?)\s*(\d+)\b").unwrap());

/// The first kind an English title names among its first six words: `The Antarctic Treaty`.
fn english_kind(title: &str) -> Option<&'static str> {
    fold(title)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(6)
        .find_map(|word| {
            ENGLISH_KINDS
                .iter()
                .find(|(head, _)| *head == word)
                .map(|(_, kind)| *kind)
        })
}

/// The words an English or a French title names its kind by.
const KINDS: &[&str] = &[
    "accord",
    "act",
    "acte",
    "actes",
    "acts",
    "agreement",
    "amendement",
    "amendements",
    "amendment",
    "amendments",
    "arrangement",
    "avenant",
    "charte",
    "charter",
    "code",
    "constitution",
    "convention",
    "covenant",
    "declaration",
    "dispositions",
    "document",
    "echange",
    "entente",
    "exchange",
    "memorandum",
    "pacte",
    "protocol",
    "protocole",
    "reglement",
    "reglements",
    "regulation",
    "regulations",
    "rules",
    "statut",
    "statute",
    "statuts",
    "terms",
    "traite",
    "treaty",
    "undertaking",
    "understanding",
];

/// Whether an English or a French heading names a kind of instrument among its first six words,
/// as a title does and a letterhead does not: `EMBASSY OF THE UNITED STATES OF AMERICA`.
pub(super) fn names_kind(title: &str, language: &str) -> bool {
    !matches!(language, "en" | "fr")
        || fold(title)
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .take(6)
            .any(|w| KINDS.contains(&w))
}

/// A title's words, folded, for comparing two copies of one official wording.
fn wording(title: &str) -> String {
    fold(title)
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The first five letters of each word of five letters or more, which a title shares with its
/// translation: `anima` of animals and animaux.
fn stems(title: &str) -> HashSet<String> {
    fold(title)
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| w.len() >= 5)
        .map(|w| w[..5].to_string())
        .filter(|s| !COMMON.contains(&s.as_str()))
        .collect()
}

/// What a title says of its instrument: its words, its kind, the numbers it carries, the parties
/// of a bilateral one.
struct Name {
    words: HashSet<String>,
    stems: HashSet<String>,
    kind: Option<String>,
    numbers: HashSet<String>,
    parties: Option<BTreeSet<&'static str>>,
}

impl Name {
    fn new(title: &str, day: NaiveDate) -> Self {
        let date = jiff::civil::Date::new(day.year() as i16, day.month() as i8, day.day() as i8)
            .expect("a NaiveDate is a valid date");
        let folded = fold(title);
        let exchange = ["echange de", "echanges de"].iter().any(|e| {
            folded.contains(&format!("{e} lettres")) || folded.contains(&format!("{e} notes"))
        });
        let kind = match derive_instrument(title) {
            _ if exchange => Some("ECHANGE".to_string()),
            _ if folded.starts_with("lettre ") => Some("LETTRE".to_string()),
            Derivation::Mint(m) | Derivation::MintWhole(m) => Some(match m.nature.as_str() {
                "ECHANGE_LETTRES" | "ECHANGE_NOTES" | "LETTRE" => "ECHANGE".to_string(),
                _ => m.nature,
            }),
            Derivation::Detag { .. } | Derivation::Review => None,
        };
        Self {
            words: words(title),
            stems: stems(title),
            kind,
            numbers: NUMBER
                .captures_iter(&title.to_lowercase())
                .map(|c| c[1].to_string())
                .collect(),
            parties: lj_norm::treaty_parties::parties(title, &[], Some(date))
                .map(|p| p.into_iter().collect()),
        }
    }

    /// The share of the shorter name's words the other holds, when both name one instrument.
    fn score(&self, other: &Name) -> Option<f64> {
        if let (Some(a), Some(b)) = (&self.kind, &other.kind) {
            if a != b {
                return None;
            }
        }
        if !self.numbers.is_empty()
            && !other.numbers.is_empty()
            && self.numbers.is_disjoint(&other.numbers)
        {
            return None;
        }
        if let (Some(a), Some(b)) = (&self.parties, &other.parties) {
            if a != b {
                return None;
            }
        }
        let shared = self.words.intersection(&other.words).count();
        let score = shared as f64 / self.words.len().min(other.words.len()).max(1) as f64;
        (shared >= 2 && score >= SHARED).then_some(score)
    }

    /// Whether an English name and a French one may name one instrument: the French one lists no
    /// parties, and the kinds and numbers agree when both give them.
    fn alike_across(&self, other: &Name) -> bool {
        other.parties.is_none()
            && match (&self.kind, &other.kind) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
            && (self.numbers.is_empty()
                || other.numbers.is_empty()
                || !self.numbers.is_disjoint(&other.numbers))
    }
}

/// The records of the base by their signature day: their date, else the day their title anchors.
struct Records<'r> {
    by_day: HashMap<NaiveDate, Vec<(&'r TreatyRecord, Name)>>,
}

impl<'r> Records<'r> {
    fn new(records: impl Iterator<Item = &'r TreatyRecord>) -> Self {
        let mut by_day: HashMap<NaiveDate, Vec<_>> = HashMap::new();
        for r in records {
            if let Some(day) = r.date_texte.or_else(|| signed_in(&r.title)) {
                by_day
                    .entry(day)
                    .or_default()
                    .push((r, Name::new(&r.title, day)));
            }
        }
        Self { by_day }
    }

    /// The record of the instrument signed on `day` that `title` names, with its score; of two
    /// records alike, the one holding articles, then the first uid.
    fn best(&self, day: NaiveDate, title: &str) -> Option<(f64, &'r TreatyRecord)> {
        let named = Name::new(title, day);
        self.best_by(day, |name| named.score(name))
    }

    /// The record of the instrument signed on `day` an English `title` names: two stems shared,
    /// half of the shorter title's, or one when it is its day's only record of the same kind.
    fn best_across(&self, day: NaiveDate, title: &str) -> Option<(f64, &'r TreatyRecord)> {
        let mut named = Name::new(title, day);
        named.kind = english_kind(title).map(str::to_string);
        let alike: Vec<&Name> = self
            .by_day
            .get(&day)?
            .iter()
            .map(|(_, name)| name)
            .filter(|name| named.alike_across(name))
            .collect();
        let lone = named.kind.is_some() && alike.len() == 1 && alike[0].kind.is_some();
        self.best_by(day, |name| {
            if !named.alike_across(name) {
                return None;
            }
            let shared = named.stems.intersection(&name.stems).count();
            let score = shared as f64 / named.stems.len().min(name.stems.len()).max(1) as f64;
            (shared >= 2 && score >= SHARED || lone && shared >= 1).then_some(score)
        })
    }

    fn best_by(
        &self,
        day: NaiveDate,
        score: impl Fn(&Name) -> Option<f64>,
    ) -> Option<(f64, &'r TreatyRecord)> {
        self.by_day
            .get(&day)?
            .iter()
            .filter_map(|(r, name)| score(name).map(|s| (s, *r)))
            .max_by(|(a, ra), (b, rb)| {
                a.total_cmp(b)
                    .then(ra.articles.cmp(&rb.articles))
                    .then(rb.text_uid.cmp(&ra.text_uid))
            })
    }
}

/// Fedlex's impact types that change a text: modification, repeal, rectified by, modified by,
/// total revision.
const AMENDING: [&str; 5] = ["1", "2", "13", "14", "28"];
/// Words of an RO act's title that tell an amendment from an update of the parties' list, which
/// Fedlex types as a modification too.
const AMENDS: [&str; 10] = [
    "modifi",
    "amende",
    "revis",
    "rectifi",
    "abrog",
    "appendice",
    "annexe",
    "decision n",
    "protocole portant",
    "protocole modifiant",
];

/// The day a Swiss treaty's earliest consolidated wording, in force from `first`, applies from:
/// the day it entered into force for Switzerland, else the day of the last RO act on or before
/// `first` that may have amended it; `first` when such an act carries no day. An act that may
/// have amended it changes its text other than by its scope (`9`), or names an amendment.
pub(super) fn first_wording_day(
    first: NaiveDate,
    in_force: Option<NaiveDate>,
    acts: &[CompilationAct],
) -> NaiveDate {
    let Some(in_force) = in_force.filter(|d| *d < first) else {
        return first;
    };
    let mut last = in_force;
    for act in acts {
        let amending = act.kinds.iter().any(|k| AMENDING.contains(&k.as_str()))
            && (!act.kinds.iter().any(|k| k == "9")
                || act
                    .title
                    .as_deref()
                    .is_some_and(|t| AMENDS.iter().any(|w| fold(t).contains(w))));
        if !amending {
            continue;
        }
        let Some(day) = act
            .in_force
            .as_deref()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        else {
            return first;
        };
        if day <= first {
            last = last.max(day);
        }
    }
    last
}

/// The nature a treaty's title names in its language, `TRAITE` when it names none.
pub(super) fn titled_nature(title: &str, language: &str) -> String {
    match (language, english_kind(title)) {
        ("fr", _) => nature(title),
        ("en", Some("ECHANGE")) if fold(title).contains("notes") => "ECHANGE_NOTES".to_string(),
        ("en", Some("ECHANGE")) => "ECHANGE_LETTRES".to_string(),
        ("en", Some(kind)) => kind.to_string(),
        _ => "TRAITE".to_string(),
    }
}

/// The records of the base the Dutch treaties match as each is read: none of the collection's own,
/// and none another Dutch treaty named in an earlier run or in this one.
pub(super) struct BwbRecords<'r> {
    index: Records<'r>,
    own: HashSet<&'r str>,
    taken: HashSet<String>,
    /// The CELEX numbers of the agreements CELLAR gives each Dutch wording and day.
    agreements: HashMap<(String, NaiveDate), BTreeSet<String>>,
    /// The records by the CELEX numbers they carry.
    by_celex: HashMap<&'r str, &'r TreatyRecord>,
}

impl<'r> BwbRecords<'r> {
    /// `dutch` holds the Union's agreements with their Dutch titles.
    pub(super) fn new(records: &'r [TreatyRecord], dutch: &[Agreement]) -> Self {
        let named = |r: &TreatyRecord| r.numbers.iter().any(|n| n.starts_with("BWBV"));
        let others: Vec<&TreatyRecord> = records
            .iter()
            .filter(|r| !r.text_uid.starts_with(BWB_PREFIX) && !named(r))
            .collect();
        let mut agreements: HashMap<(String, NaiveDate), BTreeSet<String>> = HashMap::new();
        for a in dutch {
            if let Some(day) = a
                .signed
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            {
                agreements
                    .entry((wording(&a.title), day))
                    .or_default()
                    .insert(a.celex.clone());
            }
        }
        Self {
            by_celex: others
                .iter()
                .flat_map(|r| r.numbers.iter().map(move |n| (n.as_str(), *r)))
                .collect(),
            index: Records::new(others.into_iter()),
            own: records
                .iter()
                .filter(|r| r.text_uid.starts_with(BWB_PREFIX))
                .map(|r| r.text_uid.as_str())
                .collect(),
            taken: HashSet::new(),
            agreements,
        }
    }

    /// Whether the treaty's own record is in the base.
    pub(super) fn holds(&self, own: &str) -> bool {
        self.own.contains(own)
    }

    /// The record a treaty takes: the one holding the agreement CELLAR gives one of its Dutch
    /// titles and its day, its own record written or not; else, at its first read, by its French
    /// title, else its English one. `None` keeps its own.
    pub(super) fn record(
        &mut self,
        own: &str,
        day: NaiveDate,
        french: Option<&str>,
        english: Option<&str>,
        dutch: &[&str],
    ) -> Option<&'r TreatyRecord> {
        let r = match self.anchored(day, dutch) {
            Some(r) => r,
            None if self.own.contains(own) => return None,
            None => {
                let key = own.strip_prefix("INTL/").unwrap_or(own);
                match (french, english) {
                    (Some(title), _) => self.index.best(day, title),
                    (None, Some(title)) => self.index.best_across(day, title),
                    (None, None) => None,
                }
                .filter(|(_, r)| !DISTINCT.contains(&(key, r.text_uid.as_str())))?
                .1
            }
        };
        self.taken.insert(r.text_uid.clone()).then_some(r)
    }

    /// The record holding the one agreement CELLAR titles in the same Dutch words, signed that day.
    fn anchored(&self, day: NaiveDate, dutch: &[&str]) -> Option<&'r TreatyRecord> {
        let celex: BTreeSet<&String> = dutch
            .iter()
            .filter_map(|t| self.agreements.get(&(wording(t), day)))
            .flatten()
            .collect();
        match celex.len() {
            1 => self.by_celex.get(celex.first()?.as_str()).copied(),
            _ => None,
        }
    }
}

/// The record each Dutch treaty named in an earlier run by its BWB id, the one `text_aliases.tsv`
/// gives it first.
pub(super) fn bwb_claims(records: &[TreatyRecord]) -> HashMap<String, &str> {
    let others = || {
        records
            .iter()
            .filter(|r| !r.text_uid.starts_with(BWB_PREFIX))
    };
    let mut claims: HashMap<String, &str> = others()
        .flat_map(|r| {
            r.numbers
                .iter()
                .map(move |n| (n.clone(), r.text_uid.as_str()))
        })
        .filter(|(n, _)| n.starts_with("BWBV"))
        .collect();
    claims.extend(others().flat_map(|r| {
        text_aliases::of(&r.text_uid)
            .into_iter()
            .filter(|a| a.kind == TextAliasKind::Number && a.value.starts_with("BWBV"))
            .map(move |a| (a.value, r.text_uid.as_str()))
    }));
    claims
}

/// A treaty as its collection lists it: its key there, the uid it takes when no record names it,
/// its French title, the day it was signed, its page and its names.
struct Listed {
    key: String,
    own: String,
    title: String,
    signed: Option<NaiveDate>,
    url: String,
    aliases: Vec<TextAlias>,
    /// What a record's folded title names to be this treaty: a country's bilateral treaty names it.
    party: Option<&'static str>,
    /// The states the title names besides its collection's own, which a record naming states names alike.
    states: Option<BTreeSet<&'static str>>,
    /// The states a record's title names all of to be this treaty: a bilateral treaty's other party.
    parties: BTreeSet<&'static str>,
}

/// The treaties as targets: one the base holds keeps its record's uid, title and nature, the one
/// record carrying its key as a number in the base or in `text_aliases.tsv`, else the record naming
/// it best that no other treaty of its collection names by key, else its own uid.
fn targets(listed: Vec<Listed>, records: &[TreatyRecord], prefix: &str) -> Vec<Target> {
    let (own, others): (Vec<&TreatyRecord>, Vec<&TreatyRecord>) =
        records.iter().partition(|r| r.text_uid.starts_with(prefix));
    let own: HashSet<&str> = own.into_iter().map(|r| r.text_uid.as_str()).collect();
    let mut numbered: HashMap<String, Vec<&TreatyRecord>> = HashMap::new();
    let mut numbers_of: HashMap<&str, Vec<String>> = HashMap::new();
    for r in &others {
        let written = text_aliases::of(&r.text_uid)
            .into_iter()
            .filter(|a| a.kind == TextAliasKind::Number)
            .map(|a| a.value);
        for n in r.numbers.iter().cloned().chain(written) {
            let carriers = numbered.entry(n.clone()).or_default();
            if !carriers.iter().any(|c| c.text_uid == r.text_uid) {
                carriers.push(r);
            }
            numbers_of.entry(r.text_uid.as_str()).or_default().push(n);
        }
    }
    let named_by_another = |key: &str, r: &TreatyRecord| {
        key.split_once(' ').is_some_and(|(collection, _)| {
            numbers_of.get(r.text_uid.as_str()).is_some_and(|numbers| {
                numbers.iter().any(|n| {
                    n != key
                        && n.split_once(' ')
                            .is_some_and(|(theirs, _)| theirs == collection)
                })
            })
        })
    };
    let mut taken: HashSet<&str> = HashSet::new();
    let mut record_of: HashMap<usize, &TreatyRecord> = HashMap::new();
    for (i, l) in listed.iter().enumerate() {
        if let Some([r]) = numbered.get(l.key.as_str()).map(Vec::as_slice) {
            if taken.insert(r.text_uid.as_str()) {
                record_of.insert(i, r);
            }
        }
    }
    let index = Records::new(others.into_iter());
    let mut matched: Vec<(f64, usize, &TreatyRecord)> = listed
        .iter()
        .enumerate()
        .filter(|(i, l)| !record_of.contains_key(i) && !own.contains(l.own.as_str()))
        .filter_map(|(i, l)| {
            let day = l.signed.or_else(|| signed_in(&l.title))?;
            index
                .best(day, &l.title)
                .filter(|(_, r)| !DISTINCT.contains(&(l.key.as_str(), r.text_uid.as_str())))
                .filter(|(_, r)| !named_by_another(&l.key, r))
                .filter(|(_, r)| l.party.is_none_or(|p| fold(&r.title).contains(p)))
                .filter(|(_, r)| {
                    l.states.as_ref().is_none_or(|ours| {
                        let theirs = states(&r.title, "LU");
                        ours.is_empty() || theirs.is_empty() || *ours == theirs
                    })
                })
                .filter(|(_, r)| {
                    l.parties.is_empty()
                        || l.parties.is_subset(
                            &lj_norm::treaty_parties::states_named(&r.title)
                                .into_iter()
                                .collect(),
                        )
                })
                .map(|(score, r)| (score, i, r))
        })
        .collect();
    matched.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, i, r) in matched {
        if taken.insert(r.text_uid.as_str()) {
            record_of.insert(i, r);
        }
    }
    listed
        .into_iter()
        .enumerate()
        .map(|(i, l)| match record_of.get(&i) {
            Some(r) => Target {
                key: l.key,
                url: l.url,
                text_uid: r.text_uid.clone(),
                title: r.title.clone(),
                title_key: Some(r.title_key.clone()),
                nature: r.nature.clone(),
                current: None,
                justel: None,
                aliases: l.aliases,
            },
            None => Target {
                key: l.key,
                url: l.url,
                text_uid: l.own,
                nature: nature(&l.title),
                title: l.title,
                title_key: None,
                current: None,
                justel: None,
                aliases: l.aliases,
            },
        })
        .collect()
}

/// The Fedlex treaties as targets, `INTL/RS-<number>` when no record names one.
pub(super) fn fedlex_targets(
    acts: Vec<ListedAct>,
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = acts
        .into_iter()
        .filter(|a| selected(&a.rs))
        .filter_map(|act| {
            let title = act.titles.get("fr")?.0.trim().to_string();
            let mut aliases = vec![TextAlias::number(&act.rs)];
            for (lang, (title, short)) in &act.titles {
                aliases.extend(
                    short
                        .as_deref()
                        .map(|s| TextAlias::abbreviation(lang, s.trim())),
                );
                aliases.extend(text_aliases::in_title(lang, title));
            }
            Some(Listed {
                own: format!("{RS_PREFIX}{}", act.rs),
                signed: act
                    .signed
                    .as_deref()
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
                url: format!(
                    "{}/fr",
                    act.eli
                        .replace("fedlex.data.admin.ch", "www.fedlex.admin.ch")
                ),
                key: act.rs,
                title,
                aliases,
                party: None,
                states: None,
                parties: BTreeSet::new(),
            })
        })
        .collect();
    targets(listed, records, RS_PREFIX)
}

/// The Union's agreements as targets, `INTL/CELEX-<number>` when no record names one.
pub(super) fn eu_targets(
    agreements: Vec<Agreement>,
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = agreements
        .into_iter()
        .filter(|a| selected(&a.celex))
        .map(|a| Listed {
            own: celex_uid(&a.celex),
            signed: a
                .signed
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
            url: EuAgreementsClient::page_url(&a.celex),
            aliases: [
                vec![TextAlias::number(&a.celex)],
                text_aliases::in_title("fr", &a.title),
            ]
            .concat(),
            key: a.celex,
            title: a.title,
            party: None,
            states: None,
            parties: BTreeSet::new(),
        })
        .collect();
    targets(listed, records, CELEX_PREFIX)
}

/// The Council of Europe's treaties as targets keyed `STCE 108`, `INTL/STCE-108` when no record names one.
pub(super) fn coe_targets(
    treaties: Vec<CoeTreaty>,
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = treaties
        .into_iter()
        .map(|t| (coe_key(&t.number), t))
        .filter(|(key, _)| selected(key))
        .map(|(key, t)| {
            let mut aliases = vec![TextAlias::number(&key)];
            aliases.extend(t.common_name.as_deref().map(|n| TextAlias::title("fr", n)));
            aliases.extend(
                t.english_title
                    .as_deref()
                    .map(|n| TextAlias::title("en", n)),
            );
            Listed {
                own: format!("{STCE_PREFIX}{}", t.number),
                signed: t
                    .opened
                    .as_deref()
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
                url: CoeClient::page_url(&t.number),
                key,
                title: t.title,
                aliases,
                party: None,
                states: None,
                parties: BTreeSet::new(),
            }
        })
        .collect();
    targets(listed, records, STCE_PREFIX)
}

/// `STCE 108` for the series number `108`.
pub(super) fn coe_key(number: &str) -> String {
    format!("STCE {number}")
}

/// The treaties deposited with the UN as targets keyed `MTDSG IV-9`, `INTL/MTDSG-IV-9` when no
/// record names one.
pub(super) fn un_targets(
    treaties: &[UnTreaty],
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = treaties
        .iter()
        .map(|t| (un_key(&t.number), t))
        .filter(|(key, _)| selected(key))
        .map(|(key, t)| Listed {
            own: format!("{MTDSG_PREFIX}{}", t.number),
            signed: t
                .day
                .as_deref()
                .and_then(lj_core::dates::parse_date_fr)
                .and_then(|d| NaiveDate::parse_from_str(&d.to_string(), "%Y-%m-%d").ok()),
            url: UntcClient::page_url(t),
            aliases: vec![TextAlias::number(&key)],
            key,
            title: t.title.clone(),
            party: None,
            states: None,
            parties: BTreeSet::new(),
        })
        .collect();
    targets(listed, records, MTDSG_PREFIX)
}

pub(super) fn gac_targets(
    treaties: &[GacTreaty],
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = treaties
        .iter()
        .map(|t| (super::gac::key(t.id), t))
        .filter(|(key, _)| selected(key))
        .map(|(key, t)| Listed {
            own: format!("{GAC_PREFIX}{}", t.id),
            signed: super::gac::signed(t),
            url: GacClient::page_url(t.id),
            aliases: std::iter::once(TextAlias::number(&key))
                .chain(
                    t.cts
                        .as_ref()
                        .map(|n| TextAlias::number(&format!("RTC {n}"))),
                )
                .collect(),
            key,
            title: t.title.clone(),
            party: t.party.as_ref().map(|_| "canad"),
            states: None,
            parties: t.party.as_deref().map_or_else(BTreeSet::new, |p| {
                lj_norm::treaty_parties::states_named(p)
                    .into_iter()
                    .filter(|s| *s != "CA")
                    .collect()
            }),
        })
        .collect();
    targets(listed, records, GAC_PREFIX)
}

/// The place and day a Luxembourg treaty's title gives, up to its first day: `, fait à Luxembourg, le 25 mars 2021`.
static CONCLUDED_AT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i),?\s*\b(?:fait|faite|faits|faites|sign[ée]e?s?|conclue?s?|adopt[ée]e?s?|ouverte?s? [àa] la signature)\s+(?:[àa]|en|le|les)\s.*?\b\d{1,2}(?:er)?\s+(?:janvier|f[ée]vrier|mars|avril|mai|juin|juillet|ao[ûu]t|septembre|octobre|novembre|d[ée]cembre)\s+\d{4}")
        .expect("conclusion pattern")
});
/// The place a Luxembourg treaty's title ends with when no day follows it.
static CONCLUDED_AT_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i),\s*(?:fait|faite|faits|faites|sign[ée]e?s?|conclue?s?|adopt[ée]e?s?|ouverte?s? [àa] la signature)\s+[àa]\s.*$")
        .expect("conclusion pattern")
});

/// A Luxembourg treaty's title without its places and days: `Avenant, modifiant la Convention …`.
pub(super) fn without_conclusion(title: &str) -> String {
    match CONCLUDED_AT.is_match(title) {
        true => CONCLUDED_AT.replace_all(title, "").into_owned(),
        false => CONCLUDED_AT_END.replace(title, "").into_owned(),
    }
}

/// The states a title names besides `home`; a CELEX title lists its annexed acts after ` - `.
fn states(title: &str, home: &str) -> BTreeSet<&'static str> {
    let title = title.split(" - ").next().unwrap_or(title);
    lj_norm::treaty_parties::states_named(&without_conclusion(title))
        .into_iter()
        .filter(|s| *s != home)
        .collect()
}

pub(super) fn lu_targets(
    treaties: &[LuTreaty],
    records: &[TreatyRecord],
    selected: &dyn Fn(&str) -> bool,
) -> Vec<Target> {
    let listed = treaties
        .iter()
        .map(|t| (lu_key(&t.id), t))
        .filter(|(key, _)| selected(key))
        .map(|(key, t)| Listed {
            own: format!("{LU_PREFIX}{}", t.id),
            signed: t
                .signed
                .as_deref()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
            url: t.page.clone(),
            aliases: vec![TextAlias::number(&key)],
            key,
            states: Some(states(&t.title, "LU")),
            title: without_conclusion(&t.title),
            party: t.bilateral.then_some("luxemb"),
            parties: BTreeSet::new(),
        })
        .collect();
    targets(listed, records, LU_PREFIX)
}

/// `LU ST2014008` for the Ministry's number `ST2014008`.
pub(super) fn lu_key(id: &str) -> String {
    format!("LU {id}")
}

/// `MTDSG IV-9` for the Secretary-General's number `IV-9`.
pub(super) fn un_key(number: &str) -> String {
    format!("MTDSG {number}")
}

/// `INTL/CELEX-22009A0619-01` for `22009A0619(01)`.
fn celex_uid(celex: &str) -> String {
    format!("{CELEX_PREFIX}{}", celex.replace('(', "-").replace(')', ""))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn record(uid: &str, title: &str, day: Option<&str>, articles: bool) -> TreatyRecord {
        TreatyRecord {
            text_uid: uid.to_string(),
            title: title.to_string(),
            title_key: String::new(),
            nature: "CONVENTION".to_string(),
            date_texte: day.map(|d| d.parse().unwrap()),
            articles,
            numbers: Vec::new(),
        }
    }

    fn act(rs: &str, title: &str, signed: Option<&str>) -> ListedAct {
        ListedAct {
            rs: rs.to_string(),
            eli: format!("https://fedlex.data.admin.ch/eli/cc/{rs}"),
            titles: BTreeMap::from([("fr", (title.to_string(), None))]),
            signed: signed.map(str::to_string),
        }
    }

    fn uids(acts: Vec<ListedAct>, records: &[TreatyRecord]) -> Vec<String> {
        fedlex_targets(acts, records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect()
    }

    #[test]
    fn a_treaty_the_base_holds_keeps_its_record() {
        let records = [
            record(
                "INTL/CEDH",
                "Convention de sauvegarde des droits de l'homme et des libertés fondamentales",
                Some("1950-11-04"),
                true,
            ),
            record(
                "INTL/ACCORD-EUROPEEN-INSTRUCTION-FORMATION-INFIRMIERES-1967",
                "ACCORD EUROPEEN SUR L'INSTRUCTION ET LA FORMATION DES INFIRMIERES (ENSEMBLE DEUX ANNEXES), FAIT A STRASBOURG LE 25-10-1967",
                None,
                false,
            ),
        ];
        let acts = vec![
            act(
                "0.101",
                "Convention du 4 novembre 1950 de sauvegarde des droits de l'homme et des libertés fondamentales",
                Some("1950-11-04"),
            ),
            act(
                "0.811.21",
                "Accord européen du 25 octobre 1967 sur l'instruction et la formation des infirmières",
                Some("1967-10-25"),
            ),
        ];
        assert_eq!(
            uids(acts, &records),
            [
                "INTL/CEDH",
                "INTL/ACCORD-EUROPEEN-INSTRUCTION-FORMATION-INFIRMIERES-1967"
            ]
        );
    }

    #[test]
    fn the_one_record_carrying_a_treaty_s_number_takes_it_whatever_its_title_and_day() {
        let numbered = |uid: &str, title: &str, numbers: &[&str]| TreatyRecord {
            numbers: numbers.iter().map(|n| n.to_string()).collect(),
            ..record(uid, title, None, true)
        };
        let echr = "Convention du 4 novembre 1950 de sauvegarde des droits de l'homme et des libertés fondamentales";
        let records = [
            numbered(
                "INTL/CEDH",
                "Convention de sauvegarde des droits de l'homme et des libertés fondamentales",
                &["0.101", "BWBV0001000"],
            ),
            record("INTL/CONVENTION-1950", echr, Some("1950-11-04"), true),
            numbered("INTL/A", "Convention A", &["0.102"]),
            numbered("INTL/B", "Convention B", &["0.102"]),
        ];
        let acts = vec![
            act("0.101", echr, Some("1950-11-04")),
            act(
                "0.102",
                "Convention du 1er janvier 1960 sur la chose",
                Some("1960-01-01"),
            ),
        ];
        assert_eq!(uids(acts, &records), ["INTL/CEDH", "INTL/RS-0.102"]);
    }

    #[test]
    fn a_number_the_referential_names_claims_a_treaty_for_a_record_with_no_day() {
        let protocol = "Protocole additionnel à la convention de sauvegarde des droits de l'homme et des libertés fondamentales";
        let records = [record("INTL/CEDH-P1", protocol, None, true)];
        let coe = |number: &str, title: &str, opened: &str| CoeTreaty {
            number: number.to_string(),
            title: title.to_string(),
            english_title: None,
            common_name: None,
            opened: Some(opened.to_string()),
            pdf: String::new(),
        };
        let treaties = vec![
            coe("9", protocol, "1952-03-20"),
            coe("140", "Protocole n° 9 à la Convention de sauvegarde des Droits de l'Homme et des Libertés fondamentales", "1990-11-06"),
        ];
        let uids: Vec<String> = coe_targets(treaties, &records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect();
        assert_eq!(uids, ["INTL/CEDH-P1", "INTL/STCE-140"]);
    }

    /// An amendment names the treaty it amends and is signed another day; a bilateral treaty
    /// with France names a matter of its own.
    #[test]
    fn a_treaty_of_another_day_or_matter_is_a_record_of_its_own() {
        let records = [
            record(
                "INTL/ECHANGE-NOTES-FRANCO-SUISSE-MODIFICATION-CONVENTION-1963",
                "ECHANGE DE NOTES FRANCO-SUISSE DES 9 MAI ET 11 JUILLET 1978 PORTANT MODIFICATION DE LA CONVENTION DU 23 AOUT 1963 RELATIVE A L'AMENAGEMENT DU BASSIN DU DOUBS",
                Some("1978-07-11"),
                false,
            ),
            record(
                "INTL/CONVENTION-SUISSE-DOUBLE-IMPOSITION-1966",
                "Convention entre la France et la Suisse en vue d'éviter les doubles impositions en matière d'impôts sur le revenu, signée à Paris le 9 septembre 1966",
                Some("1966-09-09"),
                true,
            ),
        ];
        let acts = vec![
            act(
                "0.721.809.349.1",
                "Convention du 23 août 1963 entre la Confédération suisse et la République française au sujet de l'aménagement du bassin du Doubs",
                Some("1963-08-23"),
            ),
            act(
                "0.672.934.91",
                "Convention du 9 septembre 1966 entre la Suisse et la France en vue d'éliminer les doubles impositions en matière d'impôts sur le revenu et sur la fortune",
                Some("1966-09-09"),
            ),
            act(
                "0.946.293.491",
                "Accord du 9 septembre 1966 entre la Suisse et la France sur le commerce des vins",
                Some("1966-09-09"),
            ),
        ];
        assert_eq!(
            uids(acts, &records),
            [
                "INTL/RS-0.721.809.349.1",
                "INTL/CONVENTION-SUISSE-DOUBLE-IMPOSITION-1966",
                "INTL/RS-0.946.293.491"
            ]
        );
    }

    #[test]
    fn a_treaty_read_before_keeps_its_own_record() {
        let records = [
            record(
                "INTL/RS-0.142.113.491",
                "Accord du 14 décembre 2015 entre la Suisse et la France relatif à la coopération transfrontalière en matière judiciaire",
                Some("2015-12-14"),
                false,
            ),
            record(
                "INTL/ACCORD-COOPERATION-TRANSFRONTALIERE-JUDICIAIRE-2015",
                "Accord entre la France et la Suisse relatif à la coopération transfrontalière en matière judiciaire, signé le 14 décembre 2015",
                Some("2015-12-14"),
                true,
            ),
        ];
        let acts = vec![act(
            "0.142.113.491",
            "Accord du 14 décembre 2015 entre la Suisse et la France relatif à la coopération transfrontalière en matière judiciaire",
            Some("2015-12-14"),
        )];
        assert_eq!(uids(acts, &records), ["INTL/RS-0.142.113.491"]);
    }

    #[test]
    fn a_treaty_of_another_kind_number_or_party_is_a_record_of_its_own() {
        let records = [
            record(
                "INTL/ECHANGE-LETTRES-RESERVE-CONVENTION-1980",
                "Échange de lettres relatif à la levée d'une réserve formulée sur la convention européenne sur la reconnaissance et l'exécution des décisions en matière de garde des enfants",
                Some("1980-05-20"),
                false,
            ),
            record(
                "INTL/CONVENTION-INTERNATIONALE-TRAVAIL-85-1947",
                "CONVENTION NO 85 DU 11-07-1947 CONCERNANT L'INSPECTION DU TRAVAIL DANS LES TERRITOIRES NON METROPOLITAINS",
                Some("1947-07-11"),
                false,
            ),
            record(
                "INTL/ACCORD-COOPERATION-TECHNIQUE-ROUMANIE-1972",
                "Accord sur le développement de la coopération technique et scientifique entre le Gouvernement de la République française et le Gouvernement de la République socialiste de Roumanie",
                Some("1972-10-27"),
                false,
            ),
            record(
                "INTL/ECHANGE-NOTES-SUISSE-CREATION-BUREAU-1967",
                "ECHANGE DE NOTES DU 19 JUILLET 1967 ENTRE LA FRANCE ET LA SUISSE RELATIF A LA CREATION D'UN BUREAU A CONTROLES NATIONAUX JUXTAPOSES",
                Some("1967-07-19"),
                false,
            ),
        ];
        let acts = vec![
            act(
                "0.211.230.01",
                "Convention européenne du 20 mai 1980 sur la reconnaissance et l'exécution des décisions en matière de garde des enfants",
                Some("1980-05-20"),
            ),
            act(
                "0.822.719.1",
                "Convention internationale n° 81 du 11 juillet 1947 concernant l'inspection du travail dans l'industrie et le commerce",
                Some("1947-07-11"),
            ),
            act(
                "0.974.266.3",
                "Accord de coopération technique et scientifique du 27 octobre 1972 entre la Confédération suisse et la République socialiste de Roumanie",
                Some("1972-10-27"),
            ),
            act(
                "0.631.252.934.952.7",
                "Échange de notes du 19 juillet 1967 entre la Suisse et la France concernant la création d'un bureau à contrôles nationaux juxtaposés",
                Some("1967-07-19"),
            ),
        ];
        assert_eq!(
            uids(acts, &records),
            [
                "INTL/RS-0.211.230.01",
                "INTL/RS-0.822.719.1",
                "INTL/RS-0.974.266.3",
                "INTL/ECHANGE-NOTES-SUISSE-CREATION-BUREAU-1967"
            ]
        );
    }

    /// The Council of Europe opened two conventions on 30/11/1964, and the base holds the other
    /// one; the base holds one instrument of its kind on 12/09/1964 and 01/12/1959.
    #[test]
    fn an_english_title_takes_the_french_record_of_its_day_that_shares_its_stems() {
        let mut records = vec![
            record(
                "INTL/CONVENTION-EUROPEENNE-PROTECTION-ANIMAUX-TRANSPORT-1968",
                "Convention européenne sur la protection des animaux en transport international, ouverte à la signature à Paris le 13 décembre 1968",
                Some("1968-12-13"),
                false,
            ),
            record(
                "INTL/CONVENTION-EUROPEENNE-REPRESSION-INFRACTIONS-ROUTIERES-1964",
                "Convention européenne pour la répression des infractions routières du 30 novembre 1964",
                Some("1964-11-30"),
                false,
            ),
            record(
                "INTL/ACCORD-FR-MT-TRANSPORT-1968",
                "Accord entre le Gouvernement de la République française et le Gouvernement de Malte relatif au transport international de passagers",
                Some("1968-12-13"),
                true,
            ),
            record(
                "INTL/BWBV0005357",
                "European Convention on the Equivalence of Periods of University Study",
                Some("1956-12-15"),
                false,
            ),
            record(
                "INTL/TRAITE-ANTARCTIQUE-1959",
                "Traité sur l'Antarctique, signé le 1er décembre 1959",
                None,
                true,
            ),
            record(
                "INTL/CONVENTION-INTERNATIONALE-EXPLORATION-MER-1964",
                "CONVENTION INTERNATIONALE POUR L'EXPLORATION DE LA MER, SIGNEE A COPENHAGUE LE 12 SEPTEMBRE 1964",
                None,
                false,
            ),
        ];
        records[1].numbers = vec!["BWBV0004552".to_string()];
        let day = |d: &str| d.parse::<NaiveDate>().unwrap();
        let mut matcher = BwbRecords::new(&records, &[]);
        let animals = matcher.record(
            "INTL/BWBV0004567",
            day("1968-12-13"),
            None,
            Some(
                "European Convention for the Protection of Animals during International Transport",
            ),
            &[],
        );
        assert_eq!(
            animals.map(|r| r.text_uid.as_str()),
            Some("INTL/CONVENTION-EUROPEENNE-PROTECTION-ANIMAUX-TRANSPORT-1968")
        );
        let passengers = matcher.record(
            "INTL/BWBV0009999",
            day("1968-12-13"),
            None,
            Some("Agreement on the International Transport of Passengers"),
            &[],
        );
        assert!(passengers.is_none());
        let supervision = matcher.record(
            "INTL/BWBV0004551",
            day("1964-11-30"),
            None,
            Some("European Convention on the supervision of conditionally sentenced or conditionally released offenders"),
            &[],
        );
        assert!(supervision.is_none());
        let sea = matcher.record(
            "INTL/BWBV0004667",
            day("1964-09-12"),
            None,
            Some("Convention for the International Council for the Exploration of the Sea"),
            &[],
        );
        assert_eq!(
            sea.map(|r| r.text_uid.as_str()),
            Some("INTL/CONVENTION-INTERNATIONALE-EXPLORATION-MER-1964")
        );
        let antarctic = matcher.record(
            "INTL/BWBV0005237",
            day("1959-12-01"),
            None,
            Some("THE ANTARCTIC TREATY"),
            &[],
        );
        assert_eq!(
            antarctic.map(|r| r.text_uid.as_str()),
            Some("INTL/TRAITE-ANTARCTIQUE-1959")
        );
        let read_before = matcher.record(
            "INTL/BWBV0005357",
            day("1956-12-15"),
            None,
            Some("European Convention on the Equivalence of Periods of University Study"),
            &[],
        );
        assert!(read_before.is_none());
        assert_eq!(
            bwb_claims(&records),
            HashMap::from([(
                "BWBV0004552".to_string(),
                "INTL/CONVENTION-EUROPEENNE-REPRESSION-INFRACTIONS-ROUTIERES-1964"
            )])
        );
    }

    #[test]
    fn a_dutch_treaty_takes_the_record_of_the_one_agreement_cellar_titles_alike_the_same_day() {
        let mut records = vec![
            record(
                "INTL/CELEX-22020A0612-01",
                "Accord de libre-échange entre l'Union européenne et la République socialiste du Viêt Nam",
                Some("2019-06-30"),
                true,
            ),
            record(
                "INTL/ACCORD-UNION-EUROPEENNE-MEMBRES-COREE-2010",
                "Accord-cadre entre l'Union européenne et ses États membres et la République de Corée",
                Some("2010-05-10"),
                true,
            ),
            record("INTL/BWBV0005882", "Overeenkomst waarbij een associatie tot stand wordt gebracht", Some("2012-06-29"), true),
            record("INTL/CELEX-22012A1215-01", "Accord établissant une association", Some("2012-06-29"), true),
            record("INTL/CELEX-22001A0101-01", "Accord sous forme d'échange de lettres", Some("2001-01-01"), true),
            record("INTL/CELEX-22001A0101-02", "Accord sous forme d'échange de lettres", Some("2001-01-01"), true),
        ];
        records[0].numbers = vec!["22020A0612(01)".to_string()];
        records[1].numbers = vec!["22013A0123(01)".to_string()];
        records[3].numbers = vec!["22012A1215(01)".to_string()];
        records[4].numbers = vec!["22001A0101(01)".to_string()];
        records[5].numbers = vec!["22001A0101(02)".to_string()];
        let agreement = |celex: &str, signed: &str, title: &str| Agreement {
            celex: celex.to_string(),
            signed: Some(signed.to_string()),
            title: title.to_string(),
        };
        let dutch = [
            agreement("22020A0612(01)", "2019-06-30", "Vrijhandelsovereenkomst tussen de Europese Unie en de Socialistische Republiek Vietnam"),
            agreement("22013A0123(01)", "2010-05-10", "Kaderovereenkomst tussen de Europese Unie en haar lidstaten, enerzijds, en de Republiek Korea, anderzijds"),
            agreement("22012A1215(01)", "2012-06-29", "Overeenkomst waarbij een associatie tot stand wordt gebracht"),
            agreement("22001A0101(01)", "2001-01-01", "Overeenkomst in de vorm van een briefwisseling"),
            agreement("22001A0101(02)", "2001-01-01", "Overeenkomst in de vorm van een briefwisseling"),
        ];
        let day = |d: &str| d.parse::<NaiveDate>().unwrap();
        let mut matcher = BwbRecords::new(&records, &dutch);
        let uid = |r: Option<&TreatyRecord>| r.map(|r| r.text_uid.clone());
        let protection = matcher.record(
            "INTL/BWBV0006837",
            day("2019-06-30"),
            None,
            None,
            &["Investeringsbeschermingsovereenkomst tussen de Europese Unie en haar lidstaten, enerzijds, en de Socialistische Republiek Vietnam, anderzijds"],
        );
        assert_eq!(uid(protection), None);
        let korea = matcher.record(
            "INTL/BWBV0004159",
            day("2010-05-10"),
            None,
            None,
            &["Kaderovereenkomst tussen de Europese Unie en haar lidstaten, enerzijds, en de Republiek Korea, anderzijds."],
        );
        assert_eq!(
            uid(korea).as_deref(),
            Some("INTL/ACCORD-UNION-EUROPEENNE-MEMBRES-COREE-2010")
        );
        assert!(matcher.holds("INTL/BWBV0005882"));
        let read_before = matcher.record(
            "INTL/BWBV0005882",
            day("2012-06-29"),
            None,
            None,
            &["Overeenkomst waarbij een associatie tot stand wordt gebracht"],
        );
        assert_eq!(
            uid(read_before).as_deref(),
            Some("INTL/CELEX-22012A1215-01")
        );
        let twice = matcher.record(
            "INTL/BWBV0009001",
            day("2001-01-01"),
            None,
            None,
            &["Overeenkomst in de vorm van een briefwisseling"],
        );
        assert_eq!(uid(twice), None);
    }

    #[test]
    fn a_letterhead_names_no_kind_of_instrument() {
        assert!(!names_kind("EMBASSY OF THE UNITED STATES OF AMERICA", "en"));
        assert!(!names_kind("INTERNATIONAL LABOUR CONFERENCE", "en"));
        assert!(names_kind(
            "Exchange of Notes constituting an Agreement on air services",
            "en"
        ));
        assert!(names_kind(
            "CONSTITUTION DE L'UNION POSTALE UNIVERSELLE",
            "fr"
        ));
        assert!(!names_kind("AMBASSADE ROYALE DES PAYS-BAS", "fr"));
        assert!(names_kind("Drittes Zusatzprotokoll", "de"));
    }

    #[test]
    fn a_letter_on_a_convention_is_not_the_convention() {
        let records = [record(
            "INTL/LETTRE-RETRAIT-DECLARATION-INTERPRETATIVE-FORMULEE-1950",
            "Lettre française du 24-03-1988 relative au retrait d'une déclaration interprétative formulée lors de la ratification de la convention de sauvegarde des droits de l'homme et des libertés fondamentales du 4 novembre 1950",
            Some("1950-11-04"),
            true,
        )];
        let index = Records::new(records.iter());
        let day = "1950-11-04".parse().unwrap();
        assert!(index
            .best(
                day,
                "Convention de sauvegarde des droits de l'homme et des libertés fondamentales"
            )
            .is_none());
        assert!(index
            .best_across(
                day,
                "Convention for the Protection of Human Rights and Fundamental Freedoms"
            )
            .is_none());
    }

    fn ro(path: &str, kinds: &[&str], in_force: Option<&str>, title: &str) -> CompilationAct {
        CompilationAct {
            path: path.to_string(),
            published: None,
            adopted: None,
            title: Some(title.to_string()),
            in_force: in_force.map(str::to_string),
            kinds: kinds.iter().map(|k| k.to_string()).collect(),
        }
    }

    fn day(d: &str) -> NaiveDate {
        d.parse().unwrap()
    }

    /// The Vienna sales convention: its first XML state is of 2020, every RO act since its entry
    /// into force for Switzerland only updates its parties.
    #[test]
    fn a_treaty_only_its_parties_changed_reads_from_its_entry_into_force() {
        let cisg =
            "Convention des Nations Unies sur les contrats de vente internationale de marchandises";
        let acts = [
            ro("1991/307_307_307", &["5"], Some("1991-03-01"), cisg),
            ro("2004/462", &["1", "9"], Some("2004-07-20"), cisg),
            ro("2018/119", &["1", "9"], Some("2018-02-27"), cisg),
            ro("2020/85", &["1", "9"], Some("2020-02-18"), cisg),
        ];
        assert_eq!(
            first_wording_day(day("2020-02-06"), Some(day("1991-03-01")), &acts),
            day("1991-03-01")
        );
    }

    #[test]
    fn a_treaty_amended_since_its_entry_into_force_reads_from_its_last_amendment() {
        let title = "Accord sur la sécurité sociale";
        let acts = [
            ro("2004/1", &["1", "9"], Some("2004-01-01"), title),
            ro(
                "2009/2",
                &["1"],
                Some("2009-05-01"),
                "Protocole portant modification",
            ),
            ro(
                "2012/3",
                &["1", "9"],
                Some("2012-03-01"),
                &format!("{title}, Modification de l'annexe"),
            ),
            ro("2019/4", &["1"], Some("2019-01-01"), "Amendement"),
        ];
        assert_eq!(
            first_wording_day(day("2013-11-27"), Some(day("1997-12-01")), &acts),
            day("2012-03-01")
        );
    }

    #[test]
    fn an_amendment_with_no_day_keeps_the_first_state() {
        let acts = [ro("1998/5", &["1"], None, "Modification")];
        assert_eq!(
            first_wording_day(day("2016-06-23"), Some(day("1990-01-01")), &acts),
            day("2016-06-23")
        );
        assert_eq!(
            first_wording_day(day("2016-06-23"), Some(day("2016-06-23")), &[]),
            day("2016-06-23")
        );
    }

    #[test]
    fn a_bilateral_treaty_of_canada_is_only_a_record_naming_canada() {
        let records = [
            record(
                "INTL/RS-0.748.127.197.58",
                "Accord du 21 mai 1960 relatif aux transports aériens entre la Suisse et la Tunisie",
                Some("1960-05-21"),
                true,
            ),
            record(
                "INTL/ACCORD-TRANSPORT-AERIEN-CANADA-1976",
                "Accord relatif au transport aérien entre le Gouvernement de la République française et le Gouvernement du Canada",
                Some("1976-08-15"),
                true,
            ),
        ];
        let treaty = |id, title: &str, party: &str, day: &str| GacTreaty {
            id,
            title: title.to_string(),
            party: Some(party.to_string()),
            days: vec![day.to_string()],
            in_force: None,
            cts: None,
        };
        let listed = [
            treaty(100095, "Accord relatif aux transports aériens entre le gouvernement du Canada et le gouvernement de la République de Turquie", "Turquie", "21 mai 1960"),
            treaty(100052, "Accord relatif au transport aérien entre le gouvernement du Canada et le gouvernement de la République française", "France", "15 août 1976"),
        ];
        let uids: Vec<String> = gac_targets(&listed, &records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect();
        assert_eq!(
            uids,
            [
                "INTL/GAC-100095",
                "INTL/ACCORD-TRANSPORT-AERIEN-CANADA-1976"
            ]
        );
    }

    #[test]
    fn a_bilateral_treaty_of_canada_is_only_a_record_naming_its_party() {
        let records = [
            record(
                "INTL/ACCORD-RELATIONS-RECIPROQUES-CANADA-PECHE-1972",
                "ACCORD RELATIF AUX RELATIONS RECIPROQUES ENTRE LA FRANCE ET LE CANADA EN MATIERE DE PECHE, AVEC UN ECHANGE DE LETTRES, SIGNE A OTTAWA LE 27 MARS 1972",
                Some("1972-03-27"),
                false,
            ),
            record(
                "INTL/RS-0.353.923.2",
                "Traité d'extradition du 7 octobre 1993 entre la Suisse et le Canada",
                Some("1993-10-07"),
                true,
            ),
        ];
        let treaty = |id, title: &str, party: &str, day: &str| GacTreaty {
            id,
            title: title.to_string(),
            party: Some(party.to_string()),
            days: vec![day.to_string()],
            in_force: None,
            cts: None,
        };
        let listed = [
            treaty(103473, "Échange de notes constituant un accord entre le gouvernement du Canada et le gouvernement du Royaume-Uni concernant des relations de pêche entre les deux pays", "Royaume-Uni de Grande-Bretagne et d'Irlande du Nord", "27 mars 1972"),
            treaty(101348, "Traité d'extradition entre le Canada et la Confédération suisse", "Suisse", "7 octobre 1993"),
        ];
        let uids: Vec<String> = gac_targets(&listed, &records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect();
        assert_eq!(uids, ["INTL/GAC-103473", "INTL/RS-0.353.923.2"]);
    }

    #[test]
    fn a_record_another_treaty_of_the_collection_names_is_not_taken() {
        let mut records = [
            record(
                "INTL/PROTOCOLE-CONVENTION-INTERNATIONALE-RESPONSABILITE-CIVILE-1976",
                "PROTOCOLE DE LA CONVENTION INTERNATIONALE DE 1969 SUR LA RESPONSABILITE CIVILE POUR LES DOMMAGES DUS A LA POLLUTION PAR LES HYDROCARBURES,FAIT A LONDRES LE 19-11-1976",
                Some("1976-11-19"),
                true,
            ),
            record(
                "INTL/CONVENTION-LIMITATION-RESPONSABILITE-CREANCES-MARITIMES-1976",
                "CONVENTION DE 1976 SUR LA LIMITATION DE LA RESPONSABILITE EN MATIERE DE CREANCES MARITIMES,FAITE A LONDRES LE 19-11-1976",
                Some("1976-11-19"),
                true,
            ),
        ];
        records[0].numbers = vec!["GAC 102829".to_string(), "RTC 1989 n° 46".to_string()];
        let treaty = |id, title: &str| GacTreaty {
            id,
            title: title.to_string(),
            party: None,
            days: vec!["19 novembre 1976".to_string()],
            in_force: None,
            cts: None,
        };
        let listed = [
            treaty(104650, "Protocole de la Convention internationale de 1971 portant création d'un fonds international d'indemnisation pour les dommages dus à la pollution par les hydrocarbures"),
            treaty(104651, "Convention de 1976 sur la limitation de la responsabilité en matière de créances maritimes"),
        ];
        let uids: Vec<String> = gac_targets(&listed, &records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect();
        assert_eq!(
            uids,
            [
                "INTL/GAC-104650",
                "INTL/CONVENTION-LIMITATION-RESPONSABILITE-CREANCES-MARITIMES-1976"
            ]
        );
    }

    #[test]
    fn a_treaty_naming_states_is_only_a_record_naming_the_same_states() {
        let records = [
            record(
                "INTL/PROTOCOLE-TRAITE-ATLANTIQUE-NORD-ACCESSION-2003",
                "Protocoles au traité de l'Atlantique Nord sur l'accession de la République de Bulgarie, de la République d'Estonie, de la République de Lettonie, de la République de Lituanie, de la Roumanie, de la République slovaque et de la République de Slovénie, signés à Bruxelles le 26 mars 2003",
                Some("2003-03-26"),
                true,
            ),
            record(
                "INTL/PROTOCOLE-ACCORD-GRAND-DUCHE-LUXEMBOURG-2002",
                "Protocole d'accord entre le Gouvernement de la République française et le Gouvernement du Grand-Duché de Luxembourg relatif au raccordement du Grand-Duché de Luxembourg au TGV Est-européen (ensemble trois annexes), signé à Rémilly le 28 janvier 2002",
                Some("2002-01-28"),
                true,
            ),
            record(
                "INTL/CELEX-21993A1231-13",
                "Accord européen établissant une association entre les Communautés européennes et leurs États membres et la République de Hongrie - Protocole n° 1 relatif aux produits textiles - Protocole n° 4 relatif à l'Espagne et au Portugal",
                Some("1991-12-16"),
                true,
            ),
            record(
                "INTL/CONVENTION-INTERNATIONALE-HONG-KONG-RECYCLAGE-2025",
                "Convention internationale de Hong Kong pour le recyclage sûr et écologiquement rationnel des navires (ensemble une annexe), adoptée à Hong Kong le 15 mai 2009, signée par la France à Londres le 19 novembre 2009",
                Some("2009-05-15"),
                true,
            ),
        ];
        let treaty = |id: &str, title: &str, day: &str, bilateral| LuTreaty {
            id: id.to_string(),
            page: String::new(),
            title: title.to_string(),
            signed: Some(day.to_string()),
            bilateral,
            approval_pdf: None,
        };
        let listed = [
            treaty("ST2003069", "Protocole au Traité de l'Atlantique Nord sur l'accession de la République de Slovénie, fait à Bruxelles, le 26 mars 2003", "2003-03-26", false),
            treaty("ST2002087", "Protocole d'Accord relatif au raccordement du Grand-Duché de Luxembourg au TGV Est-Européen, fait à Rémilly, le 28 janvier 2002", "2002-01-28", true),
            treaty("ST1991057", "Accord européen établissant une association entre les Communautés européennes et leurs États membres et la République de Hongrie, fait à Bruxelles, le 16 décembre 1991", "1991-12-16", false),
            treaty("ST2009060", "Convention internationale pour le recyclage sûr et écologiquement rationnel des navires, faite à Hong Kong, le 15 mai 2009", "2009-05-15", false),
        ];
        let uids: Vec<String> = lu_targets(&listed, &records, &|_| true)
            .into_iter()
            .map(|t| t.text_uid)
            .collect();
        assert_eq!(
            uids,
            [
                "INTL/LU-ST2003069",
                "INTL/PROTOCOLE-ACCORD-GRAND-DUCHE-LUXEMBOURG-2002",
                "INTL/CELEX-21993A1231-13",
                "INTL/CONVENTION-INTERNATIONALE-HONG-KONG-RECYCLAGE-2025"
            ]
        );
    }

    #[test]
    fn a_luxembourg_title_drops_its_place_and_day_and_keeps_what_follows() {
        assert_eq!(
            without_conclusion("Avenant, fait à Luxembourg, le 25 mars 2021, modifiant la Convention entre le Grand-Duché de Luxembourg et l'État du Koweït"),
            "Avenant, modifiant la Convention entre le Grand-Duché de Luxembourg et l'État du Koweït"
        );
        assert_eq!(
            without_conclusion("Protocole, fait à Bruxelles, le 9 juillet 2008, au Traité de l'Atlantique Nord, fait à Washington, le 4 avril 1949, sur l'accession de la République de Croatie"),
            "Protocole, au Traité de l'Atlantique Nord, sur l'accession de la République de Croatie"
        );
        assert_eq!(
            without_conclusion("Convention concernant le travail de nuit, adoptée à Genève, 77ème session, le 26 juin 1990 (n°171)"),
            "Convention concernant le travail de nuit (n°171)"
        );
        assert_eq!(
            without_conclusion(
                "Traité sur l'espace extra-atmosphérique, fait à Londres, à Moscou et à Washington"
            ),
            "Traité sur l'espace extra-atmosphérique"
        );
    }
}
