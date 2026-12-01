//! The Conseil d'État's and the Tribunal des conflits' decisions the Revue générale du droit
//! publishes: its post titles carry the court, formation, day, name, numbers and Recueil page.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::lebon::LebonCourt;

pub const RGD_SOURCE: &str = "rgd";

/// One post of the listing, as the WordPress REST API serves it.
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
    let title = title.replace(['\u{2019}', '\u{b4}'], "'");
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
    let mut tail = title[whole.end()..]
        .trim_start_matches([',', ' ', '.'])
        .to_string();
    let (mut recueil_page, mut tables_page, mut publication) = (None, None, None);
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
    let (rest, numbers) = strip_numbers(&tail, court);
    let name = rest
        .trim()
        .trim_matches(|c: char| c == ',' || c == '.' || c == ';' || c.is_whitespace())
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

/// The last publication mark of a title's tail, and what is left before it.
fn strip_mark(tail: &str) -> Option<(String, Mark)> {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:^|[,;\s(])\s*(?:(publi[ée]e? au (?:recueil|rec\.?)(?: lebon)?)|(mentionn[ée]e? (?:aux|dans les|au) tables?(?: du recueil)?(?: lebon)?)|(in[ée]dite? au (?:recueil|rec\.?)(?: lebon)?)|(?:(rec\.?|recueil|leb\.?|lebon)\s*,?\s*p\.?\s*(\d+))|(?:(t\.|tables?)\s*p\.?\s*(\d+)))\s*[.)]?\s*$")
            .expect("regex")
    });
    let c = MARK.captures(tail)?;
    let rest = tail[..c.get(0).expect("match").start()].to_string();
    let page = |i: usize| c.get(i).and_then(|m| m.as_str().parse().ok());
    let mark = if c.get(1).is_some() {
        Mark::Recueil(None)
    } else if c.get(2).is_some() {
        Mark::Tables(None)
    } else if c.get(3).is_some() {
        Mark::Unpublished
    } else if c.get(4).is_some() {
        Mark::Recueil(page(5))
    } else {
        Mark::Tables(page(7))
    };
    Some((rest, mark))
}

/// The numbers closing a title's tail (« requête numéro 41221 », « n° C3412 », « numéros 222194 et
/// 222195 », a bare « 384608 »), and what is left before them. An empty « requête numéro » goes.
fn strip_numbers(tail: &str, court: LebonCourt) -> (String, Vec<String>) {
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)[,\s]*(?:(?:requ[êe]tes?|req\.?|d[ée]cisions?|pourvois?|recours|avis)\s*)?(?:num[ée]ros?|n°s?|nos?\.?)\s*((?:[A-Z]?\s?\d[\d. ]*\w*(?:\s*(?:,|et|-)\s*)?)*)\s*$")
            .expect("regex")
    });
    static ONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bC?\d[\d. ]*\d|\bC?\d").expect("regex"));
    static BARE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|,)\s*(C?\d{4,7})\s*$").expect("regex"));
    let Some(c) = NUMBERS.captures(tail).or_else(|| BARE.captures(tail)) else {
        return (tail.to_string(), Vec::new());
    };
    let numbers = ONE
        .find_iter(c.get(1).map_or("", |m| m.as_str()))
        .map(|m| docket(m.as_str(), court))
        .filter(|n| !n.is_empty())
        .collect();
    (
        tail[..c.get(0).expect("match").start()].to_string(),
        numbers,
    )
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
        let cases: [Case; 8] = [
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
