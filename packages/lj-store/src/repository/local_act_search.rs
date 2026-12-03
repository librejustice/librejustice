//! `local_act` as the journal search and the notice read it.

use chrono::NaiveDate;
use tokio_postgres::types::ToSql;

use super::DecisionRepository;
use crate::error::Result;

/// An act as a journal search lists it.
#[derive(Debug)]
pub struct LocalActHitRow {
    pub id: i64,
    pub url: Option<String>,
    pub authority: String,
    pub depts: Vec<String>,
    pub nature: Option<String>,
    pub number: Option<String>,
    pub act_date: Option<NaiveDate>,
    pub subject: Option<String>,
    /// The passage of the body the question matched.
    pub excerpt: Option<String>,
}

/// An act read whole.
pub struct LocalActNotice {
    pub id: i64,
    pub url: Option<String>,
    pub authority: String,
    pub nature: Option<String>,
    pub number: Option<String>,
    pub act_date: Option<NaiveDate>,
    pub subject: Option<String>,
    pub body: Option<String>,
}

/// The acts a journal search reads, none whose file is gone.
pub struct LocalActFilter<'a> {
    /// Every word in the subject or the body.
    pub text: Option<&'a str>,
    /// The départements read, every one when empty.
    pub depts: &'a [String],
    /// The natures read, every one when empty.
    pub natures: &'a [String],
    /// The earliest act date kept, inclusive.
    pub date_from: Option<NaiveDate>,
    /// The latest act date kept, inclusive.
    pub date_to: Option<NaiveDate>,
}

impl LocalActFilter<'_> {
    /// Neither words nor dates: `local_act_count` holds the answer.
    fn counted(&self) -> bool {
        self.text.is_none() && self.date_from.is_none() && self.date_to.is_none()
    }

    /// The predicate over `a`, through its BM25 index, its parameters pushed onto `params`
    /// numbered after those already there.
    fn predicate<'p>(&'p self, params: &mut Vec<&'p (dyn ToSql + Sync)>) -> String {
        let mut predicate = String::from("a.state <> 'gone'");
        let push = |params: &mut Vec<&'p (dyn ToSql + Sync)>, p: &'p (dyn ToSql + Sync)| {
            params.push(p);
            params.len()
        };
        match &self.text {
            Some(q) => {
                let n = push(params, q);
                predicate.push_str(&format!(
                    " AND a.id @@@ paradedb.boolean(should => ARRAY[
                         paradedb.match('subject', ${n}, conjunction_mode => true),
                         paradedb.match('body', ${n}, conjunction_mode => true)])"
                ));
            }
            None => predicate.push_str(" AND a.id @@@ paradedb.all()"),
        }
        if !self.depts.is_empty() {
            let n = push(params, &self.depts);
            predicate.push_str(&format!(" AND a.depts @@@ pdb.term_set(${n})"));
        }
        if !self.natures.is_empty() {
            let n = push(params, &self.natures);
            predicate.push_str(&format!(" AND a.nature = ANY(${n})"));
        }
        if let Some(from) = &self.date_from {
            let n = push(params, from);
            predicate.push_str(&format!(" AND a.act_date >= ${n}"));
        }
        if let Some(to) = &self.date_to {
            let n = push(params, to);
            predicate.push_str(&format!(" AND a.act_date <= ${n}"));
        }
        predicate
    }

    fn every_dept(&self) -> Self {
        LocalActFilter {
            depts: &[],
            ..*self
        }
    }

    fn every_nature(&self) -> Self {
        LocalActFilter {
            natures: &[],
            ..*self
        }
    }
}

/// The départements and natures filter of `local_act_count`, over `$1` and `$2`.
const COUNTED: &str = "(cardinality($1::text[]) = 0 OR depts && $1) \
     AND (cardinality($2::text[]) = 0 OR nature = ANY($2))";

impl DecisionRepository<'_> {
    /// A page of the acts a journal search reads, newest first.
    #[tracing::instrument(name = "db.local_act_search", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn local_act_search(
        &self,
        f: &LocalActFilter<'_>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LocalActHitRow>> {
        let excerpt = match f.text {
            Some(_) => {
                "paradedb.snippet(a.body, start_tag => '', end_tag => '', max_num_chars => 300)"
            }
            None => "NULL::text",
        };
        let mut params: Vec<&(dyn ToSql + Sync)> = vec![&limit, &offset];
        let sql = format!(
            "SELECT a.id, a.url, a.authority, a.depts, a.nature, a.number, a.act_date, a.subject, {excerpt}
             FROM local_act a
             WHERE {}
             ORDER BY a.act_date DESC NULLS LAST, a.id DESC
             LIMIT $1 OFFSET $2",
            f.predicate(&mut params)
        );
        Ok(self
            .conn
            .query(&sql, &params)
            .await?
            .iter()
            .map(|r| LocalActHitRow {
                id: r.get(0),
                url: r.get(1),
                authority: r.get(2),
                depts: r.get(3),
                nature: r.get(4),
                number: r.get(5),
                act_date: r.get(6),
                subject: r.get(7),
                excerpt: r.get(8),
            })
            .collect())
    }

    /// How many acts the search reads.
    #[tracing::instrument(name = "db.local_act_total", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn local_act_total(&self, f: &LocalActFilter<'_>) -> Result<i64> {
        if f.counted() {
            let sql =
                format!("SELECT coalesce(sum(n), 0)::bigint FROM local_act_count WHERE {COUNTED}");
            return Ok(self
                .conn
                .query_one(&sql, &[&f.depts, &f.natures])
                .await?
                .get(0));
        }
        let mut params = Vec::new();
        let sql = format!(
            "SELECT count(*) FROM local_act a WHERE {}",
            f.predicate(&mut params)
        );
        Ok(self.conn.query_one(&sql, &params).await?.get(0))
    }

    /// The acts the search reads per département, whatever départements it chose; an act of a
    /// région counts in each of its départements.
    #[tracing::instrument(name = "db.local_act_depts", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn local_act_depts(&self, f: &LocalActFilter<'_>) -> Result<Vec<(String, i64)>> {
        let f = f.every_dept();
        if f.counted() {
            let sql = format!(
                "SELECT d, sum(n)::bigint FROM local_act_count, unnest(depts) d WHERE {COUNTED} GROUP BY d"
            );
            return self.pairs(&sql, &[&f.depts, &f.natures]).await;
        }
        let mut params = Vec::new();
        let sql = format!(
            "SELECT d, count(*) FROM local_act a, unnest(a.depts) d WHERE {} GROUP BY d",
            f.predicate(&mut params)
        );
        self.pairs(&sql, &params).await
    }

    /// The acts the search reads per nature, whatever natures it chose.
    #[tracing::instrument(name = "db.local_act_natures", skip(self, f), fields(db.system = "postgresql"))]
    pub async fn local_act_natures(&self, f: &LocalActFilter<'_>) -> Result<Vec<(String, i64)>> {
        let f = f.every_nature();
        if f.counted() {
            let sql = format!(
                "SELECT nature, sum(n)::bigint FROM local_act_count \
                 WHERE nature IS NOT NULL AND {COUNTED} GROUP BY nature"
            );
            return self.pairs(&sql, &[&f.depts, &f.natures]).await;
        }
        let mut params = Vec::new();
        let sql = format!(
            "SELECT a.nature, count(*) FROM local_act a \
             WHERE a.nature IS NOT NULL AND {} GROUP BY a.nature",
            f.predicate(&mut params)
        );
        self.pairs(&sql, &params).await
    }

    async fn pairs(&self, sql: &str, params: &[&(dyn ToSql + Sync)]) -> Result<Vec<(String, i64)>> {
        let rows = self.conn.query(sql, params).await?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// The act `id`, none whose file is gone.
    #[tracing::instrument(name = "db.local_act_notice", skip(self), fields(db.system = "postgresql"))]
    pub async fn local_act_notice(&self, id: i64) -> Result<Option<LocalActNotice>> {
        let row = self
            .conn
            .query_opt(
                "SELECT id, url, authority, nature, number, act_date, subject, body FROM local_act \
                 WHERE id = $1 AND state <> 'gone'",
                &[&id],
            )
            .await?;
        Ok(row.map(|r| LocalActNotice {
            id: r.get(0),
            url: r.get(1),
            authority: r.get(2),
            nature: r.get(3),
            number: r.get(4),
            act_date: r.get(5),
            subject: r.get(6),
            body: r.get(7),
        }))
    }
}
