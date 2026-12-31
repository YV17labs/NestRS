//! [`RunLock`] — what lets one run at a time change a database, or fill it.

use std::time::{Duration, Instant};

use nest_rs_core::__private::millis;
use nest_rs_database::__private::MIGRATION_LOCK;
use nest_rs_database::__private::target::ORM;

use super::run::Waits;
use super::session::{Halt, Session};
use crate::ended::Ended;

/// What one run holds of a database until its session ends, and what the lines of another call it.
pub(crate) struct RunLock {
    number: i64,
    waiting: &'static str,
    held: &'static str,
}

/// A migration's. An app that boots looks for it.
pub(crate) const MIGRATING: RunLock = RunLock {
    number: MIGRATION_LOCK,
    waiting: "another run holds the migration lock: waiting",
    held: "another run holds the migration lock: nothing was run",
};

/// A seeder's, `nestseed` in ASCII: under a migration's, an app that boots meanwhile would read that
/// one runs.
#[cfg(feature = "seed")]
pub(crate) const SEEDING: RunLock = RunLock {
    number: 0x6e65_7374_7365_6564,
    waiting: "another run holds the seed lock: waiting",
    held: "another run holds the seed lock: nothing was run",
};

pub(crate) const ASK_EVERY: Duration = Duration::from_millis(100);

/// Who holds it, where the server shows it to this role.
const HOLDER: &str = "\
SELECT a.pid, pg_catalog.to_char(a.backend_start AT TIME ZONE 'UTC', 'HH24:MI:SS \"UTC\"'),
       pg_catalog.host(a.client_addr)
FROM pg_catalog.pg_locks l
JOIN pg_catalog.pg_stat_activity a ON a.pid OPERATOR(pg_catalog.=) l.pid
WHERE l.locktype OPERATOR(pg_catalog.=) 'advisory' AND l.granted
  AND l.objsubid OPERATOR(pg_catalog.=) 1
  AND (l.classid::pg_catalog.int8 OPERATOR(pg_catalog.<<) 32
       OPERATOR(pg_catalog.|) l.objid::pg_catalog.int8) OPERATOR(pg_catalog.=) $1
  AND l.database OPERATOR(pg_catalog.=) (
      SELECT oid FROM pg_catalog.pg_database
      WHERE datname OPERATOR(pg_catalog.=) pg_catalog.current_database())";

impl Session {
    /// Hold `lock` until the session ends, or answer who does once that was waited for.
    ///
    /// Asked for, never waited on in the server: a session waiting there holds a snapshot,
    /// and the other run's `CREATE INDEX CONCURRENTLY` would wait for it for ever.
    pub(crate) async fn lock(
        &mut self,
        lock: &RunLock,
        waits: &Waits,
    ) -> Result<Result<(), Ended>, Halt> {
        let began = Instant::now();
        let mut said: Option<Instant> = None;
        loop {
            let asked = sqlx::query("SELECT pg_catalog.pg_try_advisory_lock($1)").bind(lock.number);
            let taken: Vec<(bool,)> = self.ask(asked.persistent(false)).await?;
            if taken.contains(&(true,)) {
                return Ok(Ok(()));
            }
            let waited = began.elapsed();
            let given_up = waited >= waits.lock;
            if given_up || said.is_none_or(|at| at.elapsed() >= waits.say) {
                said = Some(Instant::now());
                let waited_ms = millis(waited);
                let holder = sqlx::query(HOLDER).bind(lock.number).persistent(false);
                let holder: Vec<(i32, Option<String>, Option<String>)> = self.ask(holder).await?;
                // None, once it let go meanwhile.
                let (pid, since, from) = match holder.into_iter().next() {
                    Some((pid, since, from)) => (Some(pid), since, from),
                    None => (None, None, None),
                };
                if given_up {
                    return Ok(Err(Ended::failed(lock.held)
                        .with("waited_ms", waited_ms)
                        .with_some("pid", pid)
                        .with_some("since", since)
                        .with_some("from", from)));
                }
                tracing::info!(
                    target: ORM,
                    waited_ms,
                    pid,
                    since,
                    from,
                    "{}",
                    lock.waiting,
                );
            }
            self.pause(ASK_EVERY).await?;
        }
    }
}
