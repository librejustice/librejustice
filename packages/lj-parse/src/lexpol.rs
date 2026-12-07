//! Lexpol, French Polynesia's law portal: its listing of consolidated versions, a text's page, a version's text.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::court_sites::html_text;

/// A consolidated version as the listing names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolListed {
    /// The text's Lexpol id, the one its page is served under.
    pub id: u64,
    /// Lexpol's type: `AR`, `DEL`, `LP`, `CODE`, `D`, `LOI`, `LO`, `ORD`, `DEC`…
    pub kind: String,
    pub title: String,
    /// The text's day, `YYYY-MM-DD`.
    pub day: Option<String>,
    /// The day the version applies from.
    pub consolidated: Option<String>,
    pub number: Option<i64>,
    /// What follows the number: `CM`, `APF`, `AT`, `PR`.
    pub suffix: Option<String>,
    pub repealed: bool,
}

/// A Journal officiel reference: `JOPF n° 2 NS du 02/02/1996 à la page 8`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JopfRef {
    /// The issue's number and edition, `2 NS`.
    pub number: String,
    pub day: String,
    pub page: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolVersionRef {
    pub id: u64,
    pub day: String,
}

/// What a text's page gives beside its version's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolPage {
    pub edition: LexpolEdition,
    /// Where the text was printed whole.
    pub published: Option<JopfRef>,
    pub repealed: bool,
}

/// How Lexpol holds a text's consolidations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LexpolEdition {
    /// In its consolidation module: the consolidation's id, which its version calls take, and
    /// its versions newest first.
    Versions {
        editor: u64,
        versions: Vec<LexpolVersionRef>,
    },
    /// As files, for a text consolidated before the module: the « Texte consolidé » Word file,
    /// the text as the JOPF printed it, and the acts the page relates it to.
    Files {
        consolidated: LexpolFile,
        initial: Option<LexpolFile>,
        related: Vec<LexpolRelated>,
    },
}

/// A file a page links: its document id and the path that serves it, an issue's pages included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolFile {
    pub document: u64,
    pub path: String,
}

/// An act a page relates its text to: `Modifié par`, `Abrogé par`, `Abrogé et remplacé par`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolRelated {
    pub relation: String,
    pub id: u64,
    pub title: String,
}

/// A node of a version's table of contents: a division or an article.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolNode {
    pub id: u64,
    pub parent: Option<u64>,
    pub article: bool,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolArticle {
    pub node: u64,
    /// The id Lexpol gives this wording of the article, the same in every version it holds.
    pub wording: Option<u64>,
    pub num: String,
    pub title_path: Option<String>,
    /// The article's heading first when it has one, then its text, one block per line.
    pub texte: String,
    /// The act its wording comes from, `Loi du Pays n° 2013-3 du 14 janvier 2013`.
    pub from: Option<String>,
}

/// An act a version's history names: the text's own publication first, then each act changing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolAct {
    pub id: Option<u64>,
    pub title: String,
    pub published: Option<JopfRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexpolDocument {
    /// `CODE` for a code, whose articles come from its parts; else the articles are here.
    pub kind: String,
    pub toc: Vec<LexpolNode>,
    pub articles: Vec<LexpolArticle>,
    pub visas: Option<String>,
    pub signature: Option<String>,
    pub history: Vec<LexpolAct>,
}

fn field<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn kept(s: Option<&str>) -> Option<String> {
    s.map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
}

/// The listing's count and its versions.
pub fn lexpol_listing(json: &str) -> Result<(usize, Vec<LexpolListed>), String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("listing: {e}"))?;
    let count = v
        .get("count")
        .and_then(Value::as_u64)
        .ok_or("listing: no count")? as usize;
    let rows = v
        .get("data")
        .and_then(Value::as_array)
        .ok_or("listing: no data")?;
    rows.iter()
        .map(|row| {
            Ok(LexpolListed {
                id: row
                    .get("id_texte")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| format!("listing: a row without id_texte: {row}"))?,
                kind: field(row, "code").unwrap_or_default().to_string(),
                title: kept(field(row, "intitule").or(field(row, "titre"))).unwrap_or_default(),
                day: kept(field(row, "datetexte")),
                consolidated: kept(field(row, "dateconsolidation")),
                number: row.get("refnum").and_then(Value::as_i64),
                suffix: kept(field(row, "reftexte")),
                repealed: field(row, "css_class") == Some("texte-abroge"),
            })
        })
        .collect::<Result<Vec<_>, String>>()
        .map(|rows| (count, rows))
}

/// `dd/mm/yyyy` as `yyyy-mm-dd`.
fn iso(day: &str) -> Option<String> {
    let mut parts = day.trim().split('/');
    let (d, m, y) = (parts.next()?, parts.next()?, parts.next()?);
    let date = jiff::civil::Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()?;
    Some(date.to_string())
}

pub fn jopf_ref(s: &str) -> Option<JopfRef> {
    static REF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"JOPF\s+n°\s*(\d+(?:\s+[A-Z]{1,3})?)\s+du\s+(\d{1,2}/\d{1,2}/\d{4})(?:\s+à\s+la\s+page\s+(\d+))?")
            .expect("regex")
    });
    let c = REF.captures(s)?;
    Some(JopfRef {
        number: c[1].split_whitespace().collect::<Vec<_>>().join(" "),
        day: iso(&c[2])?,
        page: c.get(3).and_then(|p| p.as_str().parse().ok()),
    })
}

fn hidden(html: &str, id: &str) -> Option<String> {
    let re = Regex::new(&format!(
        r#"<input id=['"]{}['"] type=['"]hidden['"] value=['"]([^'"]*)['"]"#,
        regex::escape(id)
    ))
    .expect("regex");
    re.captures(html).map(|c| c[1].to_string())
}

/// A text's page, `Err` when it holds no consolidation.
pub fn lexpol_page(html: &str) -> Result<LexpolPage, String> {
    static OPTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<option data-reo='\w*' value='(\d+)'[^>]*>\s*Version au (\d{2}/\d{2}/\d{4})"#)
            .expect("regex")
    });
    static IN_FULL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"Paru in extenso au (JOPF[^<]+)").expect("regex"));
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<a[^>]*href="(document\.php\?document=(\d+)(?:&(?:amp;)?(?:deb|fin)=\d+)*)[^"]*"[^>]*>\s*([^<]*)"#)
            .expect("regex")
    });
    static RELATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"<li[^>]*>\s*([^<:]+?)\s*:\s*<a href=\??/?(?:LexpolAfficheTexte\.php)?\?texte=(\d+)[^>]*>([^<]*)</a>")
            .expect("regex")
    });
    let published = IN_FULL.captures(html).and_then(|c| jopf_ref(&c[1]));
    let Some(editor) = hidden(html, "id-texte-editeur").and_then(|v| v.parse().ok()) else {
        let file = |label: &dyn Fn(&str) -> bool| {
            FILE.captures_iter(html)
                .find(|c| label(&c[3]))
                .and_then(|c| {
                    Some(LexpolFile {
                        document: c[2].parse().ok()?,
                        path: format!("/{}", c[1].replace("&amp;", "&")),
                    })
                })
        };
        let consolidated =
            file(&|l| l.starts_with("Texte consolid")).ok_or("page: no consolidation")?;
        return Ok(LexpolPage {
            edition: LexpolEdition::Files {
                consolidated,
                initial: file(&|l| l.contains("texte initial")),
                related: RELATED
                    .captures_iter(html)
                    .filter_map(|c| {
                        Some(LexpolRelated {
                            relation: c[1].trim().to_string(),
                            id: c[2].parse().ok()?,
                            title: inline(&c[3]),
                        })
                    })
                    .collect(),
            },
            published,
            repealed: false,
        });
    };
    let versions = OPTION
        .captures_iter(html)
        .map(|c| {
            Ok(LexpolVersionRef {
                id: c[1]
                    .parse()
                    .map_err(|e| format!("version id {}: {e}", &c[1]))?,
                day: iso(&c[2]).ok_or_else(|| format!("version day {}", &c[2]))?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if versions.is_empty() {
        return Err("page: no version listed".to_string());
    }
    Ok(LexpolPage {
        edition: LexpolEdition::Versions { editor, versions },
        published,
        repealed: hidden(html, "conso-abroge").as_deref() == Some("true"),
    })
}

fn inline(html: &str) -> String {
    html_text(html)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn toc(html: &str) -> Vec<LexpolNode> {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<p class="conso-sommaire-titre([^"]*)"[^>]*data-type="(\w+)" data-partie="(\d+)"[^>]*>(.*?)</p>"#)
            .expect("regex")
    });
    static PARENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\btitre(\d+)\b").expect("regex"));
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r##"(?s)<a (?:class="somArticle" )?(?:id="\d+" )?(?:onclick="conso_affiche_partie\((\d+)\)"|href="#p_(\d+)")[^>]*>(.*?)</a>"##)
            .expect("regex")
    });
    ENTRY
        .captures_iter(html)
        .filter_map(|c| {
            let id: u64 = c[3].parse().ok()?;
            let label = LABEL
                .captures_iter(&c[4])
                .find(|l| l.get(1).or(l.get(2)).map(|m| m.as_str()) == Some(&c[3]))
                .map(|l| inline(&l[3]))
                .unwrap_or_default();
            Some(LexpolNode {
                id,
                parent: PARENT.captures(&c[1]).and_then(|p| p[1].parse().ok()),
                article: &c[2] == "ARTICLE",
                label,
            })
        })
        .collect()
}

/// The parts a code is read by: the highest divisions of `most` articles at most, loose articles alone.
pub fn lexpol_parts(toc: &[LexpolNode], most: usize) -> Vec<u64> {
    let mut children: HashMap<Option<u64>, Vec<&LexpolNode>> = HashMap::new();
    for n in toc {
        children.entry(n.parent).or_default().push(n);
    }
    fn articles(
        id: u64,
        children: &HashMap<Option<u64>, Vec<&LexpolNode>>,
        memo: &mut HashMap<u64, usize>,
    ) -> usize {
        if let Some(&n) = memo.get(&id) {
            return n;
        }
        let n = children.get(&Some(id)).map_or(0, |kids| {
            kids.iter()
                .map(|k| match k.article {
                    true => 1,
                    false => articles(k.id, children, memo),
                })
                .sum()
        });
        memo.insert(id, n);
        n
    }
    fn walk(
        parent: Option<u64>,
        most: usize,
        children: &HashMap<Option<u64>, Vec<&LexpolNode>>,
        memo: &mut HashMap<u64, usize>,
        out: &mut Vec<u64>,
    ) {
        for k in children.get(&parent).into_iter().flatten() {
            if k.article || articles(k.id, children, memo) <= most {
                out.push(k.id);
            } else {
                walk(Some(k.id), most, children, memo, out);
            }
        }
    }
    let mut memo = HashMap::new();
    let mut out = Vec::new();
    walk(None, most, &children, &mut memo, &mut out);
    out
}

/// `Art. LP. 1111-1` is `LP. 1111-1`; `Article LP 1.- Champ d’application` is `LP 1` and a heading.
fn article_num(head: &str) -> (String, Option<String>) {
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?i:article|art\.)\s*").expect("regex"));
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*\.\s*[-\x{2013}]\s*|\s+[-\x{2013}]\s+").expect("regex"));
    let head = PREFIX.replace(head.trim(), "");
    let (num, heading) = match HEADING.find(&head) {
        Some(m) => (&head[..m.start()], Some(head[m.end()..].trim())),
        None => (&head[..], None),
    };
    (
        num.trim().trim_end_matches('.').trim().to_string(),
        heading.filter(|h| !h.is_empty()).map(str::to_string),
    )
}

fn title_path(node: u64, nodes: &HashMap<u64, &LexpolNode>) -> Option<String> {
    let mut path = Vec::new();
    let mut at = nodes.get(&node).and_then(|n| n.parent);
    while let Some(id) = at {
        let n = nodes.get(&id)?;
        if !n.label.is_empty() {
            path.push(n.label.as_str());
        }
        at = n.parent;
    }
    path.reverse();
    (!path.is_empty()).then(|| path.join(" > "))
}

/// Each article runs from its head to the next head or heading, its place read from the contents.
fn articles(html: &str, toc: &[LexpolNode]) -> Vec<LexpolArticle> {
    static NODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<p id="p_(\d+)"([^>]*)>"#).expect("regex"));
    static WORDING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bvAff(\d+)\b").expect("regex"));
    static HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<font[^>]*>(.*?)</font>").expect("regex"));
    static FROM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)Rédaction issue d[eu']\s*(.*?)\s*\(\s*<a[^>]*>\s*voir tout")
            .expect("regex")
    });
    static DETAILS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<div id="details-partie-\d+"[^>]*>.*?</div>"#).expect("regex")
    });
    let nodes: HashMap<u64, &LexpolNode> = toc.iter().map(|n| (n.id, n)).collect();
    let starts: Vec<_> = NODE.captures_iter(html).collect();
    let mut out = Vec::new();
    for (i, c) in starts.iter().enumerate() {
        if !c[2].contains("conso-article-titre") {
            continue;
        }
        let Ok(node) = c[1].parse::<u64>() else {
            continue;
        };
        let whole = c.get(0).expect("match");
        let end = starts
            .get(i + 1)
            .map_or(html.len(), |n| n.get(0).expect("match").start());
        let chunk = &html[whole.end()..end];
        let (title, body) = chunk.split_once("</p>").unwrap_or((chunk, ""));
        let Some(head) = HEAD.captures(title).map(|h| inline(&h[1])) else {
            continue;
        };
        let (num, heading) = article_num(&head);
        let body = html_text(&DETAILS.replace_all(body, ""));
        let texte = match heading {
            Some(h) if body.is_empty() => h,
            Some(h) => format!("{h}\n{body}"),
            None => body,
        };
        out.push(LexpolArticle {
            node,
            wording: WORDING.captures(&c[2]).and_then(|w| w[1].parse().ok()),
            num,
            title_path: title_path(node, &nodes),
            texte,
            from: FROM
                .captures(title)
                .map(|f| inline(&f[1]))
                .filter(|f| !f.is_empty()),
        });
    }
    out
}

fn history(html: &str) -> Vec<LexpolAct> {
    static ITEM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<li[^>]*>(.*?)</li>").expect("regex"));
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<a href="/?LexpolAfficheTexte\.php\?texte=(\d+)[^"]*">(.*?)</a>"#)
            .expect("regex")
    });
    ITEM.captures_iter(html)
        .filter_map(|c| {
            let item = &c[1];
            let text = inline(item);
            let link = LINK.captures(item);
            let title = match &link {
                Some(l) => inline(&l[2]),
                None => text.split(", JOPF").next().unwrap_or_default().to_string(),
            };
            (!title.is_empty()).then(|| LexpolAct {
                id: link.and_then(|l| l[1].parse().ok()),
                title,
                published: jopf_ref(&text),
            })
        })
        .collect()
}

fn answered(v: &Value, what: &str) -> Result<(), String> {
    match v.get("result").and_then(Value::as_i64) {
        Some(0) => Ok(()),
        _ => Err(format!(
            "{what}: result {}",
            v.get("result").unwrap_or(&Value::Null)
        )),
    }
}

/// A consolidated version as `affiche_texte` answers it.
pub fn lexpol_document(json: &str) -> Result<LexpolDocument, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("version: {e}"))?;
    answered(&v, "version")?;
    let toc = toc(field(&v, "sommaire").unwrap_or_default());
    let kind = field(&v, "type").unwrap_or_default().to_string();
    let articles = match kind.as_str() {
        "CODE" => Vec::new(),
        _ => articles(field(&v, "dispositif").unwrap_or_default(), &toc),
    };
    let block = |key: &str| Some(html_text(field(&v, key)?)).filter(|t| !t.is_empty());
    Ok(LexpolDocument {
        kind,
        articles,
        visas: block("visas"),
        signature: block("signature"),
        history: history(field(&v, "historique").unwrap_or_default()),
        toc,
    })
}

/// A part of a code as `affiche_partie` answers it.
pub fn lexpol_part(json: &str, toc: &[LexpolNode]) -> Result<Vec<LexpolArticle>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("part: {e}"))?;
    answered(&v, "part")?;
    Ok(articles(field(&v, "partie").unwrap_or_default(), toc))
}

/// The articles of a text Lexpol consolidated as a Word file, its text read as lines. A loi du
/// pays heads its articles `Article LP. 1er`, each read under that prefix; an article inserted
/// after the first is `Article 1er-1`.
pub fn lexpol_file_articles(text: &str) -> Vec<crate::ConsolidatedArticle> {
    static LP_HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^(\s*Art(?:icle|\.)?\s*)LP\s?\.?\s?").expect("regex"));
    static FIRST_DASHED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^(\s*Art(?:icle|\.)?\s*)1er\s?-\s?(\d)").expect("regex"));
    let prefixed = LP_HEAD.is_match(text);
    let text = LP_HEAD.replace_all(text, "$1");
    let text = FIRST_DASHED.replace_all(&text, "${1}1-$2");
    crate::ejo::journal_text_articles(&text)
        .into_iter()
        .map(|mut a| {
            if let Some(rest) = a.num.strip_prefix("1-") {
                a.num = format!("1er-{rest}");
            }
            if prefixed {
                a.num = format!("LP. {}", a.num);
            }
            a
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_from_before_the_consolidation_module_gives_its_files_and_related_acts() {
        let html = r#"<a class="detailTexteDocument4" href="document.php?document=191620&deb=39&titre=QQ==">Télécharger le texte initial paru au JOPF</a> <a href="document.php?document=217885&titre=QQ==">Texte consolidé (mis à jour)</a> Paru in extenso au JOPF n° 1 NC du 04/01/2007 à la page 39<tr class="modificatif_cache"><td><li>Modifié par : <a href=?texte=188115&lang=fr>Arrêté n° 757 PR du 06/03/2007</a><br></li><li class="texteAnnule">Abrogé par : <a href=?texte=508854&lang=fr>Arrêté n° 2282 CM du 30/11/2017</a> (texte abrogé)<br></li></td></tr>"#;
        let page = lexpol_page(html).unwrap();
        assert_eq!(page.published.unwrap().page, Some(39));
        let LexpolEdition::Files {
            consolidated,
            initial,
            related,
        } = page.edition
        else {
            panic!("a page of files");
        };
        assert_eq!(consolidated.path, "/document.php?document=217885");
        assert_eq!(
            initial,
            Some(LexpolFile {
                document: 191620,
                path: "/document.php?document=191620&deb=39".into()
            })
        );
        assert_eq!(
            related,
            [
                LexpolRelated {
                    relation: "Modifié par".into(),
                    id: 188115,
                    title: "Arrêté n° 757 PR du 06/03/2007".into()
                },
                LexpolRelated {
                    relation: "Abrogé par".into(),
                    id: 508854,
                    title: "Arrêté n° 2282 CM du 30/11/2017".into()
                }
            ]
        );
        assert!(lexpol_page("<p>Attention, nouvelle consolidation en préparation.</p>").is_err());
    }

    #[test]
    fn a_consolidated_word_file_gives_its_articles_up_to_its_signatures() {
        let text = "LOI DU PAYS n° 2014-32 du 17 novembre 2014\nModifiée par :\nLoi du pays n° 2017-43 du 22 décembre 2017\nLe Président de la Polynésie française promulgue la loi du pays dont la teneur suit :\nTITRE II - DISPOSITIONS D'ORDRE FISCAL\nArticle LP. 11.- Le domaine est inaliénable.\nArticle LP. 12.- (remplacé, Lp n° 2017-43 du 22/12/2017) Les biens sont recensés.\nArticle LP. 13.- La présente loi sera exécutée.\nFait à Papeete, le 17 novembre 2014.";
        let read: Vec<(String, String)> = lexpol_file_articles(text)
            .into_iter()
            .map(|a| (a.num, a.title_path.unwrap_or_default()))
            .collect();
        assert_eq!(
            read.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["LP. 11", "LP. 12", "LP. 13"]
        );
        assert!(read[0].1.starts_with("TITRE II"));
        let text = "Arrête :\nArticle 1er.\u{2014} Il est créé une licence.\nArticle 1er-1. (inséré, Ar n° 1771 CM du 7/09/2018, article 1er) \u{2014} La demande est déposée.\nArticle 1er-2. (inséré, Ar n° 1771 CM du 7/09/2018, article 1er) \u{2014} Elle est instruite.\nArt. 2.\u{2014} Le ministre est chargé de l'exécution.\nFait à Papeete, le 18 février 2003.";
        let read: Vec<String> = lexpol_file_articles(text)
            .into_iter()
            .map(|a| a.num)
            .collect();
        assert_eq!(read, ["1er", "1er-1", "1er-2", "2"]);
    }

    #[test]
    fn an_article_head_gives_its_number_without_the_word_and_its_heading_apart() {
        assert_eq!(article_num("Art. LP. 1111-1"), ("LP. 1111-1".into(), None));
        assert_eq!(article_num("Article 1er"), ("1er".into(), None));
        assert_eq!(article_num("Art. A. 4414-6"), ("A. 4414-6".into(), None));
        assert_eq!(
            article_num("Article LP 1.- Champ d’application"),
            ("LP 1".into(), Some("Champ d’application".into()))
        );
        assert_eq!(article_num("Article LP 19"), ("LP 19".into(), None));
        assert_eq!(article_num("Article 3 bis."), ("3 bis".into(), None));
        assert_eq!(
            article_num("Art. 12 - Dispositions transitoires"),
            ("12".into(), Some("Dispositions transitoires".into()))
        );
    }

    #[test]
    fn a_journal_reference_reads_its_issue_day_and_page() {
        assert_eq!(
            jopf_ref("Paru in extenso au JOPF n° 2 NS du 02/02/1996 à la page 8"),
            Some(JopfRef {
                number: "2 NS".into(),
                day: "1996-02-02".into(),
                page: Some(8)
            })
        );
        assert_eq!(
            jopf_ref("JOPF n° 29 N du 21/07/2011 à la page 3741").map(|r| r.number),
            Some("29 N".into())
        );
        assert_eq!(
            jopf_ref("JOPF n° 112 du 8/10/2020").map(|r| (r.day, r.page)),
            Some(("2020-10-08".into(), None))
        );
    }

    fn node(id: u64, parent: Option<u64>, article: bool) -> LexpolNode {
        LexpolNode {
            id,
            parent,
            article,
            label: format!("n{id}"),
        }
    }

    #[test]
    fn a_code_is_read_by_its_highest_divisions_under_the_bound_and_its_loose_articles() {
        let toc = vec![
            node(1, None, false),
            node(2, Some(1), false),
            node(3, Some(2), true),
            node(4, Some(2), true),
            node(5, Some(2), true),
            node(6, Some(1), false),
            node(7, Some(6), true),
            node(8, Some(1), true),
            node(9, None, false),
            node(10, Some(9), true),
        ];
        assert_eq!(lexpol_parts(&toc, 5), vec![1, 9]);
        assert_eq!(lexpol_parts(&toc, 3), vec![2, 6, 8, 9]);
        assert_eq!(lexpol_parts(&toc, 1), vec![3, 4, 5, 6, 8, 9]);
    }

    #[test]
    fn an_article_runs_to_the_next_head_and_takes_its_place_from_the_table_of_contents() {
        let sommaire = r##"<p class="conso-sommaire-titre  " style="" data-niveau="1" data-leaf="false" data-type="TEXTE" data-partie="10" data-display=""><a class="conso-sommaire-fleche" id="fleche10" onclick="x">&#9658;</a><a onclick="conso_affiche_partie(10)" style="font-weight: normal;">Partie Loi du pays</a></p><p class="conso-sommaire-titre titres titre10 rem10 " style="" data-niveau="2" data-leaf="true" data-type="CHAPITRE" data-partie="11" data-display=""><a href="#p_11" style="font-weight: normal;">Chapitre Ier - Champ d’application</a> ( <a style="color: grey;" href="#p_12">Art. LP. 1111-1</a> )</p><p class="conso-sommaire-titre titres titre11 rem10 rem11 " style="" data-niveau="3" data-leaf="true" data-type="ARTICLE" data-partie="12" data-display="inline-block"><a class="somArticle" id="12" href="#p_12" style="">Art. LP. 1111-1</a> </p><p class="conso-sommaire-titre titres titre11 rem10 rem11 " style="" data-niveau="3" data-leaf="true" data-type="ARTICLE" data-partie="13" data-display="inline-block"><a class="somArticle" id="13" href="#p_13" style="">Art. LP. 1111-2</a> </p>"##;
        let dispositif = r##"<p id="p_10" style="text-align: center;">Partie Loi du pays</p><p id="p_11" style="text-align: center;">Chapitre Ier - Champ d’application</p><p id="p_12" class="vAffP12 vAff496636 oAff75667 conso-article-titre" style=""><font id="cAff496636" class="">Art. LP. 1111-1</font><span style="">Rédaction issue de Loi du Pays n° 2013-3 du 14 janvier 2013 (<a class="conso-lien-details-partie" href="#" onclick="x">voir tout</a>)</span></p><div id="details-partie-12" class="conso-details-partie" style="display:none;"></div><p class="conso-article-contenu vAffP12 vAff496636 oAff75667" style="">Les dispositions du présent code s’appliquent.<br>Elles s'appliquent à tous les salariés.</p><p id="p_13" class="vAffP13 vAff473965 oAff75667 conso-article-titre" style=""><font id="cAff473965" class="">Art. LP. 1111-2</font></p><p class="conso-article-contenu vAffP13 vAff473965 oAff75667" style="">Sauf dispositions contraires&nbsp;:<table><tr><td>a</td><td>b</td></tr></table></p>"##;
        let toc = toc(sommaire);
        assert_eq!(toc.len(), 4);
        assert_eq!(toc[1].label, "Chapitre Ier - Champ d’application");
        assert_eq!(toc[2].label, "Art. LP. 1111-1");
        let arts = articles(dispositif, &toc);
        assert_eq!(arts.len(), 2);
        assert_eq!(arts[0].num, "LP. 1111-1");
        assert_eq!(arts[0].wording, Some(496636));
        assert_eq!(
            arts[0].title_path.as_deref(),
            Some("Partie Loi du pays > Chapitre Ier - Champ d’application")
        );
        assert_eq!(
            arts[0].texte,
            "Les dispositions du présent code s’appliquent.\nElles s'appliquent à tous les salariés."
        );
        assert_eq!(
            arts[0].from.as_deref(),
            Some("Loi du Pays n° 2013-3 du 14 janvier 2013")
        );
        assert_eq!(arts[1].num, "LP. 1111-2");
        assert_eq!(arts[1].from, None);
        assert!(arts[1].texte.starts_with("Sauf dispositions contraires :"));
    }
}
