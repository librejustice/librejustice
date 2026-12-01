//! `inpi_deed`, a company's public deeds at the INPI's register and the start of their text.

use chrono::NaiveDate;

use super::DecisionRepository;
use crate::error::Result;

/// A public deed as its company's listing gives it.
pub struct InpiDeedRow<'a> {
    pub inpi_id: &'a str,
    pub siren: &'a str,
    pub filed: Option<NaiveDate>,
    pub title: &'a str,
    pub kinds: &'a str,
}

impl DecisionRepository<'_> {
    /// A row per deed, the company named from `entity`; a deed already read keeps its text.
    #[tracing::instrument(name = "db.inpi_deeds_upsert", skip_all, fields(db.system = "postgresql", rows = rows.len()))]
    pub async fn inpi_deeds_upsert(&self, rows: &[InpiDeedRow<'_>]) -> Result<u64> {
        let ids: Vec<&str> = rows.iter().map(|r| r.inpi_id).collect();
        let sirens: Vec<&str> = rows.iter().map(|r| r.siren).collect();
        let filed: Vec<Option<NaiveDate>> = rows.iter().map(|r| r.filed).collect();
        let titles: Vec<&str> = rows.iter().map(|r| r.title).collect();
        let kinds: Vec<&str> = rows.iter().map(|r| r.kinds).collect();
        Ok(self
            .conn
            .execute(
                "INSERT INTO inpi_deed (inpi_id, siren, filed, title, kinds, company)
                 SELECT u.inpi_id, u.siren, u.filed, u.title, u.kinds, e.denomination
                 FROM unnest($1::text[], $2::text[], $3::date[], $4::text[], $5::text[])
                      AS u(inpi_id, siren, filed, title, kinds)
                 LEFT JOIN entity e ON e.uid = 'siren:' || u.siren
                 ON CONFLICT (inpi_id) DO UPDATE SET
                     siren = EXCLUDED.siren, filed = EXCLUDED.filed, title = EXCLUDED.title,
                     kinds = EXCLUDED.kinds, company = EXCLUDED.company
                 WHERE (inpi_deed.siren, inpi_deed.filed, inpi_deed.title, inpi_deed.kinds,
                        inpi_deed.company)
                       IS DISTINCT FROM
                       (EXCLUDED.siren, EXCLUDED.filed, EXCLUDED.title, EXCLUDED.kinds,
                        EXCLUDED.company)",
                &[&ids, &sirens, &filed, &titles, &kinds],
            )
            .await?)
    }

    /// Deletes the rows of `sirens` whose deed is not among `kept`.
    #[tracing::instrument(name = "db.inpi_deeds_prune", skip_all, fields(db.system = "postgresql", sirens = sirens.len()))]
    pub async fn inpi_deeds_prune(&self, sirens: &[String], kept: &[&str]) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "DELETE FROM inpi_deed WHERE siren = ANY($1) AND NOT (inpi_id = ANY($2))",
                &[&sirens, &kept],
            )
            .await?)
    }

    /// A downloaded deed's page count and the start of its text layer, `None` for a scan.
    #[tracing::instrument(name = "db.inpi_deed_read", skip(self, body), fields(db.system = "postgresql"))]
    pub async fn inpi_deed_read(
        &self,
        inpi_id: &str,
        pages: i32,
        body: Option<&str>,
    ) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "UPDATE inpi_deed SET pages = $2, body = $3 WHERE inpi_id = $1",
                &[&inpi_id, &pages, &body],
            )
            .await?)
    }

    /// Of `ids`, those with a row, and whether their PDF was read.
    #[tracing::instrument(name = "db.inpi_deeds_held", skip_all, fields(db.system = "postgresql", ids = ids.len()))]
    pub async fn inpi_deeds_held(&self, ids: &[&str]) -> Result<Vec<(String, bool)>> {
        let rows = self
            .conn
            .query(
                "SELECT inpi_id, pages IS NOT NULL FROM inpi_deed WHERE inpi_id = ANY($1)",
                &[&ids],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }
}

/// What a deed search keeps: every word of `text` in one of the deed's text fields, the deeds of
/// `siren`, those filed from `from` to `to`.
#[derive(Debug, Default)]
pub struct InpiDeedFilter<'a> {
    pub text: Option<&'a str>,
    pub siren: Option<&'a str>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

/// A deed as a journal search lists it.
#[derive(Debug)]
pub struct InpiDeedHit {
    pub inpi_id: String,
    pub siren: String,
    pub filed: Option<NaiveDate>,
    pub title: String,
    pub company: Option<String>,
    /// The page of the text the first word matched is on.
    pub page: Option<i32>,
    /// The passage of the text the words matched.
    pub excerpt: Option<String>,
}

fn deed_predicate(text: bool) -> &'static str {
    match text {
        true => {
            "($1::text IS NULL OR d.siren = $1) AND ($2::date IS NULL OR d.filed >= $2)
             AND ($3::date IS NULL OR d.filed <= $3)
             AND d.id @@@ paradedb.boolean(should => ARRAY[
                 paradedb.match('title', $4, conjunction_mode => true),
                 paradedb.match('kinds', $4, conjunction_mode => true),
                 paradedb.match('company', $4, conjunction_mode => true),
                 paradedb.match('body', $4, conjunction_mode => true)])"
        }
        false => {
            "($1::text IS NULL OR d.siren = $1) AND ($2::date IS NULL OR d.filed >= $2)
             AND ($3::date IS NULL OR d.filed <= $3)"
        }
    }
}

impl DecisionRepository<'_> {
    /// The deeds a journal search reads, the best matched first, else the newest filed.
    #[tracing::instrument(name = "db.inpi_deed_search", skip(self), fields(db.system = "postgresql"))]
    pub async fn inpi_deed_search(
        &self,
        filter: &InpiDeedFilter<'_>,
        limit: i64,
    ) -> Result<Vec<InpiDeedHit>> {
        let rows = match filter.text {
            Some(text) => {
                let sql = format!(
                    "SELECT h.inpi_id, h.siren, h.filed, h.title, h.company,
                            1 + length(h.before) - length(replace(h.before, E'\\f', '')),
                            h.excerpt
                     FROM (
                         SELECT d.id, d.inpi_id, d.siren, d.filed, d.title, d.company,
                                paradedb.score(d.id) AS score,
                                convert_from(substring(convert_to(d.body, 'UTF8') FROM 1
                                    FOR (paradedb.snippet_positions(d.body, \"limit\" => 1))[1][1]),
                                    'UTF8') AS before,
                                replace(paradedb.snippet(d.body, start_tag => '', end_tag => '',
                                    max_num_chars => 300), E'\\f', ' ') AS excerpt
                         FROM inpi_deed d
                         WHERE {}
                         ORDER BY score DESC, d.filed DESC NULLS LAST, d.id DESC
                         LIMIT $5
                     ) h
                     ORDER BY h.score DESC, h.filed DESC NULLS LAST, h.id DESC",
                    deed_predicate(true)
                );
                self.conn
                    .query(
                        &sql,
                        &[&filter.siren, &filter.from, &filter.to, &text, &limit],
                    )
                    .await?
            }
            None => {
                let sql = format!(
                    "SELECT d.inpi_id, d.siren, d.filed, d.title, d.company, NULL::int, NULL::text
                     FROM inpi_deed d
                     WHERE {}
                     ORDER BY d.filed DESC NULLS LAST, d.id DESC
                     LIMIT $4",
                    deed_predicate(false)
                );
                self.conn
                    .query(&sql, &[&filter.siren, &filter.from, &filter.to, &limit])
                    .await?
            }
        };
        Ok(rows
            .iter()
            .map(|r| InpiDeedHit {
                inpi_id: r.get(0),
                siren: r.get(1),
                filed: r.get(2),
                title: r.get(3),
                company: r.get(4),
                page: r.get(5),
                excerpt: r.get(6),
            })
            .collect())
    }

    /// How many deeds the search reads.
    #[tracing::instrument(name = "db.inpi_deed_total", skip(self), fields(db.system = "postgresql"))]
    pub async fn inpi_deed_total(&self, filter: &InpiDeedFilter<'_>) -> Result<i64> {
        let sql = format!(
            "SELECT count(*) FROM inpi_deed d WHERE {}",
            deed_predicate(filter.text.is_some())
        );
        let text = filter.text.unwrap_or_default();
        let row = match filter.text {
            Some(_) => {
                self.conn
                    .query_one(&sql, &[&filter.siren, &filter.from, &filter.to, &text])
                    .await?
            }
            None => {
                self.conn
                    .query_one(&sql, &[&filter.siren, &filter.from, &filter.to])
                    .await?
            }
        };
        Ok(row.get(0))
    }

    /// A deed's row, its company named.
    #[tracing::instrument(name = "db.inpi_deed", skip(self), fields(db.system = "postgresql"))]
    pub async fn inpi_deed(&self, siren: &str, inpi_id: &str) -> Result<Option<InpiDeedHit>> {
        let row = self
            .conn
            .query_opt(
                "SELECT inpi_id, siren, filed, title, company FROM inpi_deed
                 WHERE inpi_id = $1 AND siren = $2",
                &[&inpi_id, &siren],
            )
            .await?;
        Ok(row.map(|r| InpiDeedHit {
            inpi_id: r.get(0),
            siren: r.get(1),
            filed: r.get(2),
            title: r.get(3),
            company: r.get(4),
            page: None,
            excerpt: None,
        }))
    }
}

impl DecisionRepository<'_> {
    /// Whether the harvest has listed the company, and its name.
    #[tracing::instrument(name = "db.inpi_company", skip(self), fields(db.system = "postgresql"))]
    pub async fn inpi_company(&self, siren: &str) -> Result<(bool, Option<String>)> {
        let row = self
            .conn
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM inpi_deed WHERE siren = $1),
                        (SELECT denomination FROM entity WHERE uid = 'siren:' || $1)",
                &[&siren],
            )
            .await?;
        Ok((row.get(0), row.get(1)))
    }
}
