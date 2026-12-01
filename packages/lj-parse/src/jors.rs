//! Senegal's Journal officiel on Vie-Publique.sn and its twin portal archives.sn: the issues a
//! listing page gives, and an issue's OCR cut into the acts it publishes.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

const SITE: &str = "https://www.vie-publique.sn";

/// One issue as Vie-Publique.sn lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JorsIssue {
    /// The site's document id, the one key its listing, its page and its file share.
    pub id: u64,
    /// The issue number the title gives, `None` when it gives none.
    pub number: Option<String>,
    /// `YYYY-MM-DD`.
    pub day: String,
    pub title: String,
    pub slug: String,
    /// The file's id and the name it was uploaded under.
    pub file: Option<(String, String)>,
}

impl JorsIssue {
    pub fn pdf_url(&self) -> Option<String> {
        let (id, _) = self.file.as_ref()?;
        Some(format!("{SITE}/docs/{id}/{}.pdf", self.slug))
    }

    pub fn page_url(&self) -> String {
        format!("{SITE}/documents/{}/{}", self.id, self.slug)
    }
}

/// One listing page: its issues and the listing's total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JorsListing {
    pub issues: Vec<JorsIssue>,
    pub total: usize,
}

/// The payload a Nuxt page embeds (`__NUXT_DATA__`, devalue's flat array), resolved to a tree:
/// a value at index `i` refers to `array[i]`, and `["Reactive", i]` wraps the value at `i`.
fn nuxt_payload(html: &str) -> Result<Value, String> {
    static DATA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<script[^>]*id="__NUXT_DATA__"[^>]*>(.*?)</script>"#).expect("regex")
    });
    let raw = DATA
        .captures(html)
        .ok_or("no __NUXT_DATA__ payload")?
        .get(1)
        .expect("a payload")
        .as_str();
    let flat: Vec<Value> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    fn resolve(flat: &[Value], i: usize, depth: usize) -> Value {
        if depth > 64 {
            return Value::Null;
        }
        let at = |v: &Value| match v.as_u64() {
            Some(j) => resolve(flat, j as usize, depth + 1),
            None => Value::Null,
        };
        match flat.get(i) {
            Some(Value::Array(a)) => match a.first().and_then(Value::as_str) {
                Some("Reactive" | "ShallowReactive" | "Ref" | "ShallowRef") if a.len() == 2 => {
                    at(&a[1])
                }
                _ => Value::Array(a.iter().map(at).collect()),
            },
            Some(Value::Object(o)) => {
                Value::Object(o.iter().map(|(k, v)| (k.clone(), at(v))).collect())
            }
            Some(v) => v.clone(),
            None => Value::Null,
        }
    }
    Ok(resolve(&flat, 0, 0))
}

static TITLE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bn\s*[°º]\s*(\d{1,5})\b").expect("regex"));

fn issue(item: &Value) -> Result<JorsIssue, String> {
    let field = |name: &str| {
        item.get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("an issue without {name}: {item}"))
    };
    let title = field("title")?.to_string();
    let file = item.get("file").filter(|f| f.is_object()).and_then(|f| {
        Some((
            f.get("id")?.as_str()?.to_string(),
            f.get("filename_download")?.as_str()?.to_string(),
        ))
    });
    Ok(JorsIssue {
        id: item
            .get("id")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("an issue without id: {item}"))?,
        number: TITLE_NUMBER.captures(&title).map(|c| c[1].to_string()),
        day: field("publish_date")?
            .get(..10)
            .unwrap_or_default()
            .to_string(),
        title,
        slug: field("slug")?.to_string(),
        file,
    })
}

/// The issues of a listing page of the Journal officiel and the listing's total: archives.sn names
/// them `documents`, Vie-Publique.sn `items`.
pub fn jors_listing(html: &str) -> Result<JorsListing, String> {
    let payload = nuxt_payload(html)?;
    let data = payload
        .get("data")
        .and_then(Value::as_object)
        .ok_or("a payload without data")?;
    let (items, total) = data
        .values()
        .find_map(|v| {
            let items = v.get("documents").or_else(|| v.get("items"))?.as_array()?;
            let total = v.get("pagination")?.get("total")?.as_u64()?;
            Some((items, total as usize))
        })
        .ok_or("a page with no listing")?;
    Ok(JorsListing {
        issues: items.iter().map(issue).collect::<Result<_, _>>()?,
        total,
    })
}

/// The issue number an issue's masthead prints, `152e ANNEE - N° 6323`, read from its OCR.
pub fn jors_masthead_number(markdown: &str) -> Option<String> {
    static MASTHEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\bANN[ÉE]E\s*[-\x{2013}\x{2014}.]*\s*N\s*[°º]\s*(\d{3,5})\b")
            .expect("regex")
    });
    let head: String = markdown.chars().take(3000).collect();
    MASTHEAD.captures(&head).map(|c| c[1].to_string())
}

/// What an act's heading opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JorsNature {
    Loi,
    LoiOrganique,
    LoiConstitutionnelle,
    Ordonnance,
    Decret,
    Arrete,
    Decision,
}

impl JorsNature {
    pub fn nature(self) -> &'static str {
        match self {
            Self::Loi => "LOI",
            Self::LoiOrganique => "LOI_ORGANIQUE",
            Self::LoiConstitutionnelle => "LOI_CONSTITUTIONNELLE",
            Self::Ordonnance => "ORDONNANCE",
            Self::Decret => "DECRET",
            Self::Arrete => "ARRETE",
            Self::Decision => "DECISION",
        }
    }

    fn of(word: &str) -> Option<Self> {
        let w = lj_fold::fold(word).to_uppercase();
        let w: Vec<&str> = w.split_whitespace().collect();
        match w.as_slice() {
            ["LOI", "ORGANIQUE", ..] => Some(Self::LoiOrganique),
            ["LOI", "CONSTITUTIONNELLE", ..] => Some(Self::LoiConstitutionnelle),
            ["LOI", ..] => Some(Self::Loi),
            ["ORDONNANCE", ..] => Some(Self::Ordonnance),
            ["DECRET" | "DECERET", ..] => Some(Self::Decret),
            ["ARRETE", ..] => Some(Self::Arrete),
            ["DECISION", ..] => Some(Self::Decision),
            _ => None,
        }
    }
}

/// One act an issue publishes, as its heading names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JorsAct {
    pub nature: JorsNature,
    /// As printed, the letter O a scan reads in a figure written `0`: `64-019`, `2023-850`, `014003`.
    pub number: String,
    /// The act's own day, `YYYY-MM-DD`.
    pub day: Option<String>,
    /// The heading line and the lines of title that follow it, to the first blank line.
    pub title: String,
    /// The act's markdown, from its heading to the next act or the end of the official part.
    pub text: String,
}

/// A heading: its nature at a line's start, an issuer's words, `n°`, the number, an issuer's
/// initials and a comma, then `du` or `en date du` and a day: `DECRET n° 64-019 M.F.-D.I.D. du 13 janvier
/// 1964`, `Arrêté ministériel n° 342 M.INT.-A.P.A. en date du 8 janvier 1964`.
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(LOI\s+ORGANIQUE|LOI\s+CONSTITUTIONNELLE|Loi\s+organique|Loi\s+constitutionnelle|LOI|Loi|ORDONNANCE|Ordonnance|D[ÉE]C[ÉE]?R[ÉE]T|D[ée]cret|ARR[ÊE]T[ÉE]|Arrêté|Arrete|D[ÉE]CISION|Décision)\b[^\n°º0-9]{0,60}?\b[nN](?:\s*[°º'o.]|\s)\s*([0-9OI](?:[0-9A-Za-z./-]|\s*[-\x{2013}]\s*[0-9]|\s+[0-9])*)\s*(?:/?[A-Z][A-Za-z0-9.\-/ ]{0,40}?,?\s+)?(?i:en\s*date\s+)?(?i:du)\s+(\d{1,2})\s*(?:er|ER)?\s*(\p{L}+)\.?\s+(\d{4})",
    )
    .expect("regex")
});

/// A heading cut before its day, `LOI CONSTITUTIONNELLE n° 2008-32`, the day on the next line.
static HEADING_CUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:LOI|Loi|ORDONNANCE|Ordonnance|D[ÉE]C[ÉE]?R[ÉE]T|D[ée]cret|ARR[ÊE]T[ÉE]|Arrêté|D[ÉE]CISION|Décision)\b[^\n°º0-9]{0,60}?\b[nN](?:\s*[°º'o.]|\s)\s*[0-9OI][0-9A-Za-z./ -]*$",
    )
    .expect("regex")
});

/// The line that ends an issue's official part, after which nothing is an act.
static UNOFFICIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*(?:PARTIE\s+NON\s+OFFICIELLE|ANNONCES(?:\s+ET\s+(?:AVIS|COMMUNICATIONS))?\s*$)",
    )
    .expect("regex")
});

/// The mark Vie-Publique.sn prints on the files it regenerated, a line of its own in their OCR.
static SITE_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:vie[- ]?publique(?:\.sn)?(?:\s*[-\x{2013}\x{2014}]\s*ne pas utiliser à des fins commerciales\.?)?|ne pas utiliser à des fins commerciales\.?)$")
        .expect("regex")
});

/// A page's head as a scan reads it: run together, cut short, its page number or day on the line.
static RUNNING_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^\p{L}\d]*(?:\d{1,4}\s+)?JOURNAL\s*OFFICIEL(?:\s*D[A-Z ]*)?(?:\s*[-\x{2013}\x{2014}]+\s*\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})?(?:\s+\d{1,4})?[^\p{L}\d]*$")
        .expect("regex")
});

/// A line printed beside a page's head: its number, the issue's day, the head's end, a dash.
static BESIDE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:\d{1,4}|\d{1,2}(?:er)?\s+(?:janvier|f[ée]vrier|mars|avril|mai|juin|juillet|ao[uû]t|septembre|octobre|novembre|d[ée]cembre)(?:\s+\d{4})?|DU\s*S[ÉE]N[ÉE]GAL|[-\x{2013}\x{2014}])$")
        .expect("regex")
});

/// The mark a phone scanning app prints at the foot of each page.
static SCANNER_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:scann(?:ed|é)\s*)?(?:(?:with|avec)\s*)?cam\s*scanner$").expect("regex")
});

/// A scanned issue's text without its pages' heads, the lines printed beside them, and the
/// scanning app's mark.
pub fn jors_without_running_heads(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut drop: Vec<bool> = lines
        .iter()
        .map(|l| SCANNER_MARK.is_match(l.trim()))
        .collect();
    for (i, l) in lines.iter().enumerate() {
        if !RUNNING_HEAD.is_match(l.trim()) {
            continue;
        }
        drop[i] = true;
        for side in [-1isize, 1] {
            let mut j = i as isize + side;
            for _ in 0..3 {
                let Some(line) = usize::try_from(j).ok().and_then(|j| lines.get(j)) else {
                    break;
                };
                let t = line.trim();
                if !(t.is_empty() || BESIDE_HEAD.is_match(t) || SCANNER_MARK.is_match(t)) {
                    break;
                }
                drop[j as usize] |= !t.is_empty();
                j += side;
            }
        }
    }
    lines
        .iter()
        .zip(drop)
        .filter(|(_, d)| !d)
        .map(|(l, _)| *l)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line as its markdown heading or emphasis leaves it.
fn bare(line: &str) -> &str {
    line.trim_start_matches(['#', ' ', '*', '_'])
        .trim_end_matches(['*', '_', ' '])
}

fn figures(number: &str) -> String {
    let n: String = number
        .split_whitespace()
        .collect::<String>()
        .replace('\u{2013}', "-");
    let mut out = String::new();
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if token.chars().all(|c| matches!(c, '0'..='9' | 'O' | 'I')) {
            out.extend(token.chars().map(|c| match c {
                'O' => '0',
                'I' => '1',
                c => c,
            }));
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for c in n.chars() {
        if matches!(c, '-' | '/' | '.') {
            flush(&mut token, &mut out);
            out.push(c);
        } else {
            token.push(c);
        }
    }
    flush(&mut token, &mut out);
    out.trim_end_matches(['.', '/', '-']).to_string()
}

/// A heading of the early issues, its number first and no day: `N° 60-308 M.J.A.C.S. -
/// ORDONNANCE fixant le statut des notaires.`
static HEADING_NUMBER_FIRST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[nN](?:\s*[°º.]|\s)\s*([0-9OI](?:[0-9A-Za-z./-]|\s*[-\x{2013}]\s*[0-9])*)[^\n]{0,40}?[\s.][-\x{2013}\x{2014}]\s*((?i:LOI\s+ORGANIQUE|LOI|ORDONNANCE|D[ÉE]C[ÉE]?R[ÉE]T|ARR[ÊE]T[ÉE]|D[ÉE]CISION))\b",
    )
    .expect("regex")
});

/// A heading that gives neither its day nor its number first, a title after its number:
/// `Arrêté N°97-1592/MICA-SG portant agrément d'une unité de production`.
static HEADING_UNDATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(LOI\s+ORGANIQUE|LOI|Loi\s+organique|Loi|ORDONNANCE|Ordonnance|D[ÉE]C[ÉE]?R[ÉE]T|D[ée]cret|ARR[ÊE]T[ÉE]|Arrêté|Arrete)\b[^\n°º0-9]{0,60}?\b[nN](?:\s*[°º'o.]|\s)\s*([0-9OI](?:[0-9A-Za-z./-]|\s*[-\x{2013}]\s*[0-9])*)\s*(?:/\s*[A-Z][A-Za-z./-]*)?[\s.]+(?:[-\x{2013}\x{2014}]\s*)?\p{L}",
    )
    .expect("regex")
});

/// An act printed as an extract, its number and its issuer's initials before its nature and its
/// day: `N°94-347/P.RM par décret en date du 15 novembre 1994`, `1172 F.2-B.`, a dash, then `Par
/// arrêté en date du 21 décembre 1966, …`.
static EXTRACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[nN](?:\s*[°º'o.]|\s)\s*)?([0-9OI]{2,}(?:\s*[-.]\s*[0-9OI]+)*(?:/[A-Za-z0-9./-]*[A-Za-z0-9])?)[\s.,]*(?:[A-Z][A-Za-z0-9.\- ]{0,30}?)?[\s.,]*[-\x{2013}\x{2014}]*\s*(?i:par)\s+((?i:d[ée]cr[ée]t|arr[êe]t[ée]|d[ée]cision|ordonnance))\b[^\n]{0,20}?\s+(?i:en\s*date\s+du)\s+(\d{1,2})\s*(?:er|ER)?\s*(\p{L}+)\.?\s+(\d{4})",
    )
    .expect("regex")
});

/// An extract's heading cut after its nature, the rest on the next line.
static EXTRACT_CUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[nN](?:\s*[°º'o.]|\s)\s*)?[0-9OI]{2,}[^\n]{0,60}?(?i:par)\s+(?i:d[ée]cr[ée]t|arr[êe]t[ée]|d[ée]cision|ordonnance)\b",
    )
    .expect("regex")
});

/// The line an act decides on, `DECRETE :`, `ARRÊTE`, `D E C R E T E`, a law's promulgation, or
/// its first or sole article where the journal prints no visa, `**Article premier :**`.
static DISPOSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im)^[#*\s]*(?:D\s*[ÉE]\s*C\s*R\s*[ÈE]\s*T\s*E|A\s*R\s*R\s*[ÊE]\s*T\s*E|O\s*R\s*D\s*O\s*N\s*N\s*E|D\s*[ÉE]\s*C\s*I\s*D\s*E)[\s*:]*$|promulgue\s+la\s+loi|^[#*\s]*(?:Article|ARTICLE)\s+(?:premier|PREMIER|1er|1ER|1|unique|UNIQUE)\b")
        .expect("regex")
});

/// The day an act is signed on, `Bamako, le 28 Octobre 1997`, at a line's start.
static PLACE_SIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?im)^[#*\s]*\p{Lu}[\p{L}' -]{2,30},\s+le\s+(\d{1,2})\s*(?:er)?\s*(\p{L}+)\.?\s+(\d{4})",
    )
    .expect("regex")
});

/// The day an act is signed on, `Fait à Dakar, le 3 septembre 1960`.
static SIGNED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bfait\s+à\s+[^,\n]{1,30},\s+le\s+(\d{1,2})\s*(?:er)?\s*(\p{L}+)\s+(\d{4})")
        .expect("regex")
});

fn day_of(d: &str, month: &str, year: &str) -> Option<String> {
    lj_core::dates::parse_date_fr(&format!("{d} {} {year}", month.to_lowercase()))
        .map(|d| d.to_string())
}

/// A heading read: its line, nature, number and day, the heading as read, and the line its title
/// goes on from.
struct Head {
    line: usize,
    nature: JorsNature,
    number: String,
    day: Option<String>,
    heading: String,
    from: usize,
    /// A heading with neither day nor number first, an act only when its text decides.
    undated: bool,
    extract: bool,
}

/// A line a title or a sentence goes on from, its last word a preposition, an article or a
/// participle: `PORTANT ABROGATION PARTIELLE DU`, `Vu le`.
static GOES_ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:,|\b(?:du|de|des|le|la|les|au|aux|et|vu|portant|modifiant|compl[ée]tant|abrogeant|ratifiant))$")
        .expect("regex")
});

fn head(lines: &[&str], i: usize, end: usize) -> Option<Head> {
    let unmarked = bare(lines[i]).replace('*', "");
    let line = unmarked.as_str();
    if line.ends_with(';') || i > 0 && GOES_ON.is_match(bare(lines[i - 1])) {
        return None;
    }
    let dated = |heading: String, from: usize| {
        let c = HEADING.captures(&heading)?;
        Some(Head {
            line: i,
            nature: JorsNature::of(&c[1])?,
            number: figures(&c[2]),
            day: day_of(&c[3], &c[4], &c[5]),
            heading: heading.clone(),
            from,
            undated: false,
            extract: false,
        })
    };
    if HEADING.is_match(line) {
        return dated(line.to_string(), i + 1);
    }
    if HEADING_CUT.is_match(line) {
        let joined = (i + 1..end)
            .find(|&j| !bare(lines[j]).is_empty())
            .and_then(|at| {
                dated(
                    format!("{line} {}", bare(lines[at]).replace('*', "")),
                    at + 1,
                )
            });
        if joined.is_some() {
            return joined;
        }
    }
    let extract = |heading: String, from: usize| {
        let c = EXTRACT.captures(&heading)?;
        Some(Head {
            line: i,
            nature: JorsNature::of(&c[2])?,
            number: figures(&c[1]),
            day: day_of(&c[3], &c[4], &c[5]),
            heading: heading.clone(),
            from,
            undated: false,
            extract: true,
        })
    };
    if EXTRACT.is_match(line) {
        return extract(line.to_string(), i + 1);
    }
    if EXTRACT_CUT.is_match(line) {
        let joined = (i + 1..end)
            .find(|&j| !bare(lines[j]).is_empty())
            .and_then(|at| {
                let next = bare(lines[at]).replace('*', "");
                let heading = match line.strip_suffix('-') {
                    Some(head) => format!("{head}{next}"),
                    None => format!("{line} {next}"),
                };
                extract(heading, at + 1)
            });
        if joined.is_some() {
            return joined;
        }
    }
    let undated = |nature: &str, number: &str, undated: bool| {
        Some(Head {
            line: i,
            nature: JorsNature::of(nature)?,
            number: figures(number),
            day: None,
            heading: line.to_string(),
            from: i + 1,
            undated,
            extract: false,
        })
    };
    if let Some(c) = HEADING_NUMBER_FIRST.captures(line) {
        return undated(&c[2], &c[1], false);
    }
    let c = HEADING_UNDATED.captures(line)?;
    undated(&c[1], &c[2], true)
}

/// The entry of an issue's summary that names an extract by its number, over three more lines
/// at most, its day and its page dropped: `décret N°94-347/P.RM portant nomination de Conseillers
/// d'Ambassade p.882`.
fn summary_title(before: &[&str], number: &str) -> Option<String> {
    static PAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:\s*\.{2,}\s*|\s+)(?:p\.?\s*)?\d{1,4}\s*$").expect("regex")
    });
    static NATURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:d[ée]cr[ée]t|arr[êe]t[ée]|d[ée]cision|ordonnance)\b").expect("regex")
    });
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:\d{1,2}\s*(?:er)?\s+\p{L}+\.?\s+\d|(?:loi|ordonnance|d[ée]cr[ée]t|arr[êe]t[ée]|d[ée]cision)\b|n\s*[°º]|[0-9OI]{2,}\b)")
            .expect("regex")
    });
    static DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\s*(?:er)?\s+(?:janv|f[ée]v|mars|avr|mai|juin|juil|ao[ûu]|sept|oct|nov|d[ée]c)",
        )
        .expect("regex")
    });
    static ENDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:p\.?\s*\d{1,4}|\.{2,}\s*\d{1,4}|\s\d{2,4})\s*$").expect("regex")
    });
    let key = number.split('/').next()?;
    let names = Regex::new(&format!(
        r"(?i)^(\d{{1,2}}\s*(?:er)?\s+\p{{L}}+\.?\s+(?:\d{{4}}\s+)?)?(?:(?:d[ée]cr[ée]t|arr[êe]t[ée]|d[ée]cision|ordonnance)\b[^\n]{{0,20}}?)?(?:\bn\s*[°º]\s*)?{}\b",
        regex::escape(key)
    ))
    .ok()?;
    (0..before.len()).find_map(|k| {
        let l = bare(before[k]).trim_start_matches(['-', '\u{2022}', ' ']);
        let c = names.captures(l)?;
        if !NATURE.is_match(l) || EXTRACT.is_match(l) || DAY.is_match(&l[c.get(0)?.end()..]) {
            return None;
        }
        let mut t = l[c.get(1).map_or(0, |m| m.end())..].to_string();
        for next in before[k + 1..].iter().take(3) {
            let n = bare(next);
            if n.is_empty() || next.starts_with('#') || ENDS.is_match(&t) || ENTRY.is_match(n) {
                break;
            }
            t = match t.strip_suffix('-') {
                Some(head) => format!("{head}{n}"),
                None => format!("{t} {n}"),
            };
        }
        let t = PAGE.replace(&t, "");
        let mut chars = t.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
    })
}

/// The acts an issue's OCR publishes, each from its heading to the next one. A summary line that
/// names an act without its day opens none; one that names it with its day yields to the act's
/// own heading, which follows it: an act is kept once by nature and number, at its last heading.
/// The official part ends at the first « PARTIE NON OFFICIELLE » or « ANNONCES » past the issue's
/// first third, the summary at its head naming them too. An act whose heading gives no day takes
/// the day it is signed on. The site's mark, on the files it regenerated, is no line of an act.
/// A heading line that ends a visa, or that a title or a sentence runs on to, opens none. A
/// heading that gives neither its day nor its number first opens an act when its text decides.
/// An act printed as an extract takes the title of the summary line naming its number.
pub fn jors_acts(markdown: &str) -> Vec<JorsAct> {
    let lines: Vec<&str> = markdown
        .lines()
        .filter(|l| !SITE_MARK.is_match(bare(l)))
        .collect();
    let end = (lines.len() / 3..lines.len())
        .find(|&i| UNOFFICIAL.is_match(bare(lines[i])) && !lines[i].contains("..."))
        .unwrap_or(lines.len());
    let all: Vec<Head> = (0..end).filter_map(|i| head(&lines, i, end)).collect();
    let ends: Vec<usize> = (0..all.len())
        .map(|k| all.get(k + 1).map_or(end, |n| n.line))
        .collect();
    let heads: Vec<Head> = all
        .into_iter()
        .zip(ends)
        .filter(|(h, to)| !h.undated || DISPOSITIVE.is_match(&lines[h.line..*to].join("\n")))
        .map(|(h, _)| h)
        .collect();
    let mut acts = Vec::new();
    for (k, h) in heads.iter().enumerate() {
        let next = heads.get(k + 1).map_or(end, |n| n.line);
        let text = lines[h.line..next].join("\n");
        let body = &lines[h.from.min(next)..next];
        let mut title = vec![h.heading.clone()];
        for l in body {
            let b = bare(l);
            if b.is_empty() || title.len() > 6 {
                break;
            }
            title.push(b.to_string());
        }
        if h.extract && title.len() == 1 {
            title.extend(
                body.iter()
                    .map(|l| bare(l))
                    .find(|b| !b.is_empty())
                    .map(str::to_string),
            );
        }
        let title = match h.extract {
            true => summary_title(&lines[..h.line], &h.number).unwrap_or_else(|| title.join(" ")),
            false => title.join(" "),
        };
        let day = h.day.clone().or_else(|| {
            SIGNED
                .captures(&text)
                .or_else(|| PLACE_SIGNED.captures(&text))
                .and_then(|c| day_of(&c[1], &c[2], &c[3]))
        });
        let act = JorsAct {
            nature: h.nature,
            number: h.number.clone(),
            day,
            title,
            text,
        };
        if let Some(k) = acts
            .iter()
            .position(|a: &JorsAct| a.nature == act.nature && a.number == act.number)
        {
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
    fn a_heading_whose_issuer_ends_on_a_comma_gives_its_day() {
        let md = "ARRETE MINISTERIEL n° 1030 MC-DPHE, en date du 26 janvier 2000 portant inscription\n\nArticle premier. - Est inscrit.\n\nDECRET n° 84-022 endate du 7 janvier 1984 portant nomination\n\nArticle premier. - Est nommé.\n\nARRÊTÉ MINISTÉRIEL n° 2358 M.F.A.E.-D.F.R.-1. en date du 7 mars 1972 autorisant\n\nArticle premier. - Est autorisé.";
        let acts = jors_acts(md);
        let seen: Vec<(&str, Option<&str>)> = acts
            .iter()
            .map(|a| (a.number.as_str(), a.day.as_deref()))
            .collect();
        assert_eq!(
            seen,
            [
                ("1030", Some("2000-01-26")),
                ("84-022", Some("1984-01-07")),
                ("2358", Some("1972-03-07"))
            ]
        );
    }

    #[test]
    fn a_scanned_issue_loses_its_page_heads_and_what_they_print_beside_them() {
        let text = "Article 9. - Toute demande est adressée au Ministre.\n03 juin 2023\nJOURNAL OFFICIEL DE LA REPUBLIQUE DU SENEGAL\nElle doit être accompagnée :\nau Journal officiel de la République du Sénégal.\nScanned with CamScanner\n1553\n= JOURNALOFFICIELDELA REPUBLIQUEDU SENEGAL\n12\nArrêté ministériel n° 031903 du 04 septembre 2025\nOusmane SONKO\nJOURNAL OFFICIEL DELA REPUBLIQUE\nDU SENEGAL\n29 novembre\n2025\nArticle 2. - Suite.";
        assert_eq!(
            jors_without_running_heads(text),
            "Article 9. - Toute demande est adressée au Ministre.\nElle doit être accompagnée :\nau Journal officiel de la République du Sénégal.\nArrêté ministériel n° 031903 du 04 septembre 2025\nOusmane SONKO\nArticle 2. - Suite."
        );
    }

    #[test]
    fn a_listing_page_resolves_its_payload_and_keeps_each_issue_file() {
        let html = r#"<html><script type="application/json" id="__NUXT_DATA__" data-ssr="true">[{"data":1},{"cms":2},["Reactive",3],{"documents":4,"pagination":11},[5],{"id":6,"title":7,"slug":8,"publish_date":9,"file":10},4886,"Journal Officiel n°366 du 8 février 1964","JO-366-du-08-fevrier-1964","1964-02-08",{"id":12,"filename_download":13},{"total":14},"a41ef59f-3c77-4ddf-a219-eab0bd8210c8","JO 3661 SAMEDI 8 FEVRIER 1964 P. 198-216.pdf",4804]</script></html>"#;
        let listing = jors_listing(html).unwrap();
        assert_eq!(listing.total, 4804);
        let i = &listing.issues[0];
        assert_eq!(i.id, 4886);
        assert_eq!(i.number.as_deref(), Some("366"));
        assert_eq!(i.day, "1964-02-08");
        assert_eq!(
            i.pdf_url().unwrap(),
            "https://www.vie-publique.sn/docs/a41ef59f-3c77-4ddf-a219-eab0bd8210c8/JO-366-du-08-fevrier-1964.pdf"
        );
    }

    #[test]
    fn the_masthead_gives_the_issue_number_the_listing_may_mistype() {
        let md = "152e ANNEE - N° 6323 NUMERO SPECIAL JEUDI 1er FEVRIER 2007\n\n# JOURNAL OFFICIEL";
        assert_eq!(jors_masthead_number(md).as_deref(), Some("6323"));
    }

    #[test]
    fn an_issue_is_cut_at_each_dated_heading_and_its_summary_and_unofficial_part_open_none() {
        let md = "\
## SOMMAIRE
15 janvier... Décret n° 64-024 portant nomination de commandants de cercles... 198
PARTIE NON OFFICIELLE
DECRET N°2016-0775/P-RM DU 07 OCTOBRE 2016 portant nomination ........ 12

# PARTIE OFFICIELLE

**DECERET n° 64-019 M.F.-D.I.D. du 13 janvier 1964**
autorisant la cession de lots à Fann, au profit de l'ASECNA

Le Président de la République,
**Vie-publique.sn - Ne pas utiliser à des fins commerciales**
Vu le décret n° 64-001 du 2 janvier 1964 ;
Article premier. \u{2014} Est autorisée la cession.

# LOI n° 66-O2 du 18 janvier 1966

relative aux loyers

Article premier. \u{2014} Les loyers sont libres.

Arrêté ministériel n° 342 M.INT.-A.P.A. en date du 8 janvier 1964 portant destitution de chefs de village

Article premier. \u{2014} Sont destitués.

# LOI CONSTITUTIONNELLE n° 2008-32

du 7 août 2008 modifiant l'article 33 de la Constitution

Article premier. \u{2014} L'article 33 est modifié.

DECISION n° 1-C-2003 du 11 juin 2003

Article premier. \u{2014} La loi est conforme.

DECRET N°2016-0775/P-RM DU 07 OCTOBRE 2016

Article 1er : Est nommé.

N° 60-308 M.J.A.C.S. \u{2014} ORDONNANCE fixant le statut des notaires.

Article premier. \u{2014} Les notaires sont des officiers publics.

Fait à Dakar, le 3 septembre 1960.

PARTIE NON OFFICIELLE

DÉCRET n° 99-1 du 1er janvier 1999 cité dans une annonce
";
        let acts = jors_acts(md);
        let got: Vec<(JorsNature, &str, Option<&str>)> = acts
            .iter()
            .map(|a| (a.nature, a.number.as_str(), a.day.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (JorsNature::Decret, "64-019", Some("1964-01-13")),
                (JorsNature::Loi, "66-02", Some("1966-01-18")),
                (JorsNature::Arrete, "342", Some("1964-01-08")),
                (
                    JorsNature::LoiConstitutionnelle,
                    "2008-32",
                    Some("2008-08-07")
                ),
                (JorsNature::Decision, "1-C-2003", Some("2003-06-11")),
                (JorsNature::Decret, "2016-0775/P-RM", Some("2016-10-07")),
                (JorsNature::Ordonnance, "60-308", Some("1960-09-03")),
            ]
        );
        assert_eq!(
            acts[0].title,
            "DECERET n° 64-019 M.F.-D.I.D. du 13 janvier 1964 autorisant la cession de lots à Fann, au profit de l'ASECNA"
        );
        assert!(acts[0].text.contains("Est autorisée la cession."));
        assert!(!acts[0].text.contains("fins commerciales"));
        assert_eq!(
            acts[3].title,
            "LOI CONSTITUTIONNELLE n° 2008-32 du 7 août 2008 modifiant l'article 33 de la Constitution"
        );
        assert!(!acts[6].text.contains("cité dans une annonce"));
    }

    #[test]
    fn a_title_run_on_a_visa_a_sentence_and_a_second_number_open_no_act() {
        let md = "\
DECRET N°2025-0900/PM-RM DU 31 DECEMBRE 2025 PORTANT ABROGATION PARTIELLE DU
DECRET N°2023-0583/PM-RM DU 09 OCTOBRE 2023 PORTANT NOMINATION

LE PREMIER MINISTRE,
Vu la Constitution ;
Vu le
Décret N°05-205/P-RM du 04 mai 2005 ;
Article 1er : Les articles 2 et 3 de la
Loi n°96-032 du 12 juin 1996 portant statut sont modifiés.

Décret n°05-502/P-RM portant abrogation du décret n°00-369 /P-RM du 02 août 2000 portant nomination
";
        let acts = jors_acts(md);
        let got: Vec<(&str, Option<&str>)> = acts
            .iter()
            .map(|a| (a.number.as_str(), a.day.as_deref()))
            .collect();
        assert_eq!(got, vec![("2025-0900/PM-RM", Some("2025-12-31"))]);
        assert!(acts[0].text.contains("sont modifiés"));
    }

    #[test]
    fn an_undated_heading_opens_an_act_when_its_text_decides_and_takes_its_signature_s_day() {
        let md = "\
20 Oct. 1997 décret N°97-304/P-RM accordant des grâces collectives p995

Décret N°97-307/P-RM portant nomination d'un conseiller p998

# DECRETS - ARRETES

Décret N°97-304/P-RM accordant des grâces collectives

Le Président de la République,

Vu la Constitution :

# **DECRETE**

**ARTICLE 1er** : Les grâces sont accordées.

Bamako, le 28 Octobre 1997
Le Président de la République

Arrêté N°97/1585/MESSRS-SG Portant nomination du chef du service du courrier

#### ARRETE

ARTICLE 1er : Est nommé chef du service.

Bamako, le 7 octobre 1997

N°89-32/AN-RM - Loi portant autorisation d'approbation de l'Accord

LE PRESIDENT DE LA REPUBLIQUE PROMULGUE LA LOI DONT LA TENEUR SUIT :

KOULOUBA, le 25 Mars 1989
";
        let got: Vec<(JorsNature, String, Option<String>)> = jors_acts(md)
            .into_iter()
            .map(|a| (a.nature, a.number, a.day))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    JorsNature::Decret,
                    "97-304/P-RM".to_string(),
                    Some("1997-10-28".to_string())
                ),
                (
                    JorsNature::Arrete,
                    "97/1585/MESSRS-SG".to_string(),
                    Some("1997-10-07".to_string())
                ),
                (
                    JorsNature::Loi,
                    "89-32/AN-RM".to_string(),
                    Some("1989-03-25".to_string())
                ),
            ]
        );
    }

    #[test]
    fn a_heading_in_bold_or_with_no_visa_opens_an_act() {
        let md = "\
**Arrêté n° 0035** du 01 février 2006 portant réintégration d'un ex agent de la police.

**Article premier :** M. X est réintégré.

**Décret n° 2006 – 018** du 09 Mars 2006 fixant les modalités de contrôle des instruments de mesure

**Article premier :** Le contrôle est organisé.

#### Décret N° 021-2007/PM Portant Statut Particulier de l'administration du Travail

**Article premier :** En application des dispositions de la loi n°93.09 du 18 janvier 1993.

Fait à Nouakchott, le 15 février 2007

# **DECRET N° 2007-022 /PM Fixant le statut particulier des agents diplomatiques.**

**Article premier :** Le présent décret fixe le statut.
";
        let got: Vec<(JorsNature, String, Option<String>)> = jors_acts(md)
            .into_iter()
            .map(|a| (a.nature, a.number, a.day))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    JorsNature::Arrete,
                    "0035".to_string(),
                    Some("2006-02-01".to_string())
                ),
                (
                    JorsNature::Decret,
                    "2006-018".to_string(),
                    Some("2006-03-09".to_string())
                ),
                (
                    JorsNature::Decret,
                    "021-2007/PM".to_string(),
                    Some("2007-02-15".to_string())
                ),
                (JorsNature::Decret, "2007-022".to_string(), None),
            ]
        );
    }

    #[test]
    fn a_heading_whose_n_sign_the_ocr_lost_opens_an_act() {
        let md = "\
# DECRETS - ARRETES ET DECISIONS

N 235/PG-RM.- DECRET portant nomination d'un Chef de Cabinet

DECRETE :

Article premier.- M. Mohamed Sokona N MLE 308 - 39 -V est nommé.

Koulouba, le 8 Août 1986

# LOI N. 86-69/AN-RM. - PORTANT MODIFICATION DU REGIME DE RETRAITE.

LE PRESIDENT DE LA REPUBLIQUE promulgue la loi dont la teneur suit :

Article Premier. - Le régime est modifié.

Koulouba, le 8 Août 1986

# Loi N 86-91/AN-RM portant Code Domanial et Foncier.

Vu la loi n 82-122/AN-RM du 4 février 1983 déterminant les principes ;

LE PRESIDENT DE LA REPUBLIQUE promulgue la loi dont la teneur suit :

Article Premier. - Le domaine national comprend.

Koulouba, le 1er Août 1986
";
        let got: Vec<(JorsNature, String, Option<String>)> = jors_acts(md)
            .into_iter()
            .map(|a| (a.nature, a.number, a.day))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    JorsNature::Decret,
                    "235/PG-RM".to_string(),
                    Some("1986-08-08".to_string())
                ),
                (
                    JorsNature::Loi,
                    "86-69/AN-RM".to_string(),
                    Some("1986-08-08".to_string())
                ),
                (
                    JorsNature::Loi,
                    "86-91/AN-RM".to_string(),
                    Some("1986-08-01".to_string())
                ),
            ]
        );
    }

    #[test]
    fn an_undated_heading_signed_no_or_n_apostrophe_keeps_its_own_number() {
        let md = "\
Loi No82-52/AN-RM portant ratification de l'ordonnance no82-6/PRM du 1er Avril 1982

Article premier : Est ratifiée l'ordonnance.

Koulouba, le 3 juin 1982

Loi n' 75-325 modifiant la loi n' 65-120 du 14 juillet 1965.

Article premier. - La loi est modifiée.

Nouakchott, le 15 décembre 1975
";
        let got: Vec<(String, Option<String>)> = jors_acts(md)
            .into_iter()
            .map(|a| (a.number, a.day))
            .collect();
        assert_eq!(
            got,
            [
                ("82-52/AN-RM".to_string(), Some("1982-06-03".to_string())),
                ("75-325".to_string(), Some("1975-12-15".to_string())),
            ]
        );
    }

    #[test]
    fn an_extract_opens_an_act_titled_by_the_summary_line_naming_its_number() {
        let md = "\
# SOMMAIRE

17 déc. 1966 1170 M.F. \u{2014} Arrêté portant ouverture d'un crédit 39

21 déc. 1966 1172 F 2.-B. \u{2014} Arrêté allouant une pension à Mme Abati Cissé 40

décret N°94-347/P.RM portant nomination de Conseillers d'Ambassade p.882

Arrêté n°97-1113/MJ-SG portant nomina-
tion d'un chef de division p.890

# L O I S

LOI N°94-044 du 8 décembre 1994 autorisant le gouvernement à participer au capital

LE PRESIDENT DE LA REPUBLIQUE promulgue la loi dont la teneur suit :

ARTICLE 1er : L'Etat participe.

Koulouba, le 8 décembre 1994

N°94-347/P.RM par décret en date du 15 novembre 1994

ARTICLE 1er : Les fonctionnaires dont les noms suivent sont nommés.

N°97-1113/MJ-SG par arrêté en date du 3 juin 1997

ARTICLE 1er : Mr Moussa KONE est nommé chef de division.

N°91-2603/MCGE-CAB-PAR ARRETE EN DATE DU 11
JUILLET 1991 :

ARTICLE 1ER : Sont et demeurent abrogées les dispositions.

Par arrêté en date du :

N°96-2011/MAEME-SG par arrêté en date du 13 dé-
cembre 1996.

ARTICLE 1ER : Monsieur Moussa DIARRA est nommé.

1172 F.2-B. \u{2014} Par arrêté en date du 21 décembre 1966, une pension de veuve est allouée.

17 M.F. \u{2014} Par arrêté en date du 17 décembre 1966, une avance est consentie.
";
        let acts = jors_acts(md);
        let got: Vec<(JorsNature, &str, Option<&str>, &str)> = acts
            .iter()
            .map(|a| {
                (
                    a.nature,
                    a.number.as_str(),
                    a.day.as_deref(),
                    a.title.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    JorsNature::Loi,
                    "94-044",
                    Some("1994-12-08"),
                    "LOI N°94-044 du 8 décembre 1994 autorisant le gouvernement à participer au capital"
                ),
                (
                    JorsNature::Decret,
                    "94-347/P.RM",
                    Some("1994-11-15"),
                    "Décret N°94-347/P.RM portant nomination de Conseillers d'Ambassade"
                ),
                (
                    JorsNature::Arrete,
                    "97-1113/MJ-SG",
                    Some("1997-06-03"),
                    "Arrêté n°97-1113/MJ-SG portant nomination d'un chef de division"
                ),
                (
                    JorsNature::Arrete,
                    "91-2603/MCGE-CAB",
                    Some("1991-07-11"),
                    "N°91-2603/MCGE-CAB-PAR ARRETE EN DATE DU 11 JUILLET 1991 : ARTICLE 1ER : Sont et demeurent abrogées les dispositions."
                ),
                (
                    JorsNature::Arrete,
                    "96-2011/MAEME-SG",
                    Some("1996-12-13"),
                    "N°96-2011/MAEME-SG par arrêté en date du 13 décembre 1996. ARTICLE 1ER : Monsieur Moussa DIARRA est nommé."
                ),
                (
                    JorsNature::Arrete,
                    "1172",
                    Some("1966-12-21"),
                    "1172 F 2.-B. \u{2014} Arrêté allouant une pension à Mme Abati Cissé"
                ),
                (
                    JorsNature::Arrete,
                    "17",
                    Some("1966-12-17"),
                    "17 M.F. \u{2014} Par arrêté en date du 17 décembre 1966, une avance est consentie."
                ),
            ]
        );
        assert!(!acts[0].text.contains("nommés"));
    }
}
