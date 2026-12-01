//! `parliament_dossier` and `parliament_document`: a bill's procedure, a chamber's documents under their native ids.

use std::collections::HashMap;

use chrono::NaiveDate;

use super::referential::ARTICLE_RRF_K;
use super::DecisionRepository;
use crate::error::Result;

pub struct ParliamentDossierRow {
    pub uid: String,
    pub aliases: Vec<String>,
    pub title: String,
    pub kind: String,
    pub state: String,
    pub opened: Option<NaiveDate>,
    pub closed: Option<NaiveDate>,
    pub law_text_uid: Option<String>,
    pub source: String,
    pub content_checksum: u64,
}

pub struct ParliamentPassageRow {
    pub zone: String,
    pub label: Option<String>,
    pub bill_article: Option<String>,
    pub amendments: Vec<String>,
    pub speakers: serde_json::Value,
    pub heading: Option<String>,
    pub text: String,
    pub content_checksum: i64,
    pub dossier_uid: Option<String>,
}

pub struct ParliamentSlugSource {
    pub uid: String,
    pub chamber: String,
    pub kind: String,
    pub number: Option<String>,
    pub session: Option<String>,
    pub legislature: Option<i16>,
    pub title: Option<String>,
    pub dossier_title: Option<String>,
}

/// A document as its page reads it, with its dossier's title and the law the dossier gave.
pub struct ParliamentDocumentView {
    pub uid: String,
    pub slug: String,
    pub chamber: String,
    pub kind: String,
    pub legislature: Option<i16>,
    pub session: Option<String>,
    pub number: Option<String>,
    pub title: Option<String>,
    pub analysis: Option<String>,
    pub authors: serde_json::Value,
    pub dated: Option<NaiveDate>,
    pub url: Option<String>,
    pub fate: Option<String>,
    pub dossier_title: Option<String>,
    /// `(jurisdiction, slug, title)`.
    pub law: Option<(String, String, String)>,
}

pub struct ParliamentPassageView {
    pub rank: i32,
    pub label: Option<String>,
    pub heading: Option<String>,
    pub speakers: serde_json::Value,
    pub text: String,
}

/// A passage the search found, with what its hit shows of its document.
pub struct ParliamentPassageHit {
    pub slug: String,
    pub chamber: String,
    pub kind: String,
    pub number: Option<String>,
    pub session: Option<String>,
    pub legislature: Option<i16>,
    pub title: Option<String>,
    pub rank: i32,
    pub label: Option<String>,
    pub heading: Option<String>,
    pub text: String,
    pub dated: Option<NaiveDate>,
    /// Its share of the norms search's RRF, at the articles' constant.
    pub score: f32,
}

pub struct ParliamentDocumentRow {
    pub uid: String,
    pub aliases: Vec<String>,
    pub chamber: String,
    pub kind: String,
    pub legislature: Option<i16>,
    pub session: Option<String>,
    pub number: Option<String>,
    pub title: Option<String>,
    pub analysis: Option<String>,
    pub authors: serde_json::Value,
    pub ministry: Option<String>,
    pub dated: Option<NaiveDate>,
    pub printings: serde_json::Value,
    pub url: Option<String>,
    pub dossier_uid: Option<String>,
    pub fate: Option<String>,
    pub text_uid: Option<String>,
    pub source: String,
    pub source_uid: String,
    pub content_checksum: u64,
}

impl DecisionRepository<'_> {
    /// The checksum of each document `source` wrote, by uid.
    pub async fn parliament_checksums(&self, source: &str) -> Result<HashMap<String, u64>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, content_checksum FROM parliament_document WHERE source = $1",
                &[&source],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let checksum: i64 = r.get(1);
                (r.get(0), u64::from_ne_bytes(checksum.to_ne_bytes()))
            })
            .collect())
    }

    pub async fn upsert_parliament_document(&self, row: &ParliamentDocumentRow) -> Result<()> {
        let checksum = i64::from_ne_bytes(row.content_checksum.to_ne_bytes());
        self.conn
            .execute(
                "INSERT INTO parliament_document (uid, chamber, kind, legislature, number, title,
                     analysis, authors, ministry, dated, printings, url, fate, text_uid, source,
                     source_uid, content_checksum, aliases, session, dossier_uid)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                     $18, $19, $20)
                 ON CONFLICT (uid) DO UPDATE SET
                     chamber = EXCLUDED.chamber, kind = EXCLUDED.kind,
                     legislature = EXCLUDED.legislature, number = EXCLUDED.number,
                     aliases = EXCLUDED.aliases, session = EXCLUDED.session,
                     dossier_uid = EXCLUDED.dossier_uid,
                     title = EXCLUDED.title, analysis = EXCLUDED.analysis,
                     authors = EXCLUDED.authors, ministry = EXCLUDED.ministry,
                     dated = EXCLUDED.dated, printings = EXCLUDED.printings, url = EXCLUDED.url,
                     fate = EXCLUDED.fate, text_uid = EXCLUDED.text_uid, source = EXCLUDED.source,
                     source_uid = EXCLUDED.source_uid, content_checksum = EXCLUDED.content_checksum,
                     updated_at = now()
                 WHERE parliament_document.content_checksum <> EXCLUDED.content_checksum",
                &[
                    &row.uid,
                    &row.chamber,
                    &row.kind,
                    &row.legislature,
                    &row.number,
                    &row.title,
                    &row.analysis,
                    &row.authors,
                    &row.ministry,
                    &row.dated,
                    &row.printings,
                    &row.url,
                    &row.fate,
                    &row.text_uid,
                    &row.source,
                    &row.source_uid,
                    &checksum,
                    &row.aliases,
                    &row.session,
                    &row.dossier_uid,
                ],
            )
            .await?;
        Ok(())
    }

    /// Each id a dossier answers to, its uid and its aliases, with its uid and checksum.
    pub async fn parliament_dossier_ids(&self) -> Result<Vec<(String, Vec<String>, u64)>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, aliases, content_checksum FROM parliament_dossier",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let checksum: i64 = r.get(2);
                (
                    r.get(0),
                    r.get(1),
                    u64::from_ne_bytes(checksum.to_ne_bytes()),
                )
            })
            .collect())
    }

    pub async fn upsert_parliament_dossier(&self, row: &ParliamentDossierRow) -> Result<()> {
        let checksum = i64::from_ne_bytes(row.content_checksum.to_ne_bytes());
        self.conn
            .execute(
                "INSERT INTO parliament_dossier (uid, aliases, title, kind, state, opened, closed,
                     law_text_uid, source, content_checksum)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                 ON CONFLICT (uid) DO UPDATE SET
                     aliases = EXCLUDED.aliases, title = EXCLUDED.title, kind = EXCLUDED.kind,
                     state = EXCLUDED.state, opened = EXCLUDED.opened, closed = EXCLUDED.closed,
                     law_text_uid = EXCLUDED.law_text_uid, source = EXCLUDED.source,
                     content_checksum = EXCLUDED.content_checksum, updated_at = now()
                 WHERE parliament_dossier.content_checksum <> EXCLUDED.content_checksum",
                &[
                    &row.uid,
                    &row.aliases,
                    &row.title,
                    &row.kind,
                    &row.state,
                    &row.opened,
                    &row.closed,
                    &row.law_text_uid,
                    &row.source,
                    &checksum,
                ],
            )
            .await?;
        Ok(())
    }

    /// A chamber's documents whose page `url_pattern` matches and no visit has read, newest first,
    /// and those whose page was missing, asked again daily while under 120 days old.
    pub async fn parliament_texts_to_read(
        &self,
        chamber: &str,
        url_pattern: &str,
        limit: i64,
    ) -> Result<Vec<(String, String)>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, url FROM parliament_document
                 WHERE chamber = $1 AND url ~ $2
                   AND (text_visited_at IS NULL
                        OR (text_checksum IS NULL AND dated > current_date - 120
                            AND text_visited_at < now() - interval '20 hours'))
                 ORDER BY dated DESC NULLS LAST, uid LIMIT $3",
                &[&chamber, &url_pattern, &limit],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// A document's passages replaced, each with its document's chamber, kind, date and dossier
    /// unless it names its own, and its visit stamped with the page's checksum, `None` when the
    /// site has no page.
    pub async fn write_parliament_passages(
        &self,
        uid: &str,
        checksum: Option<i64>,
        passages: &[ParliamentPassageRow],
    ) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM parliament_passage WHERE document_uid = $1",
                &[&uid],
            )
            .await?;
        let ranks: Vec<i32> = (0..passages.len() as i32).collect();
        let zones: Vec<&str> = passages.iter().map(|p| p.zone.as_str()).collect();
        let labels: Vec<Option<&str>> = passages.iter().map(|p| p.label.as_deref()).collect();
        let articles: Vec<Option<&str>> =
            passages.iter().map(|p| p.bill_article.as_deref()).collect();
        let headings: Vec<Option<&str>> = passages.iter().map(|p| p.heading.as_deref()).collect();
        let texts: Vec<&str> = passages.iter().map(|p| p.text.as_str()).collect();
        let checksums: Vec<i64> = passages.iter().map(|p| p.content_checksum).collect();
        let amendments: Vec<String> = passages.iter().map(|p| p.amendments.join(",")).collect();
        let speakers: Vec<String> = passages.iter().map(|p| p.speakers.to_string()).collect();
        let dossiers: Vec<Option<&str>> =
            passages.iter().map(|p| p.dossier_uid.as_deref()).collect();
        self.conn
            .execute(
                "INSERT INTO parliament_passage
                     (document_uid, rank, zone, label, bill_article, heading, text, content_checksum,
                      amendments, speakers, dossier_uid, chamber, kind, dated)
                 SELECT $1, r, z, l, b, h, t, c, string_to_array(a, ','), s::jsonb,
                        coalesce(u.d, doc.dossier_uid), doc.chamber, doc.kind, doc.dated
                 FROM unnest($2::int[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[],
                             $8::bigint[], $9::text[], $10::text[], $11::text[])
                      AS u(r, z, l, b, h, t, c, a, s, d)
                 JOIN parliament_document doc ON doc.uid = $1",
                &[
                    &uid,
                    &ranks,
                    &zones,
                    &labels,
                    &articles,
                    &headings,
                    &texts,
                    &checksums,
                    &amendments,
                    &speakers,
                    &dossiers,
                ],
            )
            .await?;
        self.conn
            .execute(
                "UPDATE parliament_document SET text_checksum = $2, text_visited_at = now()
                 WHERE uid = $1",
                &[&uid, &checksum],
            )
            .await?;
        Ok(())
    }

    /// The dossier of each numbered document of a chamber's legislature, its adopted texts and
    /// amendments aside, whose numbers run apart.
    pub async fn parliament_dossiers_by_number(
        &self,
        chamber: &str,
        legislature: i16,
    ) -> Result<HashMap<String, String>> {
        let rows = self
            .conn
            .query(
                "SELECT number, dossier_uid FROM parliament_document
                 WHERE chamber = $1 AND legislature = $2 AND number IS NOT NULL
                   AND dossier_uid IS NOT NULL AND kind NOT IN ('TA', 'AMEN')
                 ORDER BY uid",
                &[&chamber, &legislature],
            )
            .await?;
        let mut dossiers = HashMap::new();
        for r in rows {
            dossiers.entry(r.get(0)).or_insert(r.get(1));
        }
        Ok(dossiers)
    }

    /// The documents of these kinds with no slug, by uid.
    pub async fn parliament_documents_without_slug(
        &self,
        kinds: &[&str],
    ) -> Result<Vec<ParliamentSlugSource>> {
        let rows = self
            .conn
            .query(
                "SELECT d.uid, d.chamber, d.kind, d.number, d.session, d.legislature, d.title, x.title
                 FROM parliament_document d LEFT JOIN parliament_dossier x ON x.uid = d.dossier_uid
                 WHERE d.slug IS NULL AND d.kind = ANY($1) ORDER BY length(d.uid), d.uid",
                &[&kinds],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentSlugSource {
                uid: r.get(0),
                chamber: r.get(1),
                kind: r.get(2),
                number: r.get(3),
                session: r.get(4),
                legislature: r.get(5),
                title: r.get(6),
                dossier_title: r.get(7),
            })
            .collect())
    }

    pub async fn set_parliament_slugs(&self, slugs: &[(String, String)]) -> Result<u64> {
        let uids: Vec<&str> = slugs.iter().map(|(u, _)| u.as_str()).collect();
        let vals: Vec<&str> = slugs.iter().map(|(_, s)| s.as_str()).collect();
        Ok(self
            .conn
            .execute(
                "UPDATE parliament_document d SET slug = v.slug
                 FROM unnest($1::text[], $2::text[]) AS v(uid, slug)
                 WHERE d.uid = v.uid AND d.slug IS NULL",
                &[&uids, &vals],
            )
            .await?)
    }

    pub async fn parliament_document_by_slug(
        &self,
        slug: &str,
    ) -> Result<Option<ParliamentDocumentView>> {
        let row = self
            .conn
            .query_opt(
                "SELECT d.uid, d.slug, d.chamber, d.kind, d.legislature, d.session, d.number,
                        d.title, d.analysis, d.authors, d.dated, d.url, d.fate,
                        f.title, t.jurisdiction, t.slug, t.title
                 FROM parliament_document d
                 LEFT JOIN parliament_dossier f ON f.uid = d.dossier_uid
                 LEFT JOIN legal_text t ON t.text_uid = f.law_text_uid AND t.slug IS NOT NULL
                 WHERE d.slug = $1",
                &[&slug],
            )
            .await?;
        Ok(row.map(|r| ParliamentDocumentView {
            uid: r.get(0),
            slug: r.get(1),
            chamber: r.get(2),
            kind: r.get(3),
            legislature: r.get(4),
            session: r.get(5),
            number: r.get(6),
            title: r.get(7),
            analysis: r.get(8),
            authors: r.get(9),
            dated: r.get(10),
            url: r.get(11),
            fate: r.get(12),
            dossier_title: r.get(13),
            law: match (r.get(14), r.get(15), r.get(16)) {
                (Some(j), Some(s), Some(t)) => Some((j, s, t)),
                _ => None,
            },
        }))
    }

    /// The passages `query` finds in their text or heading, best first, `limit` of them.
    pub async fn search_parliament_passages(
        &self,
        query: &str,
        limit: i64,
    ) -> Result<Vec<ParliamentPassageHit>> {
        let sql = format!(
            "WITH top AS (
                     SELECT p.id, paradedb.score(p.id) AS score
                     FROM parliament_passage p
                     WHERE p.id @@@ paradedb.boolean(should => ARRAY[
                         paradedb.match('text', $1),
                         paradedb.match('heading', $1)])
                     ORDER BY paradedb.score(p.id) DESC
                     LIMIT $2)
                 SELECT d.slug, d.chamber, d.kind, d.number, d.session, d.legislature, d.title,
                        p.rank, p.label, p.heading, p.text, p.dated,
                        (1.0 / ({ARTICLE_RRF_K} + row_number() OVER (ORDER BY top.score DESC, p.id)))::float4
                 FROM top
                 JOIN parliament_passage p ON p.id = top.id
                 JOIN parliament_document d ON d.uid = p.document_uid
                 WHERE d.slug IS NOT NULL
                 ORDER BY top.score DESC, p.id"
        );
        let rows = self.conn.query(&sql, &[&query, &limit]).await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentPassageHit {
                slug: r.get(0),
                chamber: r.get(1),
                kind: r.get(2),
                number: r.get(3),
                session: r.get(4),
                legislature: r.get(5),
                title: r.get(6),
                rank: r.get(7),
                label: r.get(8),
                heading: r.get(9),
                text: r.get(10),
                dated: r.get(11),
                score: r.get(12),
            })
            .collect())
    }

    /// How many passages `query` finds, under the search leg's predicate.
    pub async fn count_parliament_passages(&self, query: &str) -> Result<i64> {
        let row = self
            .conn
            .query_one(
                r#"SELECT paradedb.aggregate('parliament_passage_bm25',
                       paradedb.boolean(should => ARRAY[
                           paradedb.match('text', $1),
                           paradedb.match('heading', $1)]),
                       '{"total":{"value_count":{"field":"id"}}}'::json)::text"#,
                &[&query],
            )
            .await?;
        let agg: serde_json::Value = serde_json::from_str(row.get(0))
            .map_err(|e| crate::error::StoreError::Invalid(format!("passages aggregate: {e}")))?;
        Ok(agg["total"]["value"].as_f64().unwrap_or(0.0) as i64)
    }

    /// A document's passages in order.
    pub async fn parliament_passages(&self, uid: &str) -> Result<Vec<ParliamentPassageView>> {
        let rows = self
            .conn
            .query(
                "SELECT rank, label, heading, speakers, text FROM parliament_passage
                 WHERE document_uid = $1 ORDER BY rank",
                &[&uid],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentPassageView {
                rank: r.get(0),
                label: r.get(1),
                heading: r.get(2),
                speakers: r.get(3),
                text: r.get(4),
            })
            .collect())
    }

    /// The French laws, by uid, with their title and NOR, which a dossier's law resolves against.
    pub async fn french_laws(&self) -> Result<Vec<(String, String, Option<String>)>> {
        let rows = self
            .conn
            .query(
                "SELECT text_uid, title, nor FROM legal_text
                 WHERE jurisdiction = 'FR' AND nature IN ('LOI', 'LOI_ORGANIQUE', 'LOI_CONSTIT')",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2)))
            .collect())
    }
}
