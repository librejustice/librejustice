//! `parliament_dossier` and `parliament_document`: a bill's procedure, a chamber's documents under their native ids.

use std::collections::HashMap;

use chrono::NaiveDate;
use pgvector::Vector;

use super::referential::{ARTICLE_RRF_K, NORM_VECTOR_PROBES};
use super::DecisionRepository;
use crate::error::Result;

/// Pieces the passages' vector leg reads before it keeps one per passage, as the norms' leg.
const PASSAGE_VECTOR_FETCH: i64 = 300;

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
    /// `[{stage, stage_label, code, label, date, organ, rapporteurs, texts, outcome}]`.
    pub procedure: serde_json::Value,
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

/// A dossier as its page reads it, with the law it gave.
pub struct ParliamentDossierView {
    pub uid: String,
    pub slug: String,
    pub title: String,
    pub kind: String,
    pub state: String,
    pub source: String,
    pub opened: Option<NaiveDate>,
    pub closed: Option<NaiveDate>,
    pub procedure: serde_json::Value,
    /// Its jurisdiction, slug and title.
    pub law: Option<(String, String, String)>,
}

/// A dossier's amendments on one text of one chamber.
pub struct ParliamentDossierAmendments {
    pub chamber: String,
    /// The number of the text they amend, as their title gives it.
    pub text_number: Option<String>,
    pub count: i64,
    pub adopted: i64,
    pub first: Option<NaiveDate>,
    pub last: Option<NaiveDate>,
}

/// A document a dossier's page names, by any of its ids.
pub struct ParliamentDossierDocument {
    pub uid: String,
    pub aliases: Vec<String>,
    pub slug: Option<String>,
    pub chamber: String,
    pub kind: String,
    pub number: Option<String>,
    pub session: Option<String>,
    pub legislature: Option<i16>,
    pub title: Option<String>,
    pub dated: Option<NaiveDate>,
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
    pub dossier_slug: Option<String>,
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
    pub dossier_title: Option<String>,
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
                     law_text_uid, source, content_checksum, procedure)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
                 ON CONFLICT (uid) DO UPDATE SET
                     aliases = EXCLUDED.aliases, title = EXCLUDED.title, kind = EXCLUDED.kind,
                     state = EXCLUDED.state, opened = EXCLUDED.opened, closed = EXCLUDED.closed,
                     law_text_uid = EXCLUDED.law_text_uid, source = EXCLUDED.source,
                     content_checksum = EXCLUDED.content_checksum,
                     procedure = EXCLUDED.procedure, updated_at = now()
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
                    &row.procedure,
                ],
            )
            .await?;
        Ok(())
    }

    /// A chamber's documents whose page `url_pattern` matches and no visit has read, newest first,
    /// and those whose page was missing, asked again daily while under 120 days old; with
    /// `recut_before`, those whose page a visit read before it.
    pub async fn parliament_texts_to_read(
        &self,
        chamber: &str,
        url_pattern: &str,
        recut_before: Option<chrono::DateTime<chrono::Utc>>,
        limit: i64,
    ) -> Result<Vec<(String, String)>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, url FROM parliament_document
                 WHERE chamber = $1 AND url ~ $2
                   AND CASE WHEN $3::timestamptz IS NULL
                            THEN text_visited_at IS NULL
                                 OR (text_checksum IS NULL AND dated > current_date - 120
                                     AND text_visited_at < now() - interval '20 hours')
                            ELSE text_checksum IS NOT NULL AND text_visited_at < $3 END
                 ORDER BY dated DESC NULLS LAST, uid LIMIT $4",
                &[&chamber, &url_pattern, &recut_before, &limit],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// A document's passages as heading and text checksum, in order.
    pub async fn parliament_passage_shape(&self, uid: &str) -> Result<Vec<(Option<String>, i64)>> {
        let rows = self
            .conn
            .query(
                "SELECT heading, content_checksum FROM parliament_passage
                 WHERE document_uid = $1 ORDER BY rank",
                &[&uid],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// A document's text visit stamped with the page's checksum, `None` when the site has no page.
    pub async fn stamp_parliament_text_visit(
        &self,
        uid: &str,
        checksum: Option<i64>,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE parliament_document SET text_checksum = $2, text_visited_at = now()
                 WHERE uid = $1",
                &[&uid, &checksum],
            )
            .await?;
        Ok(())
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
        self.stamp_parliament_text_visit(uid, checksum).await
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

    /// Writes the register's names, `(uid, name)`; the rows added or renamed.
    pub async fn upsert_parliament_register(&self, entries: &[(String, String)]) -> Result<u64> {
        let uids: Vec<&str> = entries.iter().map(|(u, _)| u.as_str()).collect();
        let names: Vec<&str> = entries.iter().map(|(_, n)| n.as_str()).collect();
        Ok(self
            .conn
            .execute(
                "INSERT INTO parliament_register (uid, name)
                 SELECT * FROM unnest($1::text[], $2::text[])
                 ON CONFLICT (uid) DO UPDATE SET name = EXCLUDED.name
                 WHERE parliament_register.name <> EXCLUDED.name",
                &[&uids, &names],
            )
            .await?)
    }

    /// The register's names of `uids`, those it knows.
    pub async fn parliament_register_names(
        &self,
        uids: &[&str],
    ) -> Result<HashMap<String, String>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, name FROM parliament_register WHERE uid = ANY($1)",
                &[&uids],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The dossiers with no address, their uid and title, those that gave a law first, then the
    /// newest: the first takes a title's bare slug.
    pub async fn parliament_dossiers_without_slug(&self) -> Result<Vec<(String, String)>> {
        let rows = self
            .conn
            .query(
                "SELECT uid, title FROM parliament_dossier WHERE slug IS NULL
                 ORDER BY law_text_uid IS NULL, opened DESC NULLS LAST, uid",
                &[],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    pub async fn set_parliament_dossier_slugs(&self, slugs: &[(String, String)]) -> Result<u64> {
        let uids: Vec<&str> = slugs.iter().map(|(u, _)| u.as_str()).collect();
        let vals: Vec<&str> = slugs.iter().map(|(_, s)| s.as_str()).collect();
        Ok(self
            .conn
            .execute(
                "UPDATE parliament_dossier d SET slug = v.slug
                 FROM unnest($1::text[], $2::text[]) AS v(uid, slug)
                 WHERE d.uid = v.uid AND d.slug IS NULL",
                &[&uids, &vals],
            )
            .await?)
    }

    /// Deletes the documents `uids`, each now an alias of another; those deleted.
    pub async fn delete_parliament_documents(&self, uids: &[String]) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "DELETE FROM parliament_document WHERE uid = ANY($1)",
                &[&uids],
            )
            .await?)
    }

    pub async fn parliament_dossier_by_slug(
        &self,
        slug: &str,
    ) -> Result<Option<ParliamentDossierView>> {
        let row = self
            .conn
            .query_opt(
                "SELECT x.uid, x.slug, x.title, x.kind, x.state, x.opened, x.procedure,
                        t.jurisdiction, t.slug, t.title, x.source, x.closed
                 FROM parliament_dossier x
                 LEFT JOIN legal_text t ON t.text_uid = x.law_text_uid AND t.slug IS NOT NULL
                 WHERE x.slug = $1",
                &[&slug],
            )
            .await?;
        Ok(row.map(|r| ParliamentDossierView {
            uid: r.get(0),
            slug: r.get(1),
            title: r.get(2),
            kind: r.get(3),
            state: r.get(4),
            source: r.get(10),
            opened: r.get(5),
            closed: r.get(11),
            procedure: r.get(6),
            law: match (r.get(7), r.get(8), r.get(9)) {
                (Some(j), Some(s), Some(t)) => Some((j, s, t)),
                _ => None,
            },
        }))
    }

    /// The documents of dossier `uid` but its amendments, and those `ids` name by any of their ids.
    pub async fn parliament_dossier_documents(
        &self,
        uid: &str,
        ids: &[&str],
    ) -> Result<Vec<ParliamentDossierDocument>> {
        let rows = self
            .conn
            .query(
                "SELECT d.uid, d.aliases, d.slug, d.chamber, d.kind, d.number, d.session,
                        d.legislature, d.title, d.dated
                 FROM parliament_document d
                 WHERE (d.dossier_uid = $1 AND d.kind <> 'AMEN')
                    OR d.uid = ANY($2) OR d.aliases && $2
                 ORDER BY d.dated NULLS LAST, d.uid",
                &[&uid, &ids],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentDossierDocument {
                uid: r.get(0),
                aliases: r.get(1),
                slug: r.get(2),
                chamber: r.get(3),
                kind: r.get(4),
                number: r.get(5),
                session: r.get(6),
                legislature: r.get(7),
                title: r.get(8),
                dated: r.get(9),
            })
            .collect())
    }

    /// The dossiers that gave law `text_uid` and have a page, their slug and title.
    pub async fn parliament_dossiers_of_law(
        &self,
        text_uid: &str,
    ) -> Result<Vec<(String, String)>> {
        let rows = self
            .conn
            .query(
                "SELECT slug, title FROM parliament_dossier
                 WHERE law_text_uid = $1 AND slug IS NOT NULL ORDER BY opened NULLS LAST, uid",
                &[&text_uid],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// Moves each absorbed dossier's passages to the dossier that absorbs it, then deletes the
    /// absorbed one; `pairs` is (absorbed, absorbing). The dossiers deleted.
    pub async fn fold_parliament_dossiers(&self, pairs: &[(String, String)]) -> Result<u64> {
        let (from, into): (Vec<&str>, Vec<&str>) =
            pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())).unzip();
        self.conn
            .execute(
                "UPDATE parliament_passage p SET dossier_uid = f.into_uid
                 FROM unnest($1::text[], $2::text[]) AS f(from_uid, into_uid)
                 WHERE p.dossier_uid = f.from_uid",
                &[&from, &into],
            )
            .await?;
        Ok(self
            .conn
            .execute(
                "DELETE FROM parliament_dossier WHERE uid = ANY($1)",
                &[&from],
            )
            .await?)
    }

    /// The slug of the first dossier with a page of each law of `text_uids`, by law.
    pub async fn parliament_dossier_of_laws(
        &self,
        text_uids: &[String],
    ) -> Result<Vec<(String, String)>> {
        let rows = self
            .conn
            .query(
                "SELECT DISTINCT ON (law_text_uid) law_text_uid, slug FROM parliament_dossier
                 WHERE law_text_uid = ANY($1) AND slug IS NOT NULL
                 ORDER BY law_text_uid, opened NULLS LAST, uid",
                &[&text_uids],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The sittings that discuss dossier `uid`, each with the rank of its first passage on it.
    pub async fn parliament_dossier_sittings(&self, uid: &str) -> Result<Vec<(String, i32)>> {
        let rows = self
            .conn
            .query(
                "SELECT DISTINCT ON (document_uid) document_uid, rank FROM parliament_passage
                 WHERE dossier_uid = $1 AND kind = 'CRSA' ORDER BY document_uid, rank",
                &[&uid],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The amendments of dossier `uid` by chamber and the number of the text they amend: how many,
    /// how many adopted, their first and last day.
    pub async fn parliament_dossier_amendments(
        &self,
        uid: &str,
    ) -> Result<Vec<ParliamentDossierAmendments>> {
        let rows = self
            .conn
            .query(
                "SELECT chamber, substring(title FROM 'au texte n° (\\S+)'), count(*),
                        count(*) FILTER (WHERE fate ILIKE 'adopt%'), min(dated), max(dated)
                 FROM parliament_document WHERE dossier_uid = $1 AND kind = 'AMEN'
                 GROUP BY 1, 2",
                &[&uid],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentDossierAmendments {
                chamber: r.get(0),
                text_number: r.get(1),
                count: r.get(2),
                adopted: r.get(3),
                first: r.get(4),
                last: r.get(5),
            })
            .collect())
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
                        f.title, t.jurisdiction, t.slug, t.title, f.slug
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
            dossier_slug: r.get(17),
            law: match (r.get(14), r.get(15), r.get(16)) {
                (Some(j), Some(s), Some(t)) => Some((j, s, t)),
                _ => None,
            },
        }))
    }

    /// The passages `query` finds in their text or heading, fused by RRF with those nearest its
    /// vector `query_vec`, best first, `limit` at most, a heading with no text of its own left out.
    pub async fn search_parliament_passages(
        &self,
        query: &str,
        query_vec: Option<&[f32]>,
        limit: i64,
    ) -> Result<Vec<ParliamentPassageHit>> {
        let served = "JOIN parliament_passage p ON p.id = l.id
                      JOIN parliament_document d ON d.uid = p.document_uid
                      WHERE d.slug IS NOT NULL AND p.text <> ''";
        let (nearest, nearest_ranks) = match query_vec {
            Some(_) => (
                format!(
                    ",
                 pieces AS (
                     SELECT v.passage_id AS id,
                            v.embedding <=> quantize_to_rabitq4($3::vector)::rabitq4(512) AS distance
                     FROM parliament_passage_vector v
                     ORDER BY distance LIMIT {PASSAGE_VECTOR_FETCH}),
                 nearest AS (
                     SELECT l.id, row_number() OVER (ORDER BY l.distance, l.id) AS r
                     FROM (SELECT id, min(distance) AS distance FROM pieces GROUP BY id) l
                     {served}
                     ORDER BY r LIMIT $2)"
                ),
                " UNION ALL SELECT id, r FROM nearest",
            ),
            None => (String::new(), ""),
        };
        let sql = format!(
            "WITH top AS (
                     SELECT p.id, paradedb.score(p.id) AS score
                     FROM parliament_passage p
                     WHERE p.id @@@ paradedb.boolean(should => ARRAY[
                         paradedb.match('text', $1),
                         paradedb.match('heading', $1)])
                     ORDER BY paradedb.score(p.id) DESC
                     LIMIT $2),
                 lexical AS (
                     SELECT l.id, row_number() OVER (ORDER BY l.score DESC, l.id) AS r
                     FROM top l
                     {served}){nearest},
                 fused AS (
                     SELECT id, sum(1.0 / ({ARTICLE_RRF_K} + r))::float4 AS score
                     FROM (SELECT id, r FROM lexical{nearest_ranks}) l
                     GROUP BY id
                     ORDER BY score DESC, id
                     LIMIT $2)
             SELECT d.slug, d.chamber, d.kind, d.number, d.session, d.legislature, d.title,
                    p.rank, p.label, p.heading, p.text, p.dated, f.score, x.title
             FROM fused f
             JOIN parliament_passage p ON p.id = f.id
             JOIN parliament_document d ON d.uid = p.document_uid
             LEFT JOIN parliament_dossier x ON x.uid = d.dossier_uid
             ORDER BY f.score DESC, p.id"
        );
        let rows = match query_vec {
            None => self.conn.query(&sql, &[&query, &limit]).await?,
            Some(v) => {
                let v = Vector::from(v.to_vec());
                self.conn
                    .batch_execute(&format!(
                        "BEGIN; SET LOCAL vchordrq.probes = {NORM_VECTOR_PROBES}"
                    ))
                    .await?;
                match self.conn.query(&sql, &[&query, &limit, &v]).await {
                    Ok(rows) => {
                        self.conn.batch_execute("COMMIT").await?;
                        rows
                    }
                    Err(e) => {
                        let _ = self.conn.batch_execute("ROLLBACK").await;
                        return Err(e.into());
                    }
                }
            }
        };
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
                dossier_title: r.get(13),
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
