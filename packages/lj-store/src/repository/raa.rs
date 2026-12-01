//! `raa_document`, the prefectures' recueils, from their listing to their text.

use chrono::{DateTime, NaiveDate, Utc};
use tokio_postgres::types::ToSql;

use super::DecisionRepository;
use crate::error::Result;

const RAA_LOCK_KEY: i64 = 0x6c6a_5f72_6161_5f64; // « lj_raa_d »

/// A transient failure gives up on the recueil after this many.
const MAX_FAILURES: i32 = 5;

pub struct RaaListedRow<'a> {
    pub id: i64,
    pub url: &'a str,
    pub publisher: &'a str,
    pub dept: Option<&'a str>,
    pub published: Option<NaiveDate>,
    pub title: &'a str,
}

pub struct RaaQueued {
    pub id: i64,
    pub url: String,
}

pub struct RaaScanned {
    pub id: i64,
    pub url: String,
    pub pdf_checksum: i64,
    /// One entry per page, `None` while the page awaits its OCR.
    pub pages: Vec<Option<String>>,
    pub ocr_pages: Vec<i32>,
}

/// A recueil read or awaiting its OCR, as of its last write.
pub struct RaaStored {
    pub id: i64,
    pub url: String,
    pub pdf_checksum: i64,
    pub pages: Vec<Option<String>>,
    pub ocr_pages: Vec<i32>,
    /// `ocr` without a body: fetched before the fetch kept the text layer as the body.
    pub bodiless: bool,
    pub visited_at: DateTime<Utc>,
}

pub struct RaaRead<'a> {
    pub id: i64,
    pub pdf_checksum: i64,
    pub pages: &'a [Option<String>],
    pub ocr_pages: &'a [i32],
    /// The recueil's text, its pages once every one is read, which makes it `read`; `None`
    /// keeps the one the row has.
    pub body: Option<&'a str>,
}

/// A recueil as its notice page reads it.
pub struct RaaNotice {
    pub id: i64,
    pub url: String,
    pub publisher: String,
    pub published: Option<NaiveDate>,
    pub title: String,
    pub body: Option<String>,
}

/// A recueil as a journal search lists it.
#[derive(Debug)]
pub struct RaaHitRow {
    pub id: i64,
    pub url: String,
    pub publisher: String,
    pub dept: Option<String>,
    pub published: Option<NaiveDate>,
    pub title: String,
    /// The passage of the body the question matched.
    pub excerpt: Option<String>,
    /// The body's first 300 characters, where a recueil names itself.
    pub head: Option<String>,
}

/// The recueils a journal search reads.
pub struct RaaFilter<'a> {
    /// Every word in the title or the body.
    pub text: Option<&'a str>,
    /// The départements read, every one when empty.
    pub depts: &'a [String],
    /// The earliest publication date kept, inclusive.
    pub date_from: Option<NaiveDate>,
    /// The latest publication date kept, inclusive.
    pub date_to: Option<NaiveDate>,
}

impl RaaFilter<'_> {
    /// The predicate over `r`, none taken down, its parameters numbered from `$n` on, as
    /// [`RaaFilter::params`] gives them.
    fn predicate(&self, n: usize) -> String {
        let (from, to) = (n + 1, n + 2);
        let mut predicate = format!(
            "r.status <> 'gone' AND (cardinality(${n}::text[]) = 0 OR r.dept = ANY(${n}))
             AND (${from}::date IS NULL OR r.published >= ${from})
             AND (${to}::date IS NULL OR r.published <= ${to})"
        );
        if self.text.is_some() {
            let q = n + 3;
            predicate.push_str(&format!(
                " AND r.id @@@ paradedb.boolean(should => ARRAY[
                     paradedb.match('title', ${q}, conjunction_mode => true),
                     paradedb.match('body', ${q}, conjunction_mode => true)])"
            ));
        }
        predicate
    }

    fn params(&self) -> Vec<&(dyn ToSql + Sync)> {
        let mut params: Vec<&(dyn ToSql + Sync)> =
            vec![&self.depts, &self.date_from, &self.date_to];
        if let Some(q) = &self.text {
            params.push(q);
        }
        params
    }
}

impl DecisionRepository<'_> {
    /// A page of the recueils a journal search reads, newest first.
    #[tracing::instrument(name = "db.raa_search", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn raa_search(
        &self,
        f: &RaaFilter<'_>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<RaaHitRow>> {
        let excerpt = match f.text {
            Some(_) => {
                "paradedb.snippet(r.body, start_tag => '', end_tag => '', max_num_chars => 300)"
            }
            None => "NULL::text",
        };
        let sql = format!(
            "SELECT h.*, left(d.body, 300) FROM (
                 SELECT r.id, r.url, r.publisher, r.dept, r.published, r.title, {excerpt}
                 FROM raa_document r
                 WHERE {}
                 ORDER BY r.published DESC NULLS LAST, r.id DESC
                 LIMIT $1 OFFSET $2
             ) h JOIN raa_document d ON d.id = h.id
             ORDER BY h.published DESC NULLS LAST, h.id DESC",
            f.predicate(3)
        );
        let mut params: Vec<&(dyn ToSql + Sync)> = vec![&limit, &offset];
        params.extend(f.params());
        Ok(self
            .conn
            .query(&sql, &params)
            .await?
            .iter()
            .map(|r| RaaHitRow {
                id: r.get(0),
                url: r.get(1),
                publisher: r.get(2),
                dept: r.get(3),
                published: r.get(4),
                title: r.get(5),
                excerpt: r.get(6),
                head: r.get(7),
            })
            .collect())
    }

    /// How many recueils the search reads.
    #[tracing::instrument(name = "db.raa_total", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn raa_total(&self, f: &RaaFilter<'_>) -> Result<i64> {
        let sql = format!(
            "SELECT count(*) FROM raa_document r WHERE {}",
            f.predicate(1)
        );
        Ok(self.conn.query_one(&sql, &f.params()).await?.get(0))
    }

    /// The recueils the search reads per département, whatever départements it chose.
    #[tracing::instrument(name = "db.raa_depts", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn raa_depts(&self, f: &RaaFilter<'_>) -> Result<Vec<(String, i64)>> {
        let every = RaaFilter { depts: &[], ..*f };
        let sql = format!(
            "SELECT r.dept, count(*) FROM raa_document r
             WHERE r.dept IS NOT NULL AND {}
             GROUP BY r.dept",
            every.predicate(1)
        );
        let rows = self.conn.query(&sql, &every.params()).await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The pages of the recueils `ids`, each `None` while it awaits its OCR.
    #[tracing::instrument(name = "db.raa_pages", skip(self, ids), fields(db.system = "postgresql", ids = ids.len()))]
    pub async fn raa_pages(&self, ids: &[i64]) -> Result<Vec<(i64, Vec<Option<String>>)>> {
        Ok(self
            .conn
            .query(
                "SELECT id, coalesce(pages, '{}') FROM raa_document WHERE id = ANY($1)",
                &[&ids],
            )
            .await?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect())
    }

    /// Session lock held by the one run that fetches, released with its connection.
    #[tracing::instrument(name = "db.raa_lock", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_lock(&self) -> Result<bool> {
        let row = self
            .conn
            .query_one("SELECT pg_try_advisory_lock($1)", &[&RAA_LOCK_KEY])
            .await?;
        Ok(row.get(0))
    }

    /// Recueils not seen before, returning how many.
    #[tracing::instrument(name = "db.raa_list", skip(self, rows), fields(db.system = "postgresql", rows = rows.len()))]
    pub async fn raa_list(&self, rows: &[RaaListedRow<'_>]) -> Result<u64> {
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let urls: Vec<&str> = rows.iter().map(|r| r.url).collect();
        let publishers: Vec<&str> = rows.iter().map(|r| r.publisher).collect();
        let depts: Vec<Option<&str>> = rows.iter().map(|r| r.dept).collect();
        let dates: Vec<Option<NaiveDate>> = rows.iter().map(|r| r.published).collect();
        let titles: Vec<&str> = rows.iter().map(|r| r.title).collect();
        Ok(self
            .conn
            .execute(
                "INSERT INTO raa_document (id, url, publisher, dept, published, title) \
                 SELECT * FROM unnest($1::bigint[], $2::text[], $3::text[], $4::text[], \
                                      $5::date[], $6::text[]) \
                 ON CONFLICT (url) DO NOTHING",
                &[&ids, &urls, &publishers, &depts, &dates, &titles],
            )
            .await?)
    }

    /// Next recueils to fetch, newest first, none on `hosts`; one visited in the last six
    /// hours waits.
    #[tracing::instrument(name = "db.raa_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_queue(&self, limit: i64, hosts: &[String]) -> Result<Vec<RaaQueued>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url FROM raa_document \
                 WHERE status = 'listed' AND failures < $1 \
                   AND (visited_at IS NULL OR visited_at < now() - interval '6 hours') \
                   AND split_part(url, '/', 3) <> ALL($3) \
                 ORDER BY published DESC NULLS LAST, id \
                 LIMIT $2",
                &[&MAX_FAILURES, &limit, &hosts],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| RaaQueued {
                id: r.get(0),
                url: r.get(1),
            })
            .collect())
    }

    /// Recueils awaiting their OCR: those without a body, then the `ocr` ones newest first, a
    /// failure putting a recueil behind the others, then with `backlog` the `backlog` ones.
    #[tracing::instrument(name = "db.raa_ocr_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_ocr_queue(&self, limit: i64, backlog: bool) -> Result<Vec<RaaScanned>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url, pdf_checksum, pages, ocr_pages FROM raa_document \
                 WHERE (status = 'ocr' OR ($3 AND status = 'backlog')) AND failures < $1 \
                 ORDER BY body IS NOT NULL, status = 'backlog', failures, \
                   published DESC NULLS LAST, id \
                 LIMIT $2",
                &[&MAX_FAILURES, &limit, &backlog],
            )
            .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RaaScanned {
                    id: r.try_get(0)?,
                    url: r.try_get(1)?,
                    pdf_checksum: r.try_get(2)?,
                    pages: r.try_get(3)?,
                    ocr_pages: r.try_get(4)?,
                })
            })
            .collect()
    }

    /// Recueils with a page read by the OCR, by id from `after` on.
    #[tracing::instrument(name = "db.raa_ocr_read", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_ocr_read(&self, after: i64, limit: i64) -> Result<Vec<RaaScanned>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url, pdf_checksum, pages, ocr_pages FROM raa_document \
                 WHERE id > $1 AND cardinality(ocr_pages) > 0 \
                 ORDER BY id \
                 LIMIT $2",
                &[&after, &limit],
            )
            .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RaaScanned {
                    id: r.try_get(0)?,
                    url: r.try_get(1)?,
                    pdf_checksum: r.try_get(2)?,
                    pages: r.try_get(3)?,
                    ocr_pages: r.try_get(4)?,
                })
            })
            .collect()
    }

    /// Recueils read or awaiting their OCR, by id from `after` on.
    #[tracing::instrument(name = "db.raa_stored", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_stored(&self, after: i64, limit: i64) -> Result<Vec<RaaStored>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url, pdf_checksum, pages, ocr_pages, \
                   status = 'ocr' AND body IS NULL, visited_at FROM raa_document \
                 WHERE id > $1 AND status IN ('read', 'ocr') \
                 ORDER BY id \
                 LIMIT $2",
                &[&after, &limit],
            )
            .await?;
        rows.into_iter()
            .map(|r| {
                Ok(RaaStored {
                    id: r.try_get(0)?,
                    url: r.try_get(1)?,
                    pdf_checksum: r.try_get(2)?,
                    pages: r.try_get(3)?,
                    ocr_pages: r.try_get(4)?,
                    bodiless: r.try_get(5)?,
                    visited_at: r.try_get(6)?,
                })
            })
            .collect()
    }

    /// Back in the OCR queue with `pages`, a `read` recueil as `backlog`, its body kept, and one
    /// without a body given `body`; false when a write came since the row was read.
    #[tracing::instrument(name = "db.raa_requeue", skip(self, r, body), fields(db.system = "postgresql", id = r.id))]
    pub async fn raa_requeue(&self, r: &RaaStored, body: &str) -> Result<bool> {
        let n = self
            .conn
            .execute(
                "UPDATE raa_document \
                 SET status = CASE status WHEN 'read' THEN 'backlog' ELSE status END, \
                   pages = $2, body = COALESCE(body, $4) \
                 WHERE id = $1 AND visited_at = $3",
                &[&r.id, &r.pages, &r.visited_at, &body],
            )
            .await?;
        Ok(n == 1)
    }

    /// `read` once every page is read, else `ocr`, a `backlog` row staying one.
    #[tracing::instrument(name = "db.raa_write", skip(self, r), fields(db.system = "postgresql", id = r.id))]
    pub async fn raa_write(&self, r: &RaaRead<'_>) -> Result<()> {
        let read = r.pages.iter().all(Option::is_some);
        self.conn
            .execute(
                "UPDATE raa_document \
                 SET status = CASE WHEN $6 THEN 'read' WHEN status = 'backlog' THEN 'backlog' \
                   ELSE 'ocr' END, \
                   pdf_checksum = $2, pages = $3, ocr_pages = $4, body = COALESCE($5, body), \
                   visited_at = now(), failures = 0 \
                 WHERE id = $1",
                &[
                    &r.id,
                    &r.pdf_checksum,
                    &r.pages,
                    &r.ocr_pages,
                    &r.body,
                    &read,
                ],
            )
            .await?;
        Ok(())
    }

    /// `gone` or `unreadable`: left out of the queue for good.
    #[tracing::instrument(name = "db.raa_close", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_close(&self, id: i64, status: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE raa_document SET status = $2, visited_at = now() WHERE id = $1",
                &[&id, &status],
            )
            .await?;
        Ok(())
    }

    #[tracing::instrument(name = "db.raa_failed", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_failed(&self, id: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE raa_document SET failures = failures + 1, visited_at = now() WHERE id = $1",
                &[&id],
            )
            .await?;
        Ok(())
    }

    /// A recueil its prefecture still serves.
    #[tracing::instrument(name = "db.raa_notice", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_notice(&self, id: i64) -> Result<Option<RaaNotice>> {
        let row = self
            .conn
            .query_opt(
                "SELECT id, url, publisher, published, title, body FROM raa_document \
                 WHERE id = $1 AND status <> 'gone'",
                &[&id],
            )
            .await?;
        Ok(row.map(|r| RaaNotice {
            id: r.get(0),
            url: r.get(1),
            publisher: r.get(2),
            published: r.get(3),
            title: r.get(4),
            body: r.get(5),
        }))
    }

    /// Recueils per status.
    #[tracing::instrument(name = "db.raa_counts", skip(self), fields(db.system = "postgresql"))]
    pub async fn raa_counts(&self) -> Result<Vec<(String, i64)>> {
        let rows = self
            .conn
            .query(
                "SELECT status, count(*) FROM raa_document GROUP BY status ORDER BY status",
                &[],
            )
            .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
    }
}
