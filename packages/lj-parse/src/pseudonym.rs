//! The names a pseudonymising issuer left in a ruling, written as it writes its party.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

const CIVILITY: &str = r"[Mm]onsieur|[Mm]adame|[Mm]ademoiselle|M\.|Mme|Mlle";
const COUNSEL: &str = r"Ma[îi]tre";
const WORD: &str = r"[A-ZÉÈÀÂÎÔÛÇ][A-Za-zÀ-ÿ'’-]+";
const PARTICLE: &str = r"de|du|des|d’|d'|le|la|y|van|von";
const PARTICLES: [&str; 10] = ["de", "du", "des", "d’", "d'", "le", "la", "y", "van", "von"];
/// The words that end a name: a role, a heading, the next sentence, a pseudonym.
const STOPS: [&str; 34] = [
    "rapporteur",
    "rapporteure",
    "séance",
    "vu",
    "décision",
    "président",
    "présidente",
    "vice-président",
    "vice-présidente",
    "étudiants",
    "étudiant",
    "professeurs",
    "professeur",
    "maîtres",
    "maître",
    "le",
    "la",
    "les",
    "par",
    "statuant",
    "affaire",
    "considérant",
    "après",
    "sur",
    "en",
    "dans",
    "étant",
    "n°",
    "xxx",
    "yyy",
    "zzz",
    "aaa",
    "bbb",
    "ccc",
];
const ROLE_BEFORE: &str = r"(?:vice-)?présidente?|responsable|directeur|directrice|doyen|doyenne|chef|inspecteur|inspectrice|juriste|représentante?";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid regex")
}

static PERSON: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"({CIVILITY}|{COUNSEL})\s+({WORD}\s+(?:{WORD}|{PARTICLE})(?:[ \t]+(?:{WORD}|{PARTICLE})){{0,3}})"
    ))
});
static COUNSEL_WORD: LazyLock<Regex> = LazyLock::new(|| re(&format!("^(?:{COUNSEL})$")));
static NAME_PART: LazyLock<Regex> = LazyLock::new(|| re(r"\S+"));
static BEFORE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)(?:représentée?s? par|assistée?s? (?:de|par)|accompagnée?s? (?:de|par)|défendue?s? par|rapports?\b[^;]{{0,90}}?\bpar|rapport de|composée? de|présidée? par|siégeai\w*\s*:?|conseils?\s*,?|avocate?s?\s*,?|suppléante? de|personnels? assimilés?\s*:|présents?\s*:|étudiants?\s*:|(?:{ROLE_BEFORE})\b[^;,.]{{0,120}},)\s*$"
    ))
});
static AFTER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^\s*,?\s*(?:son |sa |leur )?(?:représent|rapporteur|président|vice-président|avocat|responsable|directeur|directrice|doyen|juriste|secrétaire|greffi|conseil|assesseur|chargée? |défenseur|déléguée? |professeur|maître de conférences|inspect)",
    )
});
static BLOCK_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)[ée]tai?e?n?t présents?\s*:|siégeai\w*|composée? de|personnels? assimilés?\s*:|[ée]tudiants?\s*:",
    )
});
static BLOCK_CLOSE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)Vu (?:le code|la loi|l.ensemble|la requête|la procédure)"));
static BLOCK_LINE: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"^\s*(?:(?:{CIVILITY})\s+)?({WORD}(?:[ \t]+(?:{WORD}|{PARTICLE})){{1,4}})"
    ))
});
static PANEL_CLOSE: LazyLock<Regex> = LazyLock::new(|| re(r"membres de la juridiction"));
static SENTENCE_END: LazyLock<Regex> = LazyLock::new(|| re(r"[a-zà-ÿ0-9»)]\.\s"));
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    re(r"^(?:\s*,[^;.,\n]{0,60})?\s*(?:,|et|ainsi que)\s*(?:et\s+)?(?:de|par|du)?\s*$")
});

struct Person {
    civility: usize,
    name: Range<usize>,
    surname: String,
    counsel: bool,
}

/// The range of a name's words up to the first that ends it, without a trailing particle.
fn name_span(raw: &str) -> Option<(Range<usize>, &str)> {
    let mut words: Vec<Range<usize>> = Vec::new();
    for w in NAME_PART.find_iter(raw) {
        if STOPS.contains(&w.as_str().to_lowercase().as_str()) {
            break;
        }
        words.push(w.range());
    }
    while words
        .last()
        .is_some_and(|w| PARTICLES.contains(&&raw[w.clone()]))
    {
        words.pop();
    }
    let (first, last) = (words.first()?, words.last()?);
    Some((first.start..last.end, &raw[last.clone()]))
}

/// The span of a first name and a surname at least.
fn full_name(raw: &str) -> Option<(Range<usize>, &str)> {
    name_span(raw).filter(|(span, _)| raw[span.clone()].contains(char::is_whitespace))
}

fn persons(text: &str) -> Vec<Person> {
    PERSON
        .captures_iter(text)
        .filter_map(|c| {
            let (civility, raw) = (c.get(1)?, c.get(2)?);
            let (span, surname) = full_name(raw.as_str())?;
            Some(Person {
                civility: civility.start(),
                name: raw.start() + span.start..raw.start() + span.end,
                surname: surname.to_lowercase(),
                counsel: COUNSEL_WORD.is_match(civility.as_str()),
            })
        })
        .collect()
}

fn before(text: &str, at: usize, span: usize) -> &str {
    &text[text.floor_char_boundary(at.saturating_sub(span))..at]
}

/// The surnames of the panel's composition, listed one a line after its opening words.
fn composition(text: &str, official: &mut HashSet<String>) {
    let mut from = 0;
    while let Some(open) = BLOCK_OPEN.find_at(text, from) {
        let close = BLOCK_CLOSE
            .find_at(text, open.end())
            .map_or(text.len(), |m| m.start());
        for line in text[open.end()..close].split(['\n', ';']) {
            if let Some((_, surname)) = BLOCK_LINE
                .captures(line)
                .and_then(|c| c.get(1))
                .and_then(|m| full_name(m.as_str()))
            {
                official.insert(surname.to_lowercase());
            }
        }
        from = close;
    }
}

/// The surnames listed before « membres de la juridiction », back to the sentence's start.
fn panel(text: &str, official: &mut HashSet<String>) {
    for close in PANEL_CLOSE.find_iter(text) {
        let mut head = before(text, close.start(), 900);
        if let Some(end) = SENTENCE_END.find_iter(head).last() {
            head = &head[end.end()..];
        }
        for c in PERSON.captures_iter(head) {
            if let Some((_, surname)) = c.get(2).and_then(|m| name_span(m.as_str())) {
                official.insert(surname.to_lowercase());
            }
        }
    }
}

fn officials(text: &str, persons: &[Person]) -> HashSet<String> {
    let mut official = HashSet::new();
    composition(text, &mut official);
    panel(text, &mut official);
    let mut kept: Vec<bool> = persons
        .iter()
        .map(|p| {
            p.counsel
                || official.contains(&p.surname)
                || BEFORE.is_match(before(text, p.civility, 200))
                || AFTER.is_match(&text[p.name.end..])
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 1..persons.len() {
            let gap = &text[persons[i - 1].name.end..persons[i].civility];
            if kept[i - 1] != kept[i] && LINK.is_match(gap) {
                kept[i - 1] = true;
                kept[i] = true;
                changed = true;
            }
        }
    }
    persons
        .iter()
        .zip(kept)
        .filter(|(_, k)| *k)
        .map(|(p, _)| p.surname.clone())
        .collect()
}

/// `text` with every full name after a civility written `party`, but the names of the panel,
/// counsel and the parties' representatives, and those sharing a surname with one of them.
pub(crate) fn complete(text: &str, party: &str) -> String {
    let persons = persons(text);
    let official = officials(text, &persons);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for p in persons
        .iter()
        .filter(|p| !p.counsel && !official.contains(&p.surname))
    {
        out.push_str(&text[at..p.name.start]);
        out.push_str(party);
        at = p.name.end;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_outside_the_panel_counsel_and_representatives_is_written_as_the_party() {
        let ruling = "Monsieur XXX\nN° 1234\nMonsieur Hugo Lenoir\nRapporteur\nSéance publique du 3 mars 2025\n\
Vu la procédure suivante :\n\
Monsieur XXX étant présent et assisté de Maître Léa Fontaine et de Monsieur Karim Belhadj, défenseur syndical ;\n\
Le président de l'université étant représenté par Madame Claire Dumas, directrice générale des services et par Monsieur Marc Perrot ;\n\
Madame Inès Carré et monsieur Paul Morel représentant monsieur le président ;\n\
Considérant que Monsieur XXX a exercé des pressions sur Madame Sophie\nLambert ;\n\
Le sursis à exécution demandé par Madame Ana Lucia Ferreira est accordé.\n\
Délibéré par Monsieur Jean Garnier, président du Cneser statuant en matière disciplinaire, Madame Hélène Vidal, Monsieur Louis\nBrun, membres de la juridiction disciplinaire.";
        let out = complete(ruling, "XXX");
        for kept in [
            "Hugo Lenoir",
            "Léa Fontaine",
            "Karim Belhadj",
            "Claire Dumas",
            "Marc Perrot",
            "Inès Carré",
            "Paul Morel",
            "Jean Garnier",
            "Hélène Vidal",
            "Louis\nBrun",
        ] {
            assert!(out.contains(kept), "{kept} kept");
        }
        assert!(out.contains("sur Madame XXX ;"));
        assert!(out.contains("demandé par Madame XXX est accordé"));
    }

    #[test]
    fn the_composition_listed_one_a_line_is_the_panel() {
        let ruling = "Étant présents :\nProfesseurs des universités ou personnels assimilés :\nSamir Haddad, président\nMadame Hélène Vidal\nJean-Marc Leroy\nMonsieur Denis Charpentier\nÉtudiants :\nMadame Anne Garcia y Lopez\nVu le code de l'éducation ;\nMonsieur XXX, étant présent ;\nMonsieur Michel Renard, témoin, étant présent ;";
        let out = complete(ruling, "XXX");
        assert!(out.contains("Madame Hélène Vidal\n"));
        assert!(out.contains("Monsieur Denis Charpentier\n"));
        assert!(out.contains("Madame Anne Garcia y Lopez\n"));
        assert!(out.contains("Monsieur XXX, témoin"));
    }
}
