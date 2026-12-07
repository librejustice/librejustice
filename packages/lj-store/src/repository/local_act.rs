//! `local_act`, the local authorities' acts the open-data feeds list, and `local_act_feed`, the feeds.

use chrono::{DateTime, NaiveDate, Utc};

use super::DecisionRepository;
use crate::error::Result;

/// The fifth visit that brings no file makes the act `failed`.
const MAX_FAILURES: i16 = 5;

/// The run each command holds alone, a list and a fetch reading side by side.
#[derive(Debug, Clone, Copy)]
pub enum LocalActLock {
    Discover,
    List,
    Fetch,
    Place,
    Ocr,
}

impl LocalActLock {
    fn key(self) -> i64 {
        match self {
            Self::Discover => 0x6c6a_5f61_6374_5f64, // « lj_act_d »
            Self::List => 0x6c6a_5f61_6374_5f6c,     // « lj_act_l »
            Self::Fetch => 0x6c6a_5f61_6374_5f66,    // « lj_act_f »
            Self::Place => 0x6c6a_5f61_6374_5f70,    // « lj_act_p »
            Self::Ocr => 0x6c6a_5f61_6374_5f6f,      // « lj_act_o »
        }
    }
}

/// A feed as its discovery found it.
pub struct LocalActFeedRow {
    pub key: String,
    /// `scdl_csv`, `ods`, or a Digitech product: `webdelibplus`, `webdelib`, `arcade`.
    pub kind: &'static str,
    /// The CSV its rows are read from, or the portal's base.
    pub url: String,
    pub publisher: String,
    pub title: String,
    pub columns: Vec<String>,
}

/// A feed as its listing reads it.
pub struct LocalActFeed {
    pub key: String,
    pub kind: String,
    pub url: String,
    pub publisher: String,
    pub listed_at: Option<DateTime<Utc>>,
}

/// An act as its feed lists it, every field as the feed gives it.
pub struct LocalActListed {
    pub id: i64,
    /// `None` leaves the act out of the fetch queue.
    pub url: Option<String>,
    pub siren: Option<String>,
    pub insee: Option<String>,
    pub authority: String,
    pub kind: Option<String>,
    pub number: Option<String>,
    pub act_date: Option<NaiveDate>,
    pub subject: Option<String>,
}

pub struct LocalActQueued {
    pub id: i64,
    pub url: String,
}

/// A read act whose scanned pages the OCR reads.
pub struct LocalActScanned {
    pub id: i64,
    pub url: String,
    pub pdf_checksum: i64,
    pub page_count: i32,
    /// The numbers of the pages awaiting the OCR, from 1.
    pub ocr_pages: Vec<i32>,
}

/// An act whose PDF was read.
pub struct LocalActRead<'a> {
    pub id: i64,
    pub pdf_checksum: i64,
    pub page_count: i32,
    /// The numbers of the pages awaiting the OCR, from 1; none makes the act `read`, else `ocr`.
    pub ocr_pages: &'a [i32],
    pub body: &'a str,
}

/// A commune's INSEE code, its département the first two characters, three overseas.
const INSEE: &str = "'^([0-9]{5}|2[AB][0-9]{3})$'";

/// The départements an act falls under: its authority's, else its commune's.
fn placed(insee: &str) -> String {
    format!(
        "coalesce(l.depts, CASE WHEN {insee} ~ {INSEE} \
           THEN ARRAY[CASE WHEN {insee} LIKE '97%' THEN left({insee}, 3) ELSE left({insee}, 2) END] \
           ELSE '{{}}'::text[] END)"
    )
}

impl DecisionRepository<'_> {
    /// Session lock held by the one run of `lock`, released with its connection.
    #[tracing::instrument(name = "db.local_act_lock", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_lock(&self, lock: LocalActLock) -> Result<bool> {
        let row = self
            .conn
            .query_one("SELECT pg_try_advisory_lock($1)", &[&lock.key()])
            .await?;
        Ok(row.get(0))
    }

    /// Feeds stored or found again, returning how many are new.
    #[tracing::instrument(name = "db.local_act_feed_upsert", skip(self, feeds), fields(db.system = "postgresql", feeds = feeds.len()))]
    pub async fn local_act_feed_upsert(&self, feeds: &[LocalActFeedRow]) -> Result<usize> {
        let mut new = 0;
        for f in feeds {
            let row = self
                .conn
                .query_one(
                    "INSERT INTO local_act_feed (key, kind, url, publisher, title, columns) \
                     VALUES ($1, $2, $3, $4, $5, $6) \
                     ON CONFLICT (key) DO UPDATE SET kind = EXCLUDED.kind, url = EXCLUDED.url, \
                       publisher = EXCLUDED.publisher, title = EXCLUDED.title, \
                       columns = EXCLUDED.columns, seen_at = now() \
                     RETURNING xmax = 0",
                    &[&f.key, &f.kind, &f.url, &f.publisher, &f.title, &f.columns],
                )
                .await?;
            new += usize::from(row.get::<_, bool>(0));
        }
        Ok(new)
    }

    /// Every feed, or the one keyed `key`, by key.
    #[tracing::instrument(name = "db.local_act_feeds", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_feeds(&self, key: Option<&str>) -> Result<Vec<LocalActFeed>> {
        let rows = self
            .conn
            .query(
                "SELECT key, kind, url, publisher, listed_at FROM local_act_feed \
                 WHERE $1::text IS NULL OR key = $1 ORDER BY key",
                &[&key],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| LocalActFeed {
                key: r.get(0),
                kind: r.get(1),
                url: r.get(2),
                publisher: r.get(3),
                listed_at: r.get(4),
            })
            .collect())
    }

    #[tracing::instrument(name = "db.local_act_feed_listed", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_feed_listed(&self, key: &str, rows: i32) -> Result<()> {
        self.conn
            .execute(
                "UPDATE local_act_feed SET listed_at = now(), listed_rows = $2 WHERE key = $1",
                &[&key, &rows],
            )
            .await?;
        Ok(())
    }

    /// Acts not seen before, and those `feed` lists with other fields, an act another feed listed
    /// first left to it; how many are new and how many changed.
    #[tracing::instrument(name = "db.local_act_list", skip(self, rows), fields(db.system = "postgresql", rows = rows.len()))]
    pub async fn local_act_list(
        &self,
        feed: &str,
        rows: &[LocalActListed],
    ) -> Result<(usize, usize)> {
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let urls: Vec<Option<&str>> = rows.iter().map(|r| r.url.as_deref()).collect();
        let sirens: Vec<Option<&str>> = rows.iter().map(|r| r.siren.as_deref()).collect();
        let insees: Vec<Option<&str>> = rows.iter().map(|r| r.insee.as_deref()).collect();
        let authorities: Vec<&str> = rows.iter().map(|r| r.authority.as_str()).collect();
        let kinds: Vec<Option<&str>> = rows.iter().map(|r| r.kind.as_deref()).collect();
        let numbers: Vec<Option<&str>> = rows.iter().map(|r| r.number.as_deref()).collect();
        let dates: Vec<Option<NaiveDate>> = rows.iter().map(|r| r.act_date).collect();
        let subjects: Vec<Option<&str>> = rows.iter().map(|r| r.subject.as_deref()).collect();
        let written = self
            .conn
            .query(
                "INSERT INTO local_act AS a \
                   (id, url, feed, siren, insee, authority, kind, number, act_date, subject, state) \
                 SELECT u.id, u.url, $1, u.siren, u.insee, u.authority, u.kind, u.number, \
                   u.act_date, u.subject, CASE WHEN u.url IS NULL THEN 'no_url' ELSE 'listed' END \
                 FROM unnest($2::bigint[], $3::text[], $4::text[], $5::text[], $6::text[], \
                             $7::text[], $8::text[], $9::date[], $10::text[]) \
                   AS u(id, url, siren, insee, authority, kind, number, act_date, subject) \
                 ON CONFLICT (id) DO UPDATE SET siren = EXCLUDED.siren, insee = EXCLUDED.insee, \
                   authority = EXCLUDED.authority, kind = EXCLUDED.kind, number = EXCLUDED.number, \
                   act_date = EXCLUDED.act_date, subject = EXCLUDED.subject \
                 WHERE a.feed = EXCLUDED.feed \
                   AND (a.siren, a.insee, a.authority, a.kind, a.number, a.act_date, a.subject) \
                   IS DISTINCT FROM (EXCLUDED.siren, EXCLUDED.insee, EXCLUDED.authority, \
                     EXCLUDED.kind, EXCLUDED.number, EXCLUDED.act_date, EXCLUDED.subject) \
                 RETURNING xmax = 0",
                &[
                    &feed,
                    &ids,
                    &urls,
                    &sirens,
                    &insees,
                    &authorities,
                    &kinds,
                    &numbers,
                    &dates,
                    &subjects,
                ],
            )
            .await?;
        let new = written.iter().filter(|r| r.get::<_, bool>(0)).count();
        Ok((new, written.len() - new))
    }

    /// The hosts holding acts to fetch, the busiest first, under `feed` and `host` when given,
    /// none of `held`.
    #[tracing::instrument(name = "db.local_act_queue_hosts", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_queue_hosts(
        &self,
        feed: Option<&str>,
        host: Option<&str>,
        held: &[&str],
    ) -> Result<Vec<String>> {
        let rows = self
            .conn
            .query(
                "SELECT split_part(url, '/', 3) AS host FROM local_act \
                 WHERE state = 'listed' \
                   AND (fetched_at IS NULL OR fetched_at < now() - interval '1 day') \
                   AND ($1::text IS NULL OR feed = $1) \
                   AND ($2::text IS NULL OR split_part(url, '/', 3) = $2) \
                   AND split_part(url, '/', 3) <> ALL($3::text[]) \
                 GROUP BY host ORDER BY count(*) DESC, host",
                &[&feed, &host, &held],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// Puts `host`'s acts in `state` back in the queue, as never visited; how many.
    #[tracing::instrument(name = "db.local_act_requeue", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_requeue(&self, host: &str, state: &str) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "UPDATE local_act SET state = 'listed', fetched_at = NULL, http_status = NULL, \
                   refusal = NULL, failures = 0, pdf_checksum = NULL \
                 WHERE state = $2 AND split_part(url, '/', 3) = $1",
                &[&host, &state],
            )
            .await?)
    }

    /// Clears the visit date of the queued acts no visit failed, which no visit reached; how many.
    #[tracing::instrument(name = "db.local_act_unvisit", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_unvisit(&self) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "UPDATE local_act SET fetched_at = NULL \
                 WHERE state = 'listed' AND failures = 0 AND fetched_at IS NOT NULL",
                &[],
            )
            .await?)
    }

    /// Next acts to fetch on `host`, newest first; one visited in the last day waits.
    #[tracing::instrument(name = "db.local_act_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_queue(
        &self,
        host: &str,
        feed: Option<&str>,
        limit: i64,
    ) -> Result<Vec<LocalActQueued>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url FROM local_act \
                 WHERE state = 'listed' AND split_part(url, '/', 3) = $1 \
                   AND (fetched_at IS NULL OR fetched_at < now() - interval '1 day') \
                   AND ($2::text IS NULL OR feed = $2) \
                 ORDER BY act_date DESC NULLS LAST, id \
                 LIMIT $3",
                &[&host, &feed, &limit],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| LocalActQueued {
                id: r.get(0),
                url: r.get(1),
            })
            .collect())
    }

    /// The acts awaiting the OCR, newest first, through the BM25 index.
    #[tracing::instrument(name = "db.local_act_ocr_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_ocr_queue(&self, limit: i64) -> Result<Vec<LocalActScanned>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url, pdf_checksum, page_count, ocr_pages FROM local_act \
                 WHERE state @@@ pdb.term_set(ARRAY['ocr']) \
                 ORDER BY act_date DESC NULLS LAST, id DESC LIMIT $1",
                &[&limit],
            )
            .await?;
        rows.iter().map(scanned).collect()
    }

    /// The acts `ids` that hold a PDF, every page of each awaiting the OCR.
    #[tracing::instrument(name = "db.local_act_scanned", skip(self, ids), fields(db.system = "postgresql", ids = ids.len()))]
    pub async fn local_act_scanned(&self, ids: &[i64]) -> Result<Vec<LocalActScanned>> {
        let rows = self
            .conn
            .query(
                "SELECT id, url, pdf_checksum, page_count, \
                   ARRAY(SELECT generate_series(1, page_count)) FROM local_act \
                 WHERE id = ANY($1) AND state IN ('read', 'ocr') AND pdf_checksum IS NOT NULL",
                &[&ids],
            )
            .await?;
        rows.iter().map(scanned).collect()
    }

    #[tracing::instrument(name = "db.local_act_read", skip(self, r), fields(db.system = "postgresql", id = r.id))]
    pub async fn local_act_read(&self, r: &LocalActRead<'_>) -> Result<()> {
        self.conn
            .execute(
                "UPDATE local_act \
                 SET state = CASE WHEN cardinality($4::int[]) = 0 THEN 'read' ELSE 'ocr' END, \
                   pdf_checksum = $2, page_count = $3, ocr_pages = $4, body = $5, \
                   fetched_at = now(), http_status = 200, refusal = NULL \
                 WHERE id = $1",
                &[&r.id, &r.pdf_checksum, &r.page_count, &r.ocr_pages, &r.body],
            )
            .await?;
        Ok(())
    }

    /// `gone`, `not_pdf`, `oversized` or `unreadable`: out of the queue for good.
    #[tracing::instrument(name = "db.local_act_close", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_close(
        &self,
        id: i64,
        state: &str,
        http_status: i16,
        pdf_checksum: Option<i64>,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE local_act SET state = $2, http_status = $3, refusal = NULL, \
                   pdf_checksum = $4, fetched_at = now() \
                 WHERE id = $1",
                &[&id, &state, &http_status, &pdf_checksum],
            )
            .await?;
        Ok(())
    }

    /// A visit that brought no file: the act waits a day before the next one.
    #[tracing::instrument(name = "db.local_act_failed", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_failed(
        &self,
        id: i64,
        http_status: Option<i16>,
        refusal: Option<&str>,
    ) -> Result<()> {
        self.conn
            .execute(
                "UPDATE local_act SET failures = failures + 1, \
                   state = CASE WHEN failures + 1 >= $4::smallint THEN 'failed' ELSE state END, \
                   http_status = $2, refusal = $3, fetched_at = now() \
                 WHERE id = $1",
                &[&id, &http_status, &refusal, &MAX_FAILURES],
            )
            .await?;
        Ok(())
    }

    /// Acts per state.
    #[tracing::instrument(name = "db.local_act_counts", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_counts(&self) -> Result<Vec<(String, i64)>> {
        let rows = self
            .conn
            .query(
                "SELECT state, count(*) FROM local_act GROUP BY state ORDER BY state",
                &[],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The SIRENs of the authorities with an act no commune places, not yet looked up.
    #[tracing::instrument(name = "db.local_authority_unread", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_authority_unread(&self) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT DISTINCT a.siren FROM local_act a \
             WHERE a.siren ~ '^[0-9]{{9}}$' AND coalesce(a.insee, '') !~ {INSEE} \
               AND NOT EXISTS (SELECT 1 FROM local_authority l WHERE l.siren = a.siren) \
             ORDER BY a.siren"
        );
        let rows = self.conn.query(&sql, &[]).await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// `siren` looked up: its legal category and its départements, none when the lookup found
    /// no unit.
    #[tracing::instrument(name = "db.local_authority_write", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_authority_write(
        &self,
        siren: &str,
        legal_form: Option<&str>,
        depts: &[String],
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO local_authority (siren, legal_form, depts) VALUES ($1, $2, $3) \
                 ON CONFLICT (siren) DO UPDATE SET legal_form = EXCLUDED.legal_form, \
                   depts = EXCLUDED.depts, read_at = now()",
                &[&siren, &legal_form, &depts],
            )
            .await?;
        Ok(())
    }

    /// Writes the départements of the acts whose id is in `[from, to]` where they changed; how
    /// many.
    #[tracing::instrument(name = "db.local_act_place", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_place(&self, from: i64, to: i64) -> Result<u64> {
        let sql = format!(
            "UPDATE local_act a SET depts = z.depts \
             FROM (SELECT a.id, {} AS depts FROM local_act a \
                   LEFT JOIN local_authority l ON l.siren = a.siren AND cardinality(l.depts) > 0 \
                   WHERE a.id BETWEEN $1 AND $2) z \
             WHERE a.id = z.id AND a.depts IS DISTINCT FROM z.depts",
            placed("a.insee")
        );
        Ok(self.conn.execute(&sql, &[&from, &to]).await?)
    }

    /// Counts again the acts not gone per départements and nature; how many groups.
    #[tracing::instrument(name = "db.local_act_count_refresh", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_count_refresh(&self) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "WITH cleared AS (DELETE FROM local_act_count) \
                 INSERT INTO local_act_count (depts, nature, n) \
                 SELECT depts, nature, count(*) FROM local_act WHERE state <> 'gone' \
                 GROUP BY depts, nature",
                &[],
            )
            .await?)
    }

    /// The acts read, each with its date, for the sitemap.
    #[tracing::instrument(name = "db.local_act_sitemap", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_sitemap(&self) -> Result<Vec<(i64, Option<NaiveDate>)>> {
        let rows = self
            .conn
            .query(
                "SELECT id, act_date FROM local_act WHERE state = 'read'",
                &[],
            )
            .await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }
}

fn scanned(r: &tokio_postgres::Row) -> Result<LocalActScanned> {
    Ok(LocalActScanned {
        id: r.try_get(0)?,
        url: r.try_get(1)?,
        pdf_checksum: r.try_get(2)?,
        page_count: r.try_get(3)?,
        ocr_pages: r.try_get(4)?,
    })
}
