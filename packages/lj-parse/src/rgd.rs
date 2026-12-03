//! The Conseil d'État's and the Tribunal des conflits' decisions the Revue générale du droit
//! publishes: its post titles carry the court, formation, day, name, numbers and Recueil page.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::lebon::LebonCourt;

pub const RGD_SOURCE: &str = "rgd";

/// One post of the Revue générale du droit.
#[derive(Debug, Clone)]
pub struct RgdPost {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// The `juridiction` terms, by slug.
    pub terms: Vec<String>,
    pub html: String,
}

/// What a title and the post's terms say of the decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgdHead {
    pub court: LebonCourt,
    pub formation: Option<String>,
    pub kind: Option<&'static str>,
    pub date: String,
    pub name: Option<String>,
    pub numbers: Vec<String>,
    pub recueil_page: Option<u32>,
    pub tables_page: Option<u32>,
    /// `A` published in the Recueil, `B` mentioned in its tables, `C` unpublished.
    pub publication: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RgdRefused {
    OtherCourt,
    NoDate,
}

/// One row of a listing page.
pub fn rgd_post(row: &Value, term_slug: impl Fn(i64) -> Option<String>) -> Result<RgdPost, String> {
    let id = row["id"].as_i64().ok_or("a post without id")?;
    let text = |key: &str| {
        row[key]["rendered"]
            .as_str()
            .map(str::to_string)
            .ok_or(format!("post {id} without {key}"))
    };
    let terms = row["juridiction"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_i64)
                .filter_map(&term_slug)
                .collect()
        })
        .unwrap_or_default();
    Ok(RgdPost {
        id,
        url: row["link"]
            .as_str()
            .ok_or(format!("post {id} without link"))?
            .to_string(),
        title: inline(&text("title")?),
        terms,
        html: text("content")?,
    })
}

pub fn rgd_source_uid(post_id: i64) -> String {
    format!("{RGD_SOURCE}/{post_id}")
}

/// The court, formation, day, name, numbers and pages of a post. The court comes from its terms,
/// else from the title's head when the post carries none.
pub fn rgd_head(title: &str, terms: &[String]) -> Result<RgdHead, RgdRefused> {
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:(1er|\d{1,2})\s*(?:er)?\s*(janv[a-z]*|f[ée]v[a-zé]*|mars|avr[a-z]*|mai|juin|juil[a-z]*|ao[uû]t|sept?[a-z]*|oct[a-z]*|nov[a-z]*|d[ée]c[a-zé]*)\.?\s*(\d{4})|(\d{2})/(\d{2})/(\d{4}))\b")
            .expect("regex")
    });
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\s*(?:(conseil d'[ée]tat|ce)\b|(tribunal des conflits|tc)\b)")
            .expect("regex")
    });
    let title = title
        .replace(['\u{2019}', '\u{b4}'], "'")
        .replace('\u{b8}', ",");
    let court = if terms.iter().any(|t| t == "tribunal-conflits") {
        LebonCourt::Tc
    } else if terms.iter().any(|t| t.starts_with("conseil-etat")) {
        LebonCourt::Ce
    } else if terms.is_empty() {
        match HEAD.captures(&title) {
            Some(c) if c.get(1).is_some() => LebonCourt::Ce,
            Some(_) => LebonCourt::Tc,
            None => return Err(RgdRefused::OtherCourt),
        }
    } else {
        return Err(RgdRefused::OtherCourt);
    };
    let date = DATE.captures(&title).ok_or(RgdRefused::NoDate)?;
    let whole = date.get(0).expect("match");
    let (day, month, year) = match date.get(1) {
        Some(day) => (
            day.as_str().trim_end_matches("er").parse().ok(),
            month(&date[2]),
            date[3].parse().ok(),
        ),
        None => (
            date[4].parse().ok(),
            date[5].parse().ok(),
            date[6].parse().ok(),
        ),
    };
    let iso = match (day, month, year) {
        (Some(d), Some(m), Some(y)) => {
            jiff::civil::Date::new(y, m, d).map_err(|_| RgdRefused::NoDate)?
        }
        _ => return Err(RgdRefused::NoDate),
    }
    .to_string();
    let (formation, kind) = formation(court, terms, &title[..whole.start()]);
    let tail = title[whole.end()..]
        .trim_start_matches([',', ' ', '.'])
        .to_string();
    let (mut recueil_page, mut tables_page, mut publication) = (None, None, None);
    let mut strip_marks = |mut tail: String| {
        while let Some((rest, mark)) = strip_mark(&tail) {
            match mark {
                Mark::Recueil(p) => {
                    recueil_page = recueil_page.or(p);
                    publication = publication.or(Some("A"));
                }
                Mark::Tables(p) => {
                    tables_page = tables_page.or(p);
                    publication = publication.or(Some("B"));
                }
                Mark::Unpublished => publication = publication.or(Some("C")),
            }
            tail = rest;
        }
        tail
    };
    static CONCLUSIONS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i),?\s*concl\.\s+[^,]*$").expect("regex"));
    let tail = strip_marks(tail);
    let tail = CONCLUSIONS.replace(&tail, "");
    let (rest, numbers) = strip_numbers(&tail, court);
    let rest = strip_marks(rest);
    let name = CONCLUSIONS.replace(&rest, "");
    let name = name
        .trim()
        .trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':') || c.is_whitespace())
        .to_string();
    Ok(RgdHead {
        court,
        formation,
        kind,
        date: iso,
        name: (!name.is_empty()).then_some(name),
        numbers,
        recueil_page,
        tables_page,
        publication,
    })
}

/// A month as the titles write it, typos included (« novmbre », « juiller », « juill. »).
fn month(written: &str) -> Option<i8> {
    let m = lj_fold::fold(written);
    [
        ("jan", 1),
        ("fe", 2),
        ("mar", 3),
        ("av", 4),
        ("mai", 5),
        ("juin", 6),
        ("juil", 7),
        ("ao", 8),
        ("se", 9),
        ("oc", 10),
        ("no", 11),
        ("de", 12),
    ]
    .iter()
    .find(|(prefix, _)| m.starts_with(prefix))
    .map(|(_, n)| *n)
}

/// The formation and the kind of decision a Conseil d'État post names: Assemblée and Section
/// from the terms or the title, else the chambers as the title writes them.
fn formation(
    court: LebonCourt,
    terms: &[String],
    before_date: &str,
) -> (Option<String>, Option<&'static str>) {
    static CHAMBERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\d+\s*(?:e|è|er|ère|ème)?\b[^,]*?(?:sous-sections? réunies|chambres? réunies|sous-section jugeant seule|chambre jugeant seule)")
            .expect("regex")
    });
    if court == LebonCourt::Tc {
        return (None, None);
    }
    let has = |slug: &str| terms.iter().any(|t| t == slug);
    let words: Vec<String> = lj_fold::fold(before_date)
        .split(|c: char| c == ',' || c == '.' || c.is_whitespace())
        .map(str::to_string)
        .collect();
    let word = |w: &str| words.iter().any(|x| x == w);
    let kind = if has("ordonnance") || word("ord") || word("ordonnance") {
        Some("Ordonnance")
    } else if has("conseil-etat-avis") || word("avis") {
        Some("Avis")
    } else {
        None
    };
    let formation = if has("conseil-etat-assemblee") || word("assemblee") || word("ass") {
        Some("Assemblée".to_string())
    } else if has("conseil-etat-section") || word("section") || word("sect") {
        Some("Section".to_string())
    } else {
        CHAMBERS
            .find(before_date)
            .map(|m| m.as_str().replace(['\u{2013}', '\u{2014}'], "-"))
    };
    (formation, kind)
}

enum Mark {
    Recueil(Option<u32>),
    Tables(Option<u32>),
    Unpublished,
}

/// The last publication mark of a title's tail, and what is left before it. A lone « T », « rec »,
/// « non » or « p. 433 » counts after a comma only, where no name ends.
fn strip_mark(tail: &str) -> Option<(String, Mark)> {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        let recueil = r"(?:recueil|receuil|rec\.?)(?:\s+lebon)?";
        let pages = r"(?:\s*(?:-|et|,)\s*\d+)*";
        Regex::new(&format!(
            r"(?i)(?:(?:^|[,;\s(])\s*(?:(?P<rec>(?:publi[ée]e?|mentionn[ée]e?)\s+(?:au|dans le)\s+{recueil}|recueil\s+lebon)|(?P<tab>(?:publi[ée]e?|pubi[ée]e?|mentionn[ée]e?|[àa] mentionner)\s+(?:aux|dans les|au)\s+tables?(?:\s+du\s+{recueil})?|mentionn[ée]e?\s+aux)|(?P<un>non\s+publi[ée]e?(?:\s+au\s+{recueil})?|ind?[ée]dite?(?:\s+au\s+{recueil})?)|(?:rec\.?|recueil|leb\.?|lebon)\s*,?\s*(?:\d{{4}}\s*-\s*\d{{4}}\s+)?(?:p?\.\s*|p\s*)?(?P<recp>\d+){pages}|(?:(?:(?:rec\.?|recueil)\s*,?\s*)?(?:t\.?|tables?)|mentionn[ée]e?\s+aux\s+tables?)\s*,?\s*(?:p\.?\s*)?(?P<tabp>\d+){pages})|,\s*(?:(?P<t>t)|(?P<r>rec|recueil|publi[ée]e?)|(?P<n>non)|p\.\s*(?P<pp>\d+){pages}))\s*[.)]?\s*$"
        ))
        .expect("regex")
    });
    let c = MARK.captures(tail)?;
    let rest = tail[..c.get(0).expect("match").start()].to_string();
    let page = |name: &str| c.name(name).and_then(|m| m.as_str().parse().ok());
    let has = |name: &str| c.name(name).is_some();
    let mark = if has("rec") || has("r") {
        Mark::Recueil(None)
    } else if has("tab") || has("t") {
        Mark::Tables(None)
    } else if has("un") || has("n") {
        Mark::Unpublished
    } else if has("recp") || has("pp") {
        Mark::Recueil(page("recp").or(page("pp")))
    } else {
        Mark::Tables(page("tabp"))
    };
    Some((rest, mark))
}

/// The docket numbers a title's tail writes (« requête numéro 41221 », « req. n°98647 et n°98820 »,
/// « numéro de requête 371554 », « n° C3412 », « numéros 41971 41972 », « n°401 214 »), wherever
/// they sit between its commas, else bare numbers standing alone between two or closing the name; and
/// what is left once they are taken out. An empty « requête numéro » goes.
fn strip_numbers(tail: &str, court: LebonCourt) -> (String, Vec<String>) {
    static DOCKET: LazyLock<Regex> = LazyLock::new(|| {
        let num = r"(?:num[ée]ros?|numr[ée]ro|nuemor|n[°˚º]s?|nos?\.?)";
        let token = r"[A-Z]?\s?\d(?:[\d.]|\s\d)*";
        let list = format!(
            r"{token}(?:\s*(?:,|;|et|-|à)\s*(?:{num}\s*)?{token})*(?:\s+et\s+(?:autres|a\.))?"
        );
        let request = r"(?:requ[êe]te?s?|reqûete|req\.?)";
        Regex::new(&format!(
            r"(?i)(?:^|[,\s])\s*(?:(?:(?:{request}|d[ée]cisions?|pourvois?|recours|avis)\s*{num}|{num}\s*(?:de\s+)?requ[êe]tes?)\s*,?\s*(?:(?P<a>{list})|,|$)|{request}\s+(?P<b>{list}))|(?:^|,)\s*{num}\s*(?P<c>{list})|\s{num}\s*(?P<d>{list})\s*$"
        ))
        .expect("regex")
    });
    static ONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bC?(?:\d{1,3}(?:[. ]\d{3})+\b|\d+)").expect("regex"));
    static BARE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|,)\s*(?P<a>C?\d{4,7}(?:\s+\d{4,7})*)\s*(?:,|$)|\s(?P<b>\d{5,7}(?:\s+\d{5,7})*)\s*$")
                .expect("regex")
    });
    let mut found: Vec<_> = DOCKET.captures_iter(tail).collect();
    if found.is_empty() {
        found.extend(BARE.captures(tail));
    }
    if found.is_empty() {
        return (tail.to_string(), Vec::new());
    }
    let mut numbers: Vec<String> = Vec::new();
    let mut rest = String::with_capacity(tail.len());
    let mut at = 0;
    for c in &found {
        let whole = c.get(0).expect("match");
        rest.push_str(&tail[at..whole.start()]);
        rest.push(',');
        at = whole.end();
        let list = ["a", "b", "c", "d"].iter().find_map(|g| c.name(g));
        for n in ONE.find_iter(list.map_or("", |m| m.as_str())) {
            let n = docket(n.as_str(), court);
            if !n.is_empty() && !numbers.contains(&n) {
                numbers.push(n);
            }
        }
    }
    rest.push_str(&tail[at..]);
    let rest = rest
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    (rest, numbers)
}

/// A number as the registry writes it, digits alone, a Tribunal des conflits letter kept (`C3412`).
fn docket(raw: &str, court: LebonCourt) -> String {
    let kept: String = raw.chars().filter(char::is_ascii_alphanumeric).collect();
    match court {
        LebonCourt::Tc => kept.to_ascii_uppercase(),
        LebonCourt::Ce => kept,
    }
}

/// A post's text, a line per paragraph, the page builder's shortcodes dropped.
pub fn rgd_text(html: &str) -> String {
    static SHORTCODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[/?[a-z_]+[^\]]*\]").expect("regex"));
    crate::html_text(html)
        .lines()
        .map(|l| SHORTCODE.replace_all(l, "").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn inline(html: &str) -> String {
    crate::html_text(html)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn rgd_source_fields(post: &RgdPost, head: &RgdHead) -> Value {
    json!({
        "url_site": post.url,
        "post": post.id,
        "title": post.title,
        "court": head.court.jurisdiction_type(),
        "formation": head.formation,
        "type": head.kind,
        "decision_date": head.date,
        "numbers": head.numbers,
        "case_name": head.name,
        "recueil_page": head.recueil_page,
        "tables_page": head.tables_page,
        "publication": head.publication,
    })
}

pub(crate) fn source_uid_is_rgd(source_uid: &str) -> bool {
    source_uid.starts_with("rgd/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(title: &str, terms: &[&str]) -> RgdHead {
        let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
        rgd_head(title, &terms).unwrap()
    }

    #[test]
    fn a_title_gives_its_formation_day_name_number_and_page() {
        let h = head(
            "Conseil d'Etat, Section, 26 juillet 1918, Epoux Lemonnier, requête numéro 49595, rec. p. 761",
            &["conseil-etat", "conseil-etat-section"],
        );
        assert_eq!(h.court, LebonCourt::Ce);
        assert_eq!(h.formation.as_deref(), Some("Section"));
        assert_eq!(h.date, "1918-07-26");
        assert_eq!(h.name.as_deref(), Some("Epoux Lemonnier"));
        assert_eq!(h.numbers, ["49595"]);
        assert_eq!((h.recueil_page, h.publication), (Some(761), Some("A")));
    }

    #[test]
    fn a_docket_written_anywhere_in_the_tail_leaves_the_name() {
        type Case<'a> = (
            &'a str,
            &'a str,
            &'a [&'a str],
            Option<u32>,
            Option<u32>,
            Option<&'a str>,
        );
        let cases: [Case; 13] = [
            ("Conseil d’Etat, SSR., 8 août 2008, Assistance publique Hôpitaux de Marseille, requête numéro 272033, publié aux tables",
                "Assistance publique Hôpitaux de Marseille", &["272033"], None, None, Some("B")),
            ("Conseil d’Etat, Section, 29 avril 1987, requête numéro 61015, Banque populaire de la région économique de Strasbourg, rec. p. 58",
                "Banque populaire de la région économique de Strasbourg", &["61015"], Some(58), None, Some("A")),
            ("CE, Ass., 5 mai 1976, Safer d’Auvergne contre Bernette, req. n°98647 et n°98820",
                "Safer d'Auvergne contre Bernette", &["98647", "98820"], None, None, None),
            ("CE, Ass., 23 novembre 1984, Roujansky et autres, req. n°60106 et autres",
                "Roujansky et autres", &["60106"], None, None, None),
            ("Conseil d’Etat, SSR., 9 février 2005, Centre hospitalier Emile Y, requête numéro 255990, non publié au recueil",
                "Centre hospitalier Emile Y", &["255990"], None, None, Some("C")),
            ("Conseil d’Etat, ORD, 1 mai 1822, Laffitte, requête numéro 5363, Rec. 1821-1825 p. 202",
                "Laffitte", &["5363"], Some(202), None, Some("A")),
            ("Tribunal des conflits, 22 janvier 1955, Naliato c/ État n° 1511",
                "Naliato c/ État", &["1511"], None, None, None),
            ("Conseil d’Etat, du 23 octobre 1970, Clot et société Orefice 73763 76415, publié au recueil Lebon",
                "Clot et société Orefice", &["73763", "76415"], None, None, Some("A")),
            ("Conseil d’Etat, Assemblée, 16 novembre 1956, Villa, 25627, p. 433",
                "Villa", &["25627"], Some(433), None, Some("A")),
            ("Conseil d’Etat, SSR., 31 juillet 1996, Gotti, requête numéro 167686, T. p. 797-884",
                "Gotti", &["167686"], None, Some(797), Some("B")),
            ("CE, Juge des référés, 12 mars 2014, Kaibo, requête numéro, 375956, publié au recueil",
                "Kaibo", &["375956"], None, None, Some("A")),
            ("Conseil d’Etat, Section, 11 janvier 1935, Colombino, rec. p. 44",
                "Colombino", &[], Some(44), None, Some("A")),
            ("Conseil d'Etat, 3 mai 1950, Ministre de l'intérieur c. M. T.",
                "Ministre de l'intérieur c. M. T", &[], None, None, None),
        ];
        for (title, name, numbers, recueil, tables, publication) in cases {
            let h = head(title, &[]);
            assert_eq!(
                (
                    h.name.as_deref(),
                    h.numbers.as_slice(),
                    h.recueil_page,
                    h.tables_page,
                    h.publication
                ),
                (
                    Some(name),
                    numbers
                        .iter()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .as_slice(),
                    recueil,
                    tables,
                    publication
                ),
                "{title}"
            );
        }
    }

    #[test]
    fn the_titles_shapes_across_eras() {
        type Case<'a> = (
            &'a str,
            &'a [&'a str],
            &'a str,
            &'a str,
            &'a [&'a str],
            Option<u32>,
            Option<u32>,
            Option<&'a str>,
        );
        let cases: [Case; 9] = [
            (
                "Conseil d’Etat, 1 février 1901, Descroix et autres boulangers de Poitiers, publié au recueil",
                &["conseil-etat"],
                "1901-02-01",
                "Descroix et autres boulangers de Poitiers",
                &[],
                None,
                None,
                Some("A"),
            ),
            (
                "Conseil d'Etat, Section, 6 novembre 1936, Arrighi, recueil p. 966",
                &["conseil-etat", "conseil-etat-section"],
                "1936-11-06",
                "Arrighi",
                &[],
                Some(966),
                None,
                Some("A"),
            ),
            (
                "Conseil d'Etat, 22 février 1946, Botton, requête numéro, rec. p.58",
                &["conseil-etat"],
                "1946-02-22",
                "Botton",
                &[],
                Some(58),
                None,
                Some("A"),
            ),
            (
                "Tribunal des conflits, 21 juin 2004, Gaec Hayettes et Compagnie d'assurances les Abeilles c/ Sté France Télécom, requête numéro C3412, T. p. 630",
                &["tribunal-conflits"],
                "2004-06-21",
                "Gaec Hayettes et Compagnie d'assurances les Abeilles c/ Sté France Télécom",
                &["C3412"],
                None,
                Some(630),
                Some("B"),
            ),
            (
                "Tribunal des conflits, 12 avril 2010, Société ERDF contre Monsieur et Madame X.., numéro 3718",
                &["tribunal-conflits"],
                "2010-04-12",
                "Société ERDF contre Monsieur et Madame X",
                &["3718"],
                None,
                None,
                None,
            ),
            (
                "Conseil d'Etat, SSR., 25 juin 1975, Biscarrat et Rouquairol, requête numéro 90273, mentionné aux tables",
                &["conseil-etat", "conseil-etat-ssr"],
                "1975-06-25",
                "Biscarrat et Rouquairol",
                &["90273"],
                None,
                None,
                Some("B"),
            ),
            (
                "Conseil d'Etat, 22 févr. 1946, Botton, rec. p. 58",
                &["conseil-etat"],
                "1946-02-22",
                "Botton",
                &[],
                Some(58),
                None,
                Some("A"),
            ),
            (
                "Conseil d'Etat, Section, 30 juin 2000, Association Promouvoir et a., requête numéro 222194 et 222195, publié au recueil",
                &["conseil-etat", "conseil-etat-section"],
                "2000-06-30",
                "Association Promouvoir et a",
                &["222194", "222195"],
                None,
                None,
                Some("A"),
            ),
            (
                "Conseil d’Etat, Assemblée, 28 mai 1954, Barel et a., requêtes numéros 28238 28493 28524 30237 30256, publié au recueil",
                &["conseil-etat", "conseil-etat-assemblee"],
                "1954-05-28",
                "Barel et a",
                &["28238", "28493", "28524", "30237", "30256"],
                None,
                None,
                Some("A"),
            ),
        ];
        for (title, terms, date, name, numbers, recueil, tables, publication) in cases {
            let h = head(title, terms);
            assert_eq!(h.date, date, "{title}");
            assert_eq!(h.name.as_deref(), Some(name), "{title}");
            assert_eq!(h.numbers, numbers, "{title}");
            assert_eq!(h.recueil_page, recueil, "{title}");
            assert_eq!(h.tables_page, tables, "{title}");
            assert_eq!(h.publication, publication, "{title}");
        }
    }

    #[test]
    fn an_untagged_post_takes_its_court_and_chambers_from_the_title() {
        let h = head(
            "Conseil d'État, 6ème \u{2013} 1ère chambres réunies, 11/05/2016, 384608, Inédit au recueil Lebon",
            &[],
        );
        assert_eq!(h.court, LebonCourt::Ce);
        assert_eq!(h.date, "2016-05-11");
        assert_eq!(h.formation.as_deref(), Some("6ème - 1ère chambres réunies"));
        assert_eq!((h.name, h.numbers), (None, vec!["384608".to_string()]));
        assert_eq!(h.publication, Some("C"));
        let h = head(
            "CE, avis, 12 avr. 2013, Mme Fiot, requête numéro 364239, publié au recueil",
            &[],
        );
        assert_eq!((h.date.as_str(), h.kind), ("2013-04-12", Some("Avis")));
        let h = head("Conseil d'Etat, Sous-sections réunies, 2 avril1971, Commune de Condé-sur-Escaut, requête numéro 77859", &[]);
        assert_eq!(h.date, "1971-04-02");
        assert_eq!(h.name.as_deref(), Some("Commune de Condé-sur-Escaut"));
        for (title, date) in [
            ("CE, 8 juill. 1991, Amato, requête numéro 80145, mentionné aux tables", "1991-07-08"),
            ("Conseil d'Etat, Sous-sections réunies, 4 novmbre 1994, Ravinet, requête numéro 107035", "1994-11-04"),
            ("Conseil d'Etat, association Notre affaire à tous contre ministre3 mars 2022, requête numéro 444569", "2022-03-03"),
        ] {
            assert_eq!(head(title, &[]).date, date, "{title}");
        }
        for title in [
            "Conseil d’Etat, Section, 27 janvier 1961, Sieur X., requête numéro 38661, concl. J. Kahn, Rec. p. 60",
            "Conseil d’Etat, 17 février 1888, Sieur X., concl. Levavasseur de Précourt, requête numéro 38661, Rec. p. 148",
        ] {
            let h = head(title, &[]);
            assert_eq!(
                (h.name.as_deref(), h.numbers.as_slice()),
                (Some("Sieur X"), &["38661".to_string()][..]),
                "{title}"
            );
        }
        let h = head(
            "CE, 20 mars 2000, Ministre de l’emploi et de la solidarité, n° 198.097",
            &[],
        );
        assert_eq!(h.numbers, ["198097"]);
        let h = head("Tribunal des Conflits, 15 février 2010,Taharu, requête numéro C3722, publié au recueil", &[]);
        assert_eq!(
            (h.court, h.numbers),
            (LebonCourt::Tc, vec!["C3722".to_string()])
        );
    }

    #[test]
    fn another_court_is_refused() {
        let terms = vec![
            "cour-cassation".to_string(),
            "cour-cassation-1ereciv".to_string(),
        ];
        assert_eq!(
            rgd_head(
                "Cour de cassation, 1e civ., 12 juin 2012, pourvoi numéro 11-18.327",
                &terms
            ),
            Err(RgdRefused::OtherCourt)
        );
    }
}
