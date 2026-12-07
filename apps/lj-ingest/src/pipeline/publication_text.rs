//! What a journal's act printed, read back from its publication, and where its issue's table of
//! contents files it.

use serde_json::Value;

use lj_store::repository::PublicationAct;

/// An act as printed: its title, notice and visas, then [`printed_text`]'s articles and
/// signatures.
pub(super) fn act_text(act: &PublicationAct) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(Some(act.title.trim().to_string()).filter(|t| !t.is_empty()));
    parts.extend(block(act, "notice"));
    body_parts(act, &mut parts);
    collapse_blank_lines(&parts.join("\n\n"))
}

/// An act's printed text without its title: its visas, its articles under their sections in its
/// structure's order then those it does not place, its signatures; its body when it printed no
/// article. No run of blank lines longer than one.
pub(super) fn printed_text(act: &PublicationAct) -> String {
    let mut parts: Vec<String> = Vec::new();
    body_parts(act, &mut parts);
    collapse_blank_lines(&parts.join("\n\n"))
}

/// The heading the issue's table of contents files the act `uid` under, the nearest one.
pub(super) fn heading_of(toc: &Value, uid: &str) -> Option<String> {
    for item in toc.as_array().into_iter().flatten() {
        let Some(items) = item.get("items") else {
            continue;
        };
        if let Some(inner) = heading_of(items, uid) {
            return Some(inner);
        }
        let holds = items
            .as_array()
            .into_iter()
            .flatten()
            .any(|leaf| leaf["text"].as_str() == Some(uid));
        if holds {
            return item["heading"]
                .as_str()
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(str::to_string);
        }
    }
    None
}

fn block(act: &PublicationAct, key: &str) -> Option<String> {
    act.blocks[key]
        .as_str()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string)
}

fn body_parts(act: &PublicationAct, parts: &mut Vec<String>) {
    let visas = block(act, "visas");
    parts.extend(visas.clone());
    let mut placed: Vec<String> = Vec::new();
    printed(&act.structure, act, &mut placed, parts);
    let mut rest: Vec<&String> = act
        .articles
        .as_object()
        .into_iter()
        .flat_map(|a| a.keys())
        .filter(|id| !placed.contains(id))
        .collect();
    rest.sort();
    // The JO files the visas a second time as an entry of their own in 96 of 2,691 acts.
    parts.extend(
        rest.into_iter()
            .filter_map(|id| article_text(&act.articles[id.as_str()], None))
            .filter(|text| Some(text) != visas.as_ref()),
    );
    if act.articles.as_object().is_none_or(|a| a.is_empty()) {
        parts.extend(
            act.body
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .map(str::to_string),
        );
    }
    parts.extend(block(act, "signataires"));
}

fn printed(items: &Value, act: &PublicationAct, placed: &mut Vec<String>, parts: &mut Vec<String>) {
    for item in items.as_array().into_iter().flatten() {
        if let Some(id) = item["article"].as_str() {
            if placed.iter().any(|p| p == id) {
                continue;
            }
            placed.push(id.to_string());
            parts.extend(article_text(&act.articles[id], item["num"].as_str()));
        } else if let Some(id) = item["section"].as_str() {
            let title = item["title"]
                .as_str()
                .or(act.sections[id]["title"].as_str());
            parts.extend(
                title
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(str::to_string),
            );
            printed(&act.sections[id]["items"], act, placed, parts);
        }
    }
}

fn article_text(entry: &Value, num: Option<&str>) -> Option<String> {
    let text = entry["text"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    let num = num
        .or(entry["num"].as_str())
        .map(str::trim)
        .filter(|n| !n.is_empty());
    Some(match num {
        Some(num) => format!("Article {num}\n{text}"),
        None => text.to_string(),
    })
}

fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0;
    for c in text.chars() {
        newlines = if c == '\n' { newlines + 1 } else { 0 };
        if newlines <= 2 {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn act(uid: &str, title: &str, structure: Value, articles: Value) -> PublicationAct {
        PublicationAct {
            text_uid: uid.to_string(),
            title: title.to_string(),
            blocks: json!({"visas": "Vu le code,", "signataires": "Le ministre"}),
            structure,
            sections: json!({"S1": {"title": "Annexe", "items": [{"article": "A3"}]}}),
            articles,
            body: None,
        }
    }

    #[test]
    fn an_act_reads_in_printed_order() {
        let a = act(
            "T1",
            "Arrêté du 1er janvier",
            json!([{"num": "1", "article": "A1"}, {"section": "S1", "title": "Annexe", "level": 1}]),
            json!({"A1": {"text": "Le délai\n\n\n\nest d'un mois."}, "A3": {"text": "Tableau"}, "A2": {"num": "2", "text": "Abrogé."}, "T1": {"text": "Vu le code,"}}),
        );
        assert_eq!(
            act_text(&a),
            "Arrêté du 1er janvier\n\nVu le code,\n\nArticle 1\nLe délai\n\nest d'un mois.\n\nAnnexe\n\nTableau\n\nArticle 2\nAbrogé.\n\nLe ministre"
        );
        assert_eq!(
            printed_text(&a),
            "Vu le code,\n\nArticle 1\nLe délai\n\nest d'un mois.\n\nAnnexe\n\nTableau\n\nArticle 2\nAbrogé.\n\nLe ministre"
        );
    }

    #[test]
    fn an_act_is_filed_under_its_nearest_heading() {
        let toc = json!([
            {"heading": "Décisions", "level": 1, "items": [
                {"text": "T1", "title": "a"},
                {"heading": "Autorité de régulation", "level": 2, "items": [{"text": "T2", "title": "b"}]}
            ]},
            {"text": "T3", "title": "c"}
        ]);
        assert_eq!(heading_of(&toc, "T1").as_deref(), Some("Décisions"));
        assert_eq!(
            heading_of(&toc, "T2").as_deref(),
            Some("Autorité de régulation")
        );
        assert_eq!(heading_of(&toc, "T3"), None);
    }
}
