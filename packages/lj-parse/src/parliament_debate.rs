//! A sitting cut into passages: the Assemblée's from its Syceron record at its points, the Sénat's
//! from its day's record at its headings and amendments.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use jiff::civil::Date;
use regex::Regex;

use crate::consolidated::{Child, Lines, Tree};
use crate::parliament_text::{article_key, piece_ranges, text_of, Passage, Speaker, ARTICLE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sitting {
    pub uid: String,
    pub legislature: Option<i16>,
    pub session: Option<String>,
    pub number: Option<String>,
    pub title: Option<String>,
    pub dated: Option<Date>,
    pub passages: Vec<DebatePassage>,
    /// The document numbers each agenda item names, its bill and reports, by the item's ordinal.
    pub items: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebatePassage {
    pub item: String,
    pub passage: Passage,
}

/// `(n[[os]] 3210, 3291 rectifié)`: the numbers a point's `valeur` gives its texts.
static ITEM_NUMBERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"n\[\[os?\]\]([^)\[]*)").expect("regex"));

static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("regex"));

pub fn an_sitting(xml: &str) -> Result<Sitting, String> {
    let tree = Tree::parse(xml)?;
    let root = tree.child(0, "compteRendu").ok_or("no compteRendu")?;
    let text = |parent: Option<usize>, tag: &str| {
        parent
            .and_then(|p| tree.child(p, tag))
            .map(|i| tree.text(i, &[]))
            .filter(|t| !t.is_empty())
    };
    let uid = text(Some(root), "uid").ok_or("no uid")?;
    let meta = tree.child(root, "metadonnees");
    let contenu = tree.child(root, "contenu").ok_or("no contenu")?;
    let mut walk = Walk {
        tree: &tree,
        headings: Vec::new(),
        passages: Vec::new(),
        items: BTreeMap::new(),
    };
    for point in tree.children(contenu, "point") {
        walk.point(point);
    }
    Ok(Sitting {
        uid,
        legislature: text(meta, "legislature").and_then(|l| l.parse().ok()),
        session: text(meta, "session"),
        number: text(meta, "numSeance"),
        title: text(tree.child(contenu, "quantiemes"), "journee"),
        dated: text(meta, "dateSeance").and_then(|d| {
            let n = |r: std::ops::Range<usize>| d.get(r).and_then(|s| s.parse::<i16>().ok());
            Date::new(n(0..4)?, n(4..6)? as i8, n(6..8)? as i8).ok()
        }),
        passages: walk.passages,
        items: walk.items,
    })
}

struct Walk<'a> {
    tree: &'a Tree,
    headings: Vec<(u8, String)>,
    passages: Vec<DebatePassage>,
    items: BTreeMap<String, Vec<String>>,
}

/// The speeches read since the last point opened or closed, each line with its speaker.
#[derive(Default)]
struct Open {
    lines: Vec<(String, Option<Speaker>)>,
}

struct Point {
    item: String,
    heading: String,
    label: Option<String>,
    bill_article: Option<String>,
    amendments: Vec<String>,
}

fn push_numbers(into: &mut Vec<String>, text: &str) {
    for n in NUMBER.find_iter(text) {
        if !into.iter().any(|k| k == n.as_str()) {
            into.push(n.as_str().to_string());
        }
    }
}

impl Walk<'_> {
    fn attr(&self, idx: usize, name: &str) -> Option<&str> {
        self.tree
            .attr(idx, name)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }

    fn note_numbers(&mut self, idx: usize, item: &str) {
        let Some(valeur) = self.tree.attr(idx, "valeur") else {
            return;
        };
        let numbers = self.items.entry(item.to_string()).or_default();
        for list in ITEM_NUMBERS.captures_iter(valeur) {
            push_numbers(numbers, &list[1]);
        }
    }

    /// A point's own paragraphs make its passages, cut where a point nested in it opens; a
    /// titled point of depth 1 to 3 heads the untitled ones after it, an amendment's among them.
    fn point(&mut self, idx: usize) {
        let tree = self.tree;
        let item = self.attr(idx, "valeur_ptsodj").unwrap_or("0").to_string();
        self.note_numbers(idx, &item);
        let depth: u8 = self
            .attr(idx, "nivpoint")
            .and_then(|n| n.parse().ok())
            .unwrap_or(u8::MAX);
        let structure = self.attr(idx, "structure") == Some("Oui");
        let title = tree
            .child(idx, "texte")
            .map(|t| tree.text(t, &[]))
            .filter(|t| !t.is_empty());
        if let Some(title) = &title {
            if !structure && depth <= 3 {
                self.headings.retain(|(d, _)| *d < depth);
                self.headings.push((depth, title.clone()));
            }
        }
        let article = self.attr(idx, "art").and_then(|art| {
            ARTICLE
                .captures(&format!("Article {art}"))
                .map(|c| (c[0].to_string(), article_key(&c[1])))
        });
        // `adt` goes stale: where it differs from `valeur`, the speech names `valeur`'s numbers
        // and not `adt`'s 3 times in 4 (17th legislature, 150 sittings).
        let mut amendments = Vec::new();
        if let Some(valeur) = tree.attr(idx, "valeur").filter(|_| structure) {
            push_numbers(&mut amendments, valeur);
        }
        let point = Point {
            heading: title
                .or_else(|| self.headings.last().map(|(_, h)| h.clone()))
                .unwrap_or_default(),
            label: article.as_ref().map(|a| a.0.clone()),
            bill_article: article.map(|a| a.1),
            amendments,
            item,
        };
        let mut open = Open::default();
        let children: Vec<usize> = tree.nodes[idx]
            .children
            .iter()
            .filter_map(|c| match c {
                Child::Node(i) => Some(*i),
                Child::Text(_) => None,
            })
            .collect();
        for child in children {
            match tree.nodes[child].tag.as_str() {
                "paragraphe" => self.paragraph(child, &point.item, &mut open),
                "interExtraction" => {
                    for p in tree.children(child, "paragraphe") {
                        self.paragraph(p, &point.item, &mut open);
                    }
                }
                "point" => {
                    self.close(&point, std::mem::take(&mut open));
                    self.point(child);
                }
                _ => {}
            }
        }
        self.close(&point, open);
    }

    fn paragraph(&mut self, idx: usize, item: &str, open: &mut Open) {
        let tree = self.tree;
        self.note_numbers(idx, item);
        let orator = tree
            .child(idx, "orateurs")
            .and_then(|o| tree.child(o, "orateur"));
        let field = |tag| {
            orator
                .and_then(|o| tree.child(o, tag))
                .map(|i| tree.text(i, &[]))
                .filter(|t| !t.is_empty())
        };
        let name = field("nom");
        let speaker = self
            .attr(idx, "id_acteur")
            .filter(|a| a.starts_with("PA"))
            .zip(name.as_ref())
            .map(|(actor, name)| Speaker {
                actor: actor.to_string(),
                name: name.clone(),
                quality: field("qualite"),
            });
        let Some(texte) = tree.child(idx, "texte") else {
            return;
        };
        let mut lines = Lines::new(|line| line);
        speech(tree, texte, &mut lines);
        let mut lines = lines.finish();
        if let (Some(first), Some(name)) = (lines.first_mut(), name) {
            *first = format!("{name}. {first}");
        }
        open.lines
            .extend(lines.into_iter().map(|l| (l, speaker.clone())));
    }

    fn close(&mut self, point: &Point, open: Open) {
        for range in piece_ranges(open.lines.iter().map(|(l, _)| l.len())) {
            let lines = &open.lines[range];
            let text = lines
                .iter()
                .map(|(l, _)| l.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut speakers: Vec<Speaker> = Vec::new();
            for s in lines.iter().filter_map(|(_, s)| s.as_ref()) {
                if !speakers.iter().any(|k| k.actor == s.actor) {
                    speakers.push(s.clone());
                }
            }
            self.passages.push(DebatePassage {
                item: point.item.clone(),
                passage: Passage {
                    zone: "debate",
                    label: point.label.clone(),
                    bill_article: point.bill_article.clone(),
                    heading: point.heading.clone(),
                    text,
                    amendments: point.amendments.clone(),
                    speakers,
                },
            });
        }
    }
}

/// `<cri:titreS1 … type="sect_pdl" signet="pjl26-172">`, an intervention, an article's mention, a
/// paragraph, a table's bounds: what the cut of a Sénat day reads, in order.
static SENAT_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<cri:(titreS1|intervenant|mentionarticle)\b([^>]*)>|</cri:intervenant>|<p\b([^>]*?)(?:/>|>(.*?)</p>)|<table\b|</table>")
        .expect("regex")
});

static SENAT_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\w+)\s*=\s*"([^"]*)""#).expect("regex"));

static SENAT_ORATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<cri:orateurnom>(.*?)</cri:orateurnom>(?:.*?<cri:orateurqualite>(.*?)</cri:orateurqualite>)?").expect("regex")
});

/// Glued to the text around: a superscript, `1<sup>er</sup>`, and a speaker's name the record
/// splits over spans, `Laurent </span><span>Burgoa</span><span>.`.
static GLUED_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(?:sup|span)\b[^>]*>").expect("regex"));

/// The president's sentence that opens an amendment's discussion,
/// `L'amendement n° I-2411, présenté par…`, `Les amendements nos 1 et 2 sont identiques.`
static AMENDMENT_OPENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:l['’]|un |les |le )(?:sous-)?amendements?(?: identiques)?\s+n(?:°|os)\s*([A-Z]{0,4}-?\d+(?:[^.:;]*?(?:,|\bet\b)\s*(?:n°\s*)?[A-Z]{0,4}-?\d+)*)[^.]*?(?:présenté|sont identiques|ainsi libellé)")
        .expect("regex")
});

/// « Je suis saisie de deux amendements identiques. »: the amendments' openings follow.
static AMENDMENTS_ANNOUNCED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bje suis saisie? (?:de|d['’]) ?(?:\w+ )?(?:sous-)?amendements?\b")
        .expect("regex")
});

/// A change of the chair, a heading of the record's that cuts no debate.
static PRESIDENCY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*présidence de").expect("regex"));

static AMENDMENT_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[A-Z]{0,4}-?\d+\b").expect("regex"));

/// The Sénat's paragraph classes left out: the bill's text read out, an amendment's own text,
/// the bill's division labels, the sitting's numbering and signatures.
const SENAT_SKIPPED: &[&str] = &[
    "texte_article",
    "amendements",
    "num_encadre",
    "titre_S1bdc",
    "mention_titre",
    "intitule_titre",
    "mention_chapitre",
    "intitule_chapitre",
    "mention_section",
    "intitule_section",
    "mention_paragraphe",
    "intitule_paragraphe",
    "l1_signature",
    "l2_signature",
];

struct SenatSection {
    heading: String,
    label: Option<String>,
    bill_article: Option<String>,
    signet: Option<String>,
    amendments: Vec<String>,
    lines: Vec<(String, Option<Speaker>)>,
    /// Holds a line besides the sentences opening its amendments.
    discussed: bool,
}

/// A day of the Sénat's record from 2004, `cri/dYYYYMMDD.xml`: a passage per heading, and per
/// amendment the president opens; a bill's section names its dossier's signet as the item.
pub fn senat_day(html: &str) -> Vec<DebatePassage> {
    let body = &html[html.find("<cri:corps").unwrap_or(html.len())..];
    let mut sections: Vec<SenatSection> = Vec::new();
    let mut current: Option<SenatSection> = None;
    let (mut signet, mut article): (Option<String>, Option<String>) = (None, None);
    let mut speaker: Option<Speaker> = None;
    let mut tables = 0usize;
    for c in SENAT_TOKEN.captures_iter(body) {
        let whole = c.get(0).map_or("", |m| m.as_str());
        if whole.eq_ignore_ascii_case("</table>") {
            tables = tables.saturating_sub(1);
            continue;
        }
        if whole
            .get(..6)
            .is_some_and(|t| t.eq_ignore_ascii_case("<table"))
        {
            tables += 1;
            continue;
        }
        if whole.starts_with("</cri:intervenant") {
            speaker = None;
            continue;
        }
        let attrs = |i: usize| -> Vec<(String, String)> {
            c.get(i).map_or(Vec::new(), |a| {
                SENAT_ATTR
                    .captures_iter(a.as_str())
                    .map(|m| {
                        (
                            m[1].to_string(),
                            html_escape::decode_html_entities(&m[2]).trim().to_string(),
                        )
                    })
                    .collect()
            })
        };
        let get = |attrs: &[(String, String)], name: &str| {
            attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
        };
        match c.get(1).map(|m| m.as_str()) {
            Some("titreS1") => {
                let a = attrs(2);
                if get(&a, "libelle").is_some_and(|l| PRESIDENCY.is_match(&l)) {
                    continue;
                }
                signet = (get(&a, "type").as_deref() == Some("sect_pdl"))
                    .then(|| get(&a, "signet"))
                    .flatten();
                continue;
            }
            Some("intervenant") => {
                let a = attrs(2);
                speaker = get(&a, "mat").map(|actor| Speaker {
                    actor,
                    name: [get(&a, "civ"), get(&a, "nom")]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" "),
                    quality: get(&a, "qua"),
                });
                continue;
            }
            Some(_) => {
                article = get(&attrs(2), "num");
                continue;
            }
            None => {}
        }
        if tables > 0 {
            continue;
        }
        let p_attrs = c.get(3).map_or("", |m| m.as_str());
        let class = SENAT_ATTR
            .captures_iter(p_attrs)
            .find(|m| &m[1] == "class")
            .map(|m| m[2].to_string())
            .unwrap_or_default();
        if SENAT_SKIPPED.contains(&class.as_str()) {
            continue;
        }
        if class == "titre_S1" && PRESIDENCY.is_match(&text_of(c.get(4).map_or("", |m| m.as_str())))
        {
            continue;
        }
        let inner = GLUED_TAG.replace_all(c.get(4).map_or("", |m| m.as_str()), "");
        let text = text_of(&inner);
        if text.is_empty() {
            continue;
        }
        let level = match class.as_str() {
            "titre_S1" => Some(1),
            "titre_S2" => Some(2),
            "titre_S3" | "titre_S3_budg" => Some(3),
            "titre_S4" => Some(4),
            "mention_article" => Some(5),
            _ => None,
        };
        if let Some(level) = level {
            sections.extend(current.take());
            let printed = match level {
                5 => article.take().unwrap_or_else(|| text.clone()),
                _ => text.clone(),
            };
            let found = ARTICLE.captures(&printed);
            current = Some(SenatSection {
                heading: text,
                label: found.as_ref().map(|a| a[0].to_string()),
                bill_article: found.as_ref().map(|a| article_key(&a[1])),
                signet: signet.clone(),
                amendments: Vec::new(),
                lines: Vec::new(),
                discussed: false,
            });
            continue;
        }
        if let Some(s) = speaker.as_mut() {
            if let Some(o) = SENAT_ORATOR.captures(&inner) {
                let name = text_of(&o[1]);
                let name = name.trim_end_matches(['.', ',', ' ']);
                if !name.is_empty() {
                    s.name = name.to_string();
                }
                if let Some(q) = o.get(2).map(|q| text_of(q.as_str())) {
                    let q = q.trim_end_matches(['.', ',', ' ']);
                    if !q.is_empty() && s.quality.is_none() {
                        s.quality = Some(q.to_string());
                    }
                }
            }
        }
        let Some(open) = current.as_mut() else {
            continue;
        };
        let opens = AMENDMENT_OPENS.captures(&text);
        if opens.is_some() || AMENDMENTS_ANNOUNCED.is_match(&text) {
            if open.discussed {
                let next = SenatSection {
                    heading: open.heading.clone(),
                    label: open.label.clone(),
                    bill_article: open.bill_article.clone(),
                    signet: open.signet.clone(),
                    amendments: Vec::new(),
                    lines: Vec::new(),
                    discussed: false,
                };
                sections.push(std::mem::replace(open, next));
            }
            let numbers = opens
                .as_ref()
                .map_or("", |o| o.get(1).map_or("", |m| m.as_str()));
            for n in AMENDMENT_NUMBER.find_iter(numbers) {
                if !open.amendments.iter().any(|k| k == n.as_str()) {
                    open.amendments.push(n.as_str().to_string());
                }
            }
        } else {
            open.discussed = true;
        }
        open.lines.push((text, speaker.clone()));
    }
    sections.extend(current);

    let mut passages = Vec::new();
    for s in sections {
        for range in piece_ranges(s.lines.iter().map(|(l, _)| l.len())) {
            let lines = &s.lines[range];
            let mut speakers: Vec<Speaker> = Vec::new();
            for sp in lines.iter().filter_map(|(_, sp)| sp.as_ref()) {
                if !speakers.iter().any(|k| k.actor == sp.actor) {
                    speakers.push(sp.clone());
                }
            }
            passages.push(DebatePassage {
                item: s.signet.clone().unwrap_or_default(),
                passage: Passage {
                    zone: "debate",
                    label: s.label.clone(),
                    bill_article: s.bill_article.clone(),
                    heading: s.heading.clone(),
                    text: lines
                        .iter()
                        .map(|(l, _)| l.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    amendments: s.amendments.clone(),
                    speakers,
                },
            });
        }
    }
    passages
}

/// A speech's text, a line per `<br/>`, a superscript glued to its word: `n<exposant>o</exposant>` reads `n°`.
fn speech(tree: &Tree, idx: usize, out: &mut Lines) {
    for c in &tree.nodes[idx].children {
        match c {
            Child::Text(t) => out.push(t),
            Child::Node(i) => match tree.nodes[*i].tag.as_str() {
                "br" => out.line_break(),
                "exposant" | "sup" => {
                    let t = tree.text(*i, &[]);
                    out.glue();
                    out.push(if t == "o" { "°" } else { &t });
                }
                _ => speech(tree, *i, out),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITTING: &str = r#"<?xml version='1.0' encoding='UTF-8'?>
<compteRendu xmlns="http://schemas.assemblee-nationale.fr/referentiel">
  <uid>CRSANR5L17S2027O1N056</uid>
  <metadonnees>
    <dateSeance>20261104213000000</dateSeance>
    <numSeance>56</numSeance>
    <legislature>17</legislature>
    <session>Session ordinaire 2026-2027</session>
  </metadonnees>
  <contenu>
    <quantiemes><journee>Deuxième séance du mercredi 04 novembre 2026</journee></quantiemes>
    <point nivpoint="1" valeur_ptsodj="1" valeur=" (n[[o]] 3210)"><orateurs/><texte>Projet de loi de finances pour 2027</texte></point>
    <point nivpoint="2" valeur_ptsodj="1" valeur=" "><orateurs/><texte>Première partie<italique> (suite)</italique></texte>
      <paragraphe valeur_ptsodj="1" id_acteur="PA719024" valeur=" (n[[os]] 3210, 3291 rectifié)">
        <orateurs><orateur><nom>M. le président</nom><id>719024</id><qualite/></orateur></orateurs>
        <texte>L’ordre du jour appelle la suite de la discussion (n<exposant>os</exposant> 3210, 3291 rectifié).<br/> Cet après-midi, l’Assemblée a poursuivi.</texte>
      </paragraphe>
    </point>
    <point nivpoint="3" valeur_ptsodj="1" valeur=" 57 et état A" art=" 57 et état A" adt=""><orateurs/><texte>Article 57 et état A</texte>
      <point nivpoint="4" structure="Oui" valeur_ptsodj="1" valeur=" 656" art=" 57 et état A" adt="">
        <interExtraction nom_orateur="M. Philippe Juvin">
          <paragraphe valeur_ptsodj="1" id_acteur="PA346782">
            <orateurs><orateur><nom>M. Philippe Juvin</nom><id>346782</id><qualite>rapporteur général</qualite></orateur></orateurs>
            <texte>Défavorable à l’amendement n<exposant>o</exposant> 656.</texte>
          </paragraphe>
        </interExtraction>
        <paragraphe valeur_ptsodj="1" id_acteur="PA795950">
          <orateurs><orateur><nom>M. David Amiel</nom><id>795950</id><qualite>ministre</qualite></orateur></orateurs>
          <texte>Défavorable.</texte>
        </paragraphe>
      </point>
      <paragraphe valeur_ptsodj="1">
        <orateurs><orateur><nom>De nombreux députés</nom><id>0</id><qualite/></orateur></orateurs>
        <texte>Oui !</texte>
      </paragraphe>
    </point>
    <point nivpoint="1" valeur_ptsodj="2"><orateurs/><texte>Questions au gouvernement</texte>
      <paragraphe valeur_ptsodj="2"><orateurs/><texte>La séance est suspendue.</texte></paragraphe>
    </point>
  </contenu>
</compteRendu>"#;

    const SENAT_DAY: &str = r#"<cri:sommaire><p class='tm3'>Sommaire</p></cri:sommaire>
<cri:corps parid="par_2"><cri:titreS1 parid="par_2" libelle="Présidence" type="sect_autredivers"><p class="titre_S1" id="par_2">Présidence de Mme Sylvie Vermeillet</p></cri:titreS1>
<cri:titreS1bdc parid="par_3"><p class="titre_S1bdc" id="par_3">vice-présidente</p></cri:titreS1bdc>
<div class="intervenant"><cri:intervenant id="int_1" parid="par_4" mat="19479G" nom="Sylvie VERMEILLET" civ="Mme" qua="président de séance" type="1">
<p id="par_4"><span class="orateur_nom"><cri:orateurnom><a href="/s"><span class="orateur_nom">Mme la présidente.</span></a></cri:orateurnom></span> La séance est ouverte.</p>
</cri:intervenant></div>
<cri:pdl lecassidt="114562"><cri:titreS1 parid="par_15" libelle="Loi" type="sect_pdl" lecassidt="114562" signet="pjl26-172"><p class="titre_S1" id="par_15">Loi de finances de fin de gestion pour&#160;2026</p></cri:titreS1>
<cri:mentionarticle parid="par_176" type="1" num="Article 1er" info=""><p class="mention_article" id="par_176">Article 1<sup>er</sup></p></cri:mentionarticle>
<cri:textearticle><p class="texte_article" id="par_178">I. - Le tableau est ainsi modifié :</p></cri:textearticle>
<table><tr><td><p id="par_225">(En millions d'euros)</p></td></tr></table>
<div class="intervenant"><cri:intervenant id="int_2" parid="par_9" mat="20090E" nom="Laurent BURGOA" civ="M." qua="" type="1">
<p id="par_9"><span class="orateur_nom"><cri:orateurnom><span class="orateur_nom">M. Laurent </span><span class="orateur_nom">Burgoa</span><span class="orateur_nom">.</span></cri:orateurnom></span> Cet article est bienvenu.</p>
</cri:intervenant></div>
<div class="intervenant"><cri:intervenant id="int_3" parid="par_10" mat="19479G" nom="Sylvie VERMEILLET" civ="Mme" qua="président de séance" type="1">
<p id="par_10"><span class="orateur_nom"><cri:orateurnom><span class="orateur_nom">Mme la présidente.</span></cri:orateurnom></span> L'amendement n° I-2411 rectifié, présenté par MM. Savoldelli et Barros, est ainsi libellé :</p>
<cri:amendements><p class="amendements" id="par_11">Supprimer cet article.</p></cri:amendements>
<p id="par_12">La parole est à M. Pierre Barros.</p>
</cri:intervenant></div>
<cri:titreS1 parid="par_12b" libelle="PRÉSIDENCE DE M. Jean-Claude Tissot" type="sect_autredivers"><p class="titre_S1" id="par_12b">PRÉSIDENCE DE M. Jean-Claude Tissot</p></cri:titreS1>
<div class="intervenant"><cri:intervenant id="int_4" parid="par_13" mat="19711U" nom="Christine LAVARDE" civ="Mme" qua="" type="1">
<p id="par_13"><span class="orateur_nom"><cri:orateurnom><a href="/s">Mme Christine Lavarde,</a></cri:orateurnom></span><span class="orateur_nom"> </span><span class="orateur_qualite"><cri:orateurqualite>rapporteur. </cri:orateurqualite></span>Avis défavorable.</p>
</cri:intervenant></div>
<div class="intervenant"><cri:intervenant id="int_5" parid="par_14" mat="19479G" nom="Sylvie VERMEILLET" civ="Mme" qua="président de séance" type="1">
<p id="par_14"><span class="orateur_nom"><cri:orateurnom>Mme la présidente.</cri:orateurnom></span> Je suis saisie de deux amendements identiques.</p>
<p id="par_15">L'amendement n° I-200 est présenté par M. Barros.</p>
<p id="par_16">L'amendement n° I-664 est présenté par M. Durox.</p>
<p id="par_17">Ces deux amendements sont ainsi libellés :</p>
</cri:intervenant></div>
<cri:titreS3 parid="par_18"><p class="titre_S3" id="par_18">Article 2 (précédemment réservé)</p></cri:titreS3>
<p id="par_19">Le vote est réservé.</p>
</cri:corps>"#;

    #[test]
    fn a_senat_day_is_cut_at_its_headings_and_at_each_amendment_the_president_opens() {
        let got: Vec<_> = senat_day(SENAT_DAY)
            .into_iter()
            .map(|d| {
                let p = d.passage;
                (
                    d.item,
                    p.heading,
                    p.bill_article,
                    p.amendments.join(","),
                    p.speakers
                        .iter()
                        .map(|s| format!("{}={}", s.actor, s.name))
                        .collect::<Vec<_>>()
                        .join(","),
                    p.text,
                )
            })
            .collect();
        let s = |v: &str| v.to_string();
        assert_eq!(
            got,
            [
                (
                    s("pjl26-172"),
                    s("Article 1er"),
                    Some(s("1er")),
                    s(""),
                    s("20090E=M. Laurent Burgoa"),
                    s("M. Laurent Burgoa. Cet article est bienvenu.")
                ),
                (
                    s("pjl26-172"),
                    s("Article 1er"),
                    Some(s("1er")),
                    s("I-2411"),
                    s("19479G=Mme la présidente,19711U=Mme Christine Lavarde"),
                    s("Mme la présidente. L'amendement n° I-2411 rectifié, présenté par MM. Savoldelli et Barros, est ainsi libellé :\nLa parole est à M. Pierre Barros.\nMme Christine Lavarde, rapporteur. Avis défavorable.")
                ),
                (
                    s("pjl26-172"),
                    s("Article 1er"),
                    Some(s("1er")),
                    s("I-200,I-664"),
                    s("19479G=Mme la présidente"),
                    s("Mme la présidente. Je suis saisie de deux amendements identiques.\nL'amendement n° I-200 est présenté par M. Barros.\nL'amendement n° I-664 est présenté par M. Durox.\nCes deux amendements sont ainsi libellés :")
                ),
                (
                    s("pjl26-172"),
                    s("Article 2 (précédemment réservé)"),
                    Some(s("2")),
                    s(""),
                    s(""),
                    s("Le vote est réservé.")
                ),
            ]
        );
    }

    #[test]
    fn a_sitting_is_cut_at_its_points_each_with_its_speakers_article_and_amendments() {
        let s = an_sitting(SITTING).unwrap();
        assert_eq!(s.uid, "CRSANR5L17S2027O1N056");
        assert_eq!((s.legislature, s.number.as_deref()), (Some(17), Some("56")));
        assert_eq!(s.dated, Some(jiff::civil::date(2026, 11, 4)));
        assert_eq!(
            s.title.as_deref(),
            Some("Deuxième séance du mercredi 04 novembre 2026")
        );
        let got: Vec<_> = s
            .passages
            .iter()
            .map(|d| {
                let p = &d.passage;
                (
                    d.item.as_str(),
                    p.heading.as_str(),
                    p.bill_article.as_deref(),
                    p.amendments.join(","),
                    p.speakers
                        .iter()
                        .map(|s| s.actor.as_str())
                        .collect::<Vec<_>>()
                        .join(","),
                    p.text.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (
                    "1",
                    "Première partie (suite)",
                    None,
                    String::new(),
                    "PA719024".to_string(),
                    "M. le président. L’ordre du jour appelle la suite de la discussion (nos 3210, 3291 rectifié).\nCet après-midi, l’Assemblée a poursuivi."
                ),
                (
                    "1",
                    "Article 57 et état A",
                    Some("57"),
                    "656".to_string(),
                    "PA346782,PA795950".to_string(),
                    "M. Philippe Juvin. Défavorable à l’amendement n° 656.\nM. David Amiel. Défavorable."
                ),
                ("1", "Article 57 et état A", Some("57"), String::new(), String::new(), "De nombreux députés. Oui !"),
                ("2", "Questions au gouvernement", None, String::new(), String::new(), "La séance est suspendue."),
            ]
        );
        assert_eq!(s.passages[1].passage.label.as_deref(), Some("Article 57"));
        assert_eq!(
            s.passages[1].passage.speakers[0].quality.as_deref(),
            Some("rapporteur général")
        );
        assert_eq!(s.items["1"], ["3210", "3291"]);
        assert!(s.items.get("2").is_none_or(|n| n.is_empty()));
    }
}
