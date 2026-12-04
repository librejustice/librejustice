//! Health of the Postgres engine itself, read from SQL, for an end-of-chain check
//! that has no host journal.

use super::DecisionRepository;
use crate::error::Result;
use chrono::{DateTime, Utc};

impl DecisionRepository<'_> {
    /// When the cluster crash-recovered since it started, if it did: a `stats_reset`
    /// later than the postmaster start, since Postgres discards its statistics on a
    /// crash and `pg_postmaster_start_time` stays put when the postmaster survives.
    pub async fn derniere_recovery_a_chaud(&self) -> Result<Option<DateTime<Utc>>> {
        let row = self
            .conn
            .query_one(
                "SELECT CASE
                          WHEN c.stats_reset
                               > pg_postmaster_start_time() + interval '1 minute'
                          THEN c.stats_reset
                        END
                   FROM pg_stat_checkpointer c",
                &[],
            )
            .await?;
        Ok(row.get(0))
    }
}
