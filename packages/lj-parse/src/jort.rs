//! Tunisia's Journal officiel (JORT), its French edition: an issue's day, read from its masthead,
//! and the acts it publishes, cut from the OCR markdown jort.tn serves of each issue.

use std::sync::LazyLock;

use regex::Regex;

const MONTHS: &str =
    "janvier|f[ée]vrier|mars|avril|mai|juin|juillet|ao[ûu]t|septembre|octobre|novembre|d[ée]cembre";

static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)\b(\d{{1,2}})\s*(?:er)?\s+({MONTHS})\s+(\d{{4}})\b"
    ))
    .expect("regex")
});

fn day_of(d: &str, month: &str, year: &str) -> Option<String> {
    lj_core::dates::parse_date_fr(&format!("{d} {} {year}", month.to_lowercase()))
        .map(|d| d.to_string())
}

/// The issue's day, the first Gregorian day its masthead prints in `year` or the year after:
/// `Mardi 12 Mars 1985`, `Vendredi 25 dhoulhijja 1425 – 4 février 2005`.
pub fn jort_issue_day(markdown: &str, year: i32) -> Option<String> {
    let head: String = markdown.chars().take(2500).collect();
    DAY.captures_iter(&head).find_map(|c| {
        let y: i32 = c[3].parse().ok()?;
        (y == year || y == year + 1)
            .then(|| day_of(&c[1], &c[2], &c[3]))
            .flatten()
    })
}

/// What an act's heading opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JortNature {
    Loi,
    LoiOrganique,
    LoiConstitutionnelle,
    DecretLoi,
    Decret,
    Arrete,
}

impl JortNature {
    pub fn nature(self) -> &'static str {
        match self {
            Self::Loi => "LOI",
            Self::LoiOrganique => "LOI_ORGANIQUE",
            Self::LoiConstitutionnelle => "LOI_CONSTITUTIONNELLE",
            Self::DecretLoi => "DECRET_LOI",
            Self::Decret => "DECRET",
            Self::Arrete => "ARRETE",
        }
    }

    /// The uid's code: the laws of every kind share one series of numbers.
    pub fn code(self) -> &'static str {
        match self {
            Self::Loi | Self::LoiOrganique | Self::LoiConstitutionnelle => "LOI",
            Self::DecretLoi => "DECRET-LOI",
            Self::Decret => "DECRET",
            Self::Arrete => "ARRETE",
        }
    }

    fn of(word: &str) -> Self {
        let w = lj_fold::fold(word).to_uppercase().replace('-', " ");
        let w: Vec<&str> = w.split_whitespace().collect();
        match w.as_slice() {
            ["LOI", "ORGANIQUE", ..] => Self::LoiOrganique,
            ["LOI", "CONSTITUTIONNELLE", ..] => Self::LoiConstitutionnelle,
            ["LOI", ..] => Self::Loi,
            ["DECRET", "LOI", ..] => Self::DecretLoi,
            ["DECRET", ..] => Self::Decret,
            _ => Self::Arrete,
        }
    }
}

/// One act an issue publishes, as its heading names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JortAct {
    pub nature: JortNature,
    /// As printed, `85-10`, `2016-1`; `None` for an arrêté, and for a decree of 1957 or 1958.
    pub number: Option<String>,
    /// The act's own day, `YYYY-MM-DD`: an arrêté of several days takes the last.
    pub day: String,
    /// The heading and the lines of title that follow it, to the first blank line.
    pub title: String,
    /// The act's markdown, from its heading to the next act or section.
    pub text: String,
}

const NATURE: &str = r"(?i:loi\s+organique|loi\s+constitutionnelle|loi|d[ée]cret[\s-]+loi|d[ée]cret\s+gouvernemental|d[ée]cret\s+pr[ée]sidentiel|d[ée]cret|arr[êe]t[ée]s?(?:\s+(?:conjoint|r[ée]publicain))?)";

/// A numbered heading: `Loi n° 85-10 du 5 mars 1985`, `DECRET N° 69-60 du 25 février 1960`.
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^({NATURE})\s+(?i:n)\s*[°º]\s*(\d{{2,4}}\s*-\s*\d{{1,4}})\s+(?i:du)\s+(\d{{1,2}})\s*(?i:er)?\s+((?i:{MONTHS}))\s+(\d{{4}})"
    ))
    .expect("regex")
});

/// A heading with no number, its issuer before its day: `Arrêté du ministre des finances du 10
/// février 1975`, `Arrêtés du ministre de l'agriculture des 26 et 28 janvier 2005`.
static UNNUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^({NATURE})\b[^\n]{{0,400}}?\b(?i:du|des)\s+(?:\d{{1,2}}\s*(?i:er)?\s*(?:,|(?i:et))\s*)*(\d{{1,2}})\s*(?i:er)?\s+((?i:{MONTHS}))\s+(\d{{4}})"
    ))
    .expect("regex")
});

/// A summary line, its page at its end: `… portant création de l'office national de télédiffusion. 196`.
static SUMMARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\s|\.{2,}|…)\d{1,4}\s*$").expect("regex"));

/// A line that closes an act without opening one: a nomination's `Par décret n° …`, an issuer's
/// heading, a section of individual measures.
static CLOSER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:Par\s+(?i:d[ée]cret|arr[êe]t[ée]|d[ée]cision)\b|(?:MINIST[EÈ]RES?|PR[EÉ]SIDENCE|PREMIER\s+MINIST[EÈ]RE|SECR[EÉ]TARIAT\s+D|SECR[EÉ]TARIAT\s+G[EÉ]N[EÉ]RAL|CHEF\s+DU\s+GOUVERNEMENT|NOMINATIONS?|CESSATIONS?|MUTATIONS?|TRIBUNAL\s+IMMOBILIER)\b[^\p{Ll}]*$)")
        .expect("regex")
});

/// An issuer's heading in mixed case, a markdown heading of its own: `# Ministère du Transport`.
static ISSUER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^#+\s*(?:Minist[èe]res?|Pr[ée]sidence|Premier\s+Minist[èe]re|Secr[ée]tariat)\b")
        .expect("regex")
});

/// The line that ends an issue's official part.
static UNOFFICIAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^AVIS\s+ET\s+COMMUNICATIONS\s*$").expect("regex"));

/// The page's furniture: its marker, its rule, its running head and its number.
static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:<!--\s*page:\d+\s*-->|-{3,}|page\s+\d{1,4}|n\s*[°º]\s*\d{1,3}|journal\s+officiel\s+de\s+la\s+r[ée]publique\s+tunisienne\s*[-\x{2013}\x{2014}][^\n]{0,60}\d{4}|!\[[^\]]*\]\([^)]*\))$")
        .expect("regex")
});

/// The OCR's superscript, `1$^{er}$`.
static SUPERSCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\^\{([^}$]{1,4})\}\$").expect("regex"));

/// A line as its markdown heading or emphasis leaves it.
fn bare(line: &str) -> &str {
    line.trim_start_matches(['#', ' ', '*', '_'])
        .trim_end_matches(['*', '_', ' '])
}

struct Head {
    line: usize,
    nature: JortNature,
    number: Option<String>,
    day: String,
}

fn head(line: &str, at: usize) -> Option<Head> {
    if SUMMARY.is_match(line) {
        return None;
    }
    if let Some(c) = NUMBERED.captures(line) {
        return Some(Head {
            line: at,
            nature: JortNature::of(&c[1]),
            number: Some(c[2].split_whitespace().collect()),
            day: day_of(&c[3], &c[4], &c[5])?,
        });
    }
    let c = UNNUMBERED.captures(line)?;
    Some(Head {
        line: at,
        nature: JortNature::of(&c[1]),
        number: None,
        day: day_of(&c[2], &c[3], &c[4])?,
    })
}

fn closes(raw: &str) -> bool {
    CLOSER.is_match(bare(raw)) || ISSUER.is_match(raw.trim_start())
}

/// The acts an issue's markdown publishes, each from its heading to the next one, to a line that
/// [`closes`] it, or to the first « AVIS ET COMMUNICATIONS » past the issue's first third. A
/// summary line opens none; an act is kept once, at its last heading.
pub fn jort_acts(markdown: &str) -> Vec<JortAct> {
    let markdown = SUPERSCRIPT.replace_all(markdown, "$1");
    let lines: Vec<&str> = markdown
        .lines()
        .map(str::trim)
        .filter(|l| !FURNITURE.is_match(bare(l)))
        .collect();
    let end = (lines.len() / 3..lines.len())
        .find(|&i| UNOFFICIAL.is_match(bare(lines[i])))
        .unwrap_or(lines.len());
    let heads: Vec<Head> = (0..end).filter_map(|i| head(bare(lines[i]), i)).collect();
    let mut acts: Vec<JortAct> = Vec::new();
    for (k, h) in heads.iter().enumerate() {
        let limit = heads.get(k + 1).map_or(end, |n| n.line);
        let stop = (h.line + 1..limit)
            .find(|&i| closes(lines[i]))
            .unwrap_or(limit);
        let mut title = vec![bare(lines[h.line]).to_string()];
        for l in &lines[h.line + 1..stop] {
            let b = bare(l);
            if b.is_empty() || title.len() > 6 {
                break;
            }
            title.push(b.to_string());
        }
        let act = JortAct {
            nature: h.nature,
            number: h.number.clone(),
            day: h.day.clone(),
            title: title.join(" "),
            text: lines[h.line..stop].join("\n"),
        };
        let same = |a: &JortAct| match (&a.number, &act.number) {
            (Some(x), Some(y)) => a.nature.code() == act.nature.code() && x == y,
            (None, None) => {
                a.nature == act.nature
                    && a.day == act.day
                    && lj_fold::fold(&a.title) == lj_fold::fold(&act.title)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_issue_day_is_the_mastheads_gregorian_day_in_the_catalogs_year() {
        assert_eq!(
            jort_issue_day(
                "Vendredi 25 dhoulhijja 1425 \u{2013} 4 février 2005\n\n148ème année\n\nN° 10",
                2005
            )
            .as_deref(),
            Some("2005-02-04")
        );
        assert_eq!(
            jort_issue_day(
                "N° 10 \u{2014} 103e Année\n\nVendredi 26 Février - Mardi 1er Mars 1960 (28 Chaubane - 3 Ramadan 1379)",
                1960
            )
            .as_deref(),
            Some("1960-03-01")
        );
    }

    #[test]
    fn an_issue_is_cut_at_each_dated_heading_and_its_summary_and_nominations_open_none() {
        let md = "\
<!-- page:1 -->
# Sommaire

## Lois

LOI N° 85-10 du 5 mars 1985, portant ratification de l'Accord conclu avec le Sénégal 358

Arrêté du ministre de la justice et des droits de l'Homme du 28 janvier 2005, relatif à l'immatriculation foncière obligatoire. 288

---

<!-- page:2 -->
## Lois

Loi N° 85-10 du 5 mars 1985, portant ratification de l'Accord conclu avec le Sénégal (1).

Au nom du peuple,

Article Premier. \u{2014} Sont ratifiés l'Accord et l'échange de lettres.

Fait au Palais de Carthage, le 5 mars 1985

Page 358
Journal Officiel de la République Tunisienne \u{2014} Mardi 12 Mars 1985
N° 20

---

# MINISTERE DE LA JUSTICE ET DES DROITS DE L'HOMME

NOMINATION

Par décret n° 2005-162 du 28 janvier 2005.

Monsieur Ali Ben Salah est nommé chef de service.

Arrêté du ministre de la justice et des droits de l'Homme du 28 janvier 2005, relatif à l'immatriculation foncière obligatoire.

Le ministre de la justice,

Article premier. \u{2014} Il sera procédé à l'immatriculation.

# Ministère du Transport

DECRET N° 69-60 du 25 février 1960 (27 chaubane 1379), portant affectation d'un terrain.

Article premier. \u{2014} Est affecté le terrain.

Arrêtés du ministre de l'agriculture et des ressources hydrauliques des 26 et 28 janvier 2005, portant ouverture de la procédure de réaménagement foncier.

Article premier. \u{2014} Est ouverte la procédure.

Décret-loi n° 2011-106 du 22 octobre 2011, modifiant le code de procédure pénale.

Article premier. \u{2014} Est modifié.

AVIS ET COMMUNICATIONS

Décret n° 99-1 du 1er janvier 1999 cité dans un avis.
";
        let acts = jort_acts(md);
        let got: Vec<(JortNature, Option<&str>, &str)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_deref(), a.day.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (JortNature::Loi, Some("85-10"), "1985-03-05"),
                (JortNature::Arrete, None, "2005-01-28"),
                (JortNature::Decret, Some("69-60"), "1960-02-25"),
                (JortNature::Arrete, None, "2005-01-28"),
                (JortNature::DecretLoi, Some("2011-106"), "2011-10-22"),
            ]
        );
        assert!(acts[0].text.contains("Sont ratifiés"));
        assert!(!acts[0].text.contains("Page 358"));
        assert!(!acts[0].text.contains("MINISTERE"));
        assert!(!acts[0].text.contains("Ali Ben Salah"));
        assert!(acts[1].text.contains("Il sera procédé"));
        assert!(!acts[1].text.contains("Ministère du Transport"));
        assert_eq!(
            acts[1].title,
            "Arrêté du ministre de la justice et des droits de l'Homme du 28 janvier 2005, relatif à l'immatriculation foncière obligatoire."
        );
        assert!(!acts[4].text.contains("cité dans un avis"));
    }
}
