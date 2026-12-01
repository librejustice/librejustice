//! The deriver's France replay: LEGI versions and the JORF articles that made them.

use super::DecisionRepository;
use crate::error::Result;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayVersion {
    pub start: NaiveDate,
    pub texte: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayEdge {
    pub verb: String,
    pub act_uid: String,
    pub act_num_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayStep {
    pub text_uid: String,
    pub title: String,
    pub num_key: String,
    pub version: ReplayVersion,
    pub status: Option<String>,
    pub previous: Option<ReplayVersion>,
    pub edges: Vec<ReplayEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayArticle {
    pub num: String,
    pub num_key: String,
    pub texte: String,
}

/// An act as published, every article in its order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayAct {
    pub text_uid: String,
    pub title: String,
    pub published: Option<NaiveDate>,
    pub signed: Option<NaiveDate>,
    pub articles: Vec<ReplayArticle>,
}

impl DecisionRepository<'_> {
    pub async fn replay_versions(
        &self,
        percent: f64,
        seed: f64,
        limit: i64,
    ) -> Result<Vec<(String, String, NaiveDate)>> {
        let rows = self
            .conn
            .query(
                "SELECT DISTINCT owner_text_uid, owner_num_key, owner_date_debut
                 FROM (SELECT owner_text_uid, owner_num_key, owner_date_debut
                       FROM legal_link TABLESAMPLE SYSTEM ($1::float8::real) REPEATABLE ($2::float8)
                       WHERE verb IN ('modifie', 'cree') AND direction = 'incoming'
                         AND target_kind = 'article' AND owner_text_uid LIKE 'LEGITEXT%'
                         AND target_text_uid LIKE 'JORFTEXT%'
                       LIMIT $3) s",
                &[&percent, &seed, &limit],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect())
    }

    pub async fn replay_steps(
        &self,
        versions: &[(String, String, NaiveDate)],
    ) -> Result<(Vec<ReplayStep>, Vec<ReplayAct>)> {
        let uids: Vec<&str> = versions.iter().map(|v| v.0.as_str()).collect();
        let keys: Vec<&str> = versions.iter().map(|v| v.1.as_str()).collect();
        let starts: Vec<NaiveDate> = versions.iter().map(|v| v.2).collect();
        let rows = self
            .conn
            .query(
                "WITH v AS (SELECT * FROM unnest($1::text[], $2::text[], $3::date[]) AS v(text_uid, num_key, start))
                 SELECT v.text_uid, t.title, v.num_key, v.start, n.texte, n.status, p.date_debut, p.texte
                 FROM v
                 JOIN legal_text t ON t.text_uid = v.text_uid
                 JOIN legal_article n ON n.text_uid = v.text_uid AND n.num_key = v.num_key
                                     AND n.date_debut = v.start AND n.source = 'legifrance'
                 LEFT JOIN LATERAL (
                   SELECT date_debut, texte FROM legal_article p
                   WHERE p.text_uid = v.text_uid AND p.num_key = v.num_key AND p.date_debut < v.start
                     AND p.source = 'legifrance' AND p.date_debut > '0001-01-01'
                   ORDER BY p.date_debut DESC LIMIT 1) p ON true",
                &[&uids, &keys, &starts],
            )
            .await?;
        let mut steps: Vec<ReplayStep> = rows
            .iter()
            .map(|r| ReplayStep {
                text_uid: r.get(0),
                title: r.get(1),
                num_key: r.get(2),
                version: ReplayVersion {
                    start: r.get(3),
                    texte: r.get::<_, Option<String>>(4).unwrap_or_default(),
                },
                status: r.get(5),
                previous: r.get::<_, Option<NaiveDate>>(6).map(|start| ReplayVersion {
                    start,
                    texte: r.get::<_, Option<String>>(7).unwrap_or_default(),
                }),
                edges: Vec::new(),
            })
            .collect();
        let edges = self
            .conn
            .query(
                "WITH v AS (SELECT * FROM unnest($1::text[], $2::text[], $3::date[]) AS v(text_uid, num_key, start))
                 SELECT v.text_uid, v.num_key, v.start, l.verb, a.text_uid, a.num_key
                 FROM v
                 JOIN legal_link l ON l.owner_text_uid = v.text_uid AND l.owner_num_key = v.num_key
                                  AND l.owner_date_debut = v.start
                 JOIN legal_article a ON a.source_uid = l.target_uid
                 WHERE l.verb IN ('modifie', 'cree') AND l.direction = 'incoming'
                   AND l.target_kind = 'article'
                 ORDER BY l.seq",
                &[&uids, &keys, &starts],
            )
            .await?;
        for e in &edges {
            let (uid, key, start): (String, String, NaiveDate) = (e.get(0), e.get(1), e.get(2));
            let Some(s) = steps
                .iter_mut()
                .find(|s| s.text_uid == uid && s.num_key == key && s.version.start == start)
            else {
                continue;
            };
            let edge = ReplayEdge {
                verb: e.get(3),
                act_uid: e.get(4),
                act_num_key: e.get(5),
            };
            if !s
                .edges
                .iter()
                .any(|x| x.act_uid == edge.act_uid && x.act_num_key == edge.act_num_key)
            {
                s.edges.push(edge);
            }
        }
        let mut act_uids: Vec<&str> = steps
            .iter()
            .flat_map(|s| s.edges.iter().map(|e| e.act_uid.as_str()))
            .collect();
        act_uids.sort();
        act_uids.dedup();
        let heads = self
            .conn
            .query(
                "SELECT text_uid, title, date_publi, date_texte FROM legal_text WHERE text_uid = ANY($1)",
                &[&act_uids],
            )
            .await?;
        let mut acts: Vec<ReplayAct> = heads
            .iter()
            .map(|r| ReplayAct {
                text_uid: r.get(0),
                title: r.get(1),
                published: r.get(2),
                signed: r.get(3),
                articles: Vec::new(),
            })
            .collect();
        let articles = self
            .conn
            .query(
                // An article the JORF rows lack is read from LEGI's first version of it.
                "SELECT text_uid, num, num_key, texte FROM (
                   SELECT DISTINCT ON (a.text_uid, a.num_key) a.text_uid, a.num, a.num_key, a.texte, a.position
                   FROM legal_article a
                   WHERE a.text_uid = ANY($1) AND a.kind = 'article'
                   ORDER BY a.text_uid, a.num_key, a.source = 'jorf' DESC, a.date_debut) s
                 ORDER BY text_uid, position",
                &[&act_uids],
            )
            .await?;
        for r in &articles {
            let uid: String = r.get(0);
            if let Some(act) = acts.iter_mut().find(|a| a.text_uid == uid) {
                act.articles.push(ReplayArticle {
                    num: r.get::<_, Option<String>>(1).unwrap_or_default(),
                    num_key: r.get(2),
                    texte: r.get::<_, Option<String>>(3).unwrap_or_default(),
                });
            }
        }
        Ok((steps, acts))
    }
}
