//! Leginova, New Caledonia's law portal: its lists of codes and consolidated texts, a text, a code.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::court_sites::html_text;

/// A code the portal lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeginovaCode {
    pub title: String,
    pub slug: String,
}

/// A consolidated text the portal lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeginovaListed {
    pub slug: String,
    pub nature: String,
    pub number: Option<String>,
    pub object: Option<String>,
    pub day: Option<String>,
}

/// A Journal officiel de la Nouvelle-Calédonie reference: `JONC du 31 décembre 2020 Page 21012`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoncRef {
    pub number: Option<String>,
    pub day: String,
    pub page: Option<u32>,
}

/// A line of a history: `Modifiée par` an act, in an article of it when named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeginovaChange {
    pub change: String,
    pub act: String,
    pub article: Option<String>,
    pub published: Option<JoncRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeginovaArticle {
    pub num: String,
    pub title_path: Option<String>,
    pub texte: String,
    /// The article's own history, then its note.
    pub nota: Option<String>,
    pub history: Vec<LeginovaChange>,
}

/// A consolidated text or a code, as the portal serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeginovaDocument {
    pub nature: String,
    pub number: Option<String>,
    /// A text's object, a code's title.
    pub object: String,
    pub day: Option<String>,
    /// The day the consolidation is in force from.
    pub in_force: Option<String>,
    pub history: Vec<LeginovaChange>,
    pub articles: Vec<LeginovaArticle>,
}

fn string(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn parse(json: &str, what: &str) -> Result<Value, String> {
    serde_json::from_str(json).map_err(|e| format!("{what}: {e}"))
}

pub fn leginova_codes(json: &str) -> Result<Vec<LeginovaCode>, String> {
    let v = parse(json, "codes")?;
    let rows = v.as_array().ok_or("codes: not a list")?;
    rows.iter()
        .map(|r| {
            Ok(LeginovaCode {
                title: string(r, "libelle").ok_or("codes: a code has no libelle")?,
                slug: string(r, "slug").ok_or("codes: a code has no slug")?,
            })
        })
        .collect()
}

pub fn leginova_texts(json: &str) -> Result<Vec<LeginovaListed>, String> {
    let v = parse(json, "texts")?;
    let rows = v.as_array().ok_or("texts: not a list")?;
    rows.iter()
        .map(|r| {
            Ok(LeginovaListed {
                slug: string(r, "slug").ok_or("texts: a text has no slug")?,
                nature: string(r, "natureActe").unwrap_or_default(),
                number: string(r, "numero"),
                object: string(r, "objet"),
                day: string(r, "date"),
            })
        })
        .collect()
}

/// `JONC du 27 décembre 2000\nPage 7094`, the first of the issues a line names.
fn jonc_ref(s: &str, number: Option<String>) -> Option<JoncRef> {
    static REF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)JONC\s+du\s+(\d{1,2}(?:er)?\s+\p{L}+\s+\d{4})(?:\s*Page\s+(\d+))?")
            .expect("regex")
    });
    let c = REF.captures(s)?;
    Some(JoncRef {
        number,
        day: lj_core::dates::parse_date_fr(&c[1])?.to_string(),
        page: c.get(2).and_then(|p| p.as_str().parse().ok()),
    })
}

fn history(v: &Value, key: &str) -> Vec<LeginovaChange> {
    array(v, key)
        .iter()
        .filter_map(|h| {
            Some(LeginovaChange {
                change: string(h, "typeModification")?,
                act: string(h, "acte")?,
                article: string(h, "article"),
                published: string(h, "jonc").and_then(|j| jonc_ref(&j, string(h, "joncNumero"))),
            })
        })
        .collect()
}

fn article(
    num: String,
    heading: Option<String>,
    v: &Value,
    path: &[String],
    history_key: &str,
) -> LeginovaArticle {
    let body = string(v, "contenu").map_or_else(String::new, |h| html_text(&h));
    let texte = match heading {
        Some(h) if body.is_empty() => h,
        Some(h) => format!("{h}\n{body}"),
        None => body,
    };
    let history = history(v, history_key);
    let nota: Vec<String> = history
        .iter()
        .map(|h| match &h.article {
            Some(a) => format!("{} {}, {a}", h.change, h.act),
            None => format!("{} {}", h.change, h.act),
        })
        .chain(string(v, "note").map(|n| html_text(&n)))
        .filter(|l| !l.is_empty())
        .collect();
    LeginovaArticle {
        num,
        title_path: (!path.is_empty()).then(|| path.join(" > ")),
        texte,
        nota: (!nota.is_empty()).then(|| nota.join("\n")),
        history,
    }
}

/// The lowest `ordre` under a section: an article's counts the whole text, a section's its siblings.
fn first_order(section: &Value) -> i64 {
    array(section, "listArticle")
        .iter()
        .filter_map(|a| a.get("ordre").and_then(Value::as_i64))
        .chain(array(section, "listSection").iter().map(first_order))
        .min()
        .unwrap_or(i64::MAX)
}

fn sections(node: &Value, path: &mut Vec<String>, out: &mut Vec<LeginovaArticle>) {
    let mut items: Vec<(i64, bool, &Value)> = array(node, "listArticle")
        .iter()
        .map(|a| {
            let order = a.get("ordre").and_then(Value::as_i64).unwrap_or(i64::MAX);
            (order, true, a)
        })
        .chain(
            array(node, "listSection")
                .iter()
                .map(|s| (first_order(s), false, s)),
        )
        .collect();
    items.sort_by_key(|(order, _, _)| *order);
    for (_, is_article, v) in items {
        if is_article {
            out.push(article(
                string(v, "numero").unwrap_or_default(),
                string(v, "titreArticle"),
                v,
                path,
                "listHistorique",
            ));
            continue;
        }
        let label = string(v, "instanceLabel").or_else(|| string(v, "titre"));
        let pushed = label.is_some();
        path.extend(label);
        sections(v, path, out);
        if pushed {
            path.pop();
        }
    }
}

/// A consolidated text as `/api/texte-consolide/{slug}` answers it.
pub fn leginova_text(json: &str) -> Result<LeginovaDocument, String> {
    let v = parse(json, "text")?;
    let mut articles = Vec::new();
    sections(&v, &mut Vec::new(), &mut articles);
    Ok(LeginovaDocument {
        nature: string(&v, "natureActe").ok_or("text: no natureActe")?,
        number: string(&v, "numero"),
        object: string(&v, "objet").unwrap_or_default(),
        day: string(&v, "date"),
        in_force: string(&v, "dateVigueur").or_else(|| string(&v, "dateConsolidation")),
        history: history(&v, "listHistorique"),
        articles,
    })
}

fn code_nodes(node: &Value, path: &mut Vec<String>, out: &mut Vec<LeginovaArticle>) {
    for child in array(node, "children") {
        match child.pointer("/type/id").and_then(Value::as_str) {
            Some("ARTICLE") => out.push(article(
                string(child, "numero").unwrap_or_default(),
                string(child, "titre"),
                child,
                path,
                "listHistoriqueArticle",
            )),
            Some("ALINEA") => {}
            _ => {
                let label = string(child, "instanceLabel").or_else(|| string(child, "titre"));
                let pushed = label.is_some();
                path.extend(label);
                code_nodes(child, path, out);
                if pushed {
                    path.pop();
                }
            }
        }
    }
}

/// A code as `/api/code/{slug}/contenu-complet` answers it: its tree, articles at the leaves.
pub fn leginova_code(json: &str) -> Result<LeginovaDocument, String> {
    let v = parse(json, "code")?;
    let mut articles = Vec::new();
    code_nodes(&v, &mut Vec::new(), &mut articles);
    Ok(LeginovaDocument {
        nature: "Code".to_string(),
        number: None,
        object: string(&v, "titre").ok_or("code: no titre")?,
        day: None,
        in_force: string(&v, "dateVigueur"),
        history: history(&v, "listHistorique"),
        articles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_reads_its_articles_in_order_across_its_sections_with_their_history() {
        let json = r#"{"natureActe":"Loi du pays","numero":"2000-005","objet":"portant diverses mesures","date":"2000-12-22","dateConsolidation":"2022-01-27","dateVigueur":"2022-01-28",
          "listHistorique":[{"typeModification":"Créée par","acte":"Loi du pays n° 2000-005 du 22 décembre 2000","jonc":"JONC du 27 décembre 2000\nPage 7094","joncNumero":"7511"},
                            {"typeModification":"Modifiée par","acte":"Jugement du tribunal administratif","jonc":null}],
          "listArticle":[{"numero":"18","ordre":18,"contenu":"<p>Dernier.</p>","listHistorique":[]}],
          "listSection":[
            {"instanceLabel":"II Taxe","ordre":2,"listArticle":[{"numero":"6","ordre":6,"contenu":"<p>Six.</p>","listHistorique":[]}],"listSection":[]},
            {"instanceLabel":"I- Fret","ordre":1,"listArticle":[{"numero":"1er","ordre":1,"titreArticle":"Objet","contenu":"<p><span>Abrogé.</span></p>","note":"<p>NB&nbsp;: jamais entré en vigueur.</p>",
               "listHistorique":[{"typeModification":"Abrogé par","acte":"la loi du pays n° 2016-14 du 30 septembre 2016","article":"Art 16"}]}],"listSection":[]}]}"#;
        let doc = leginova_text(json).unwrap();
        assert_eq!(doc.in_force.as_deref(), Some("2022-01-28"));
        assert_eq!(
            doc.history[0].published,
            Some(JoncRef {
                number: Some("7511".into()),
                day: "2000-12-27".into(),
                page: Some(7094)
            })
        );
        assert_eq!(doc.history[1].published, None);
        let nums: Vec<&str> = doc.articles.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, ["1er", "6", "18"]);
        let first = &doc.articles[0];
        assert_eq!(first.title_path.as_deref(), Some("I- Fret"));
        assert_eq!(first.texte, "Objet\nAbrogé.");
        assert_eq!(
            first.nota.as_deref(),
            Some("Abrogé par la loi du pays n° 2016-14 du 30 septembre 2016, Art 16\nNB : jamais entré en vigueur.")
        );
        assert_eq!(doc.articles[2].title_path, None);
    }

    #[test]
    fn a_code_reads_its_articles_under_their_headings_and_leaves_their_alineas() {
        let json = r#"{"titre":"Code du travail de Nouvelle-Calédonie","dateVigueur":"2026-04-03","type":{"id":"CODE"},"listHistorique":[],"children":[
          {"type":{"id":"PARTIE"},"instanceLabel":"Partie législative","children":[
            {"type":{"id":"LIVRE"},"instanceLabel":"Livre I - RELATIONS","children":[
              {"type":{"id":"ARTICLE"},"numero":"Lp. 111-4","titre":"","contenu":"<p>Les dispositions.</p>",
               "listHistoriqueArticle":[{"typeModification":"Créé par","acte":"la loi du pays n° 2014-4 du 12 février 2014","article":"Art. 8"}],
               "children":[{"type":{"id":"ALINEA"},"contenu":"<p>Les dispositions.</p>","children":[]}]}]}]},
          {"type":{"id":"ARTICLE"},"numero":"R. 711-1","contenu":"<p>Fin.</p>","children":[]}]}"#;
        let doc = leginova_code(json).unwrap();
        assert_eq!(doc.object, "Code du travail de Nouvelle-Calédonie");
        assert_eq!(doc.articles.len(), 2);
        let a = &doc.articles[0];
        assert_eq!(a.num, "Lp. 111-4");
        assert_eq!(
            a.title_path.as_deref(),
            Some("Partie législative > Livre I - RELATIONS")
        );
        assert_eq!(a.texte, "Les dispositions.");
        assert_eq!(
            a.nota.as_deref(),
            Some("Créé par la loi du pays n° 2014-4 du 12 février 2014, Art. 8")
        );
        assert_eq!(doc.articles[1].title_path, None);
    }
}
