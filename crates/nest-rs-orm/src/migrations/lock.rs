//! The lock that lets one run at a time change a database.

use std::time::{Duration, Instant};

use nest_rs_core::__private::millis;
use nest_rs_database::__private::MIGRATION_LOCK;
use nest_rs_database::__private::target::ORM;

use super::run::Run;
use crate::ended::Ended;

const ASK_EVERY: Duration = Duration::from_millis(100);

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

impl Run {
    /// Hold the lock until the session ends.
    ///
    /// Asked for, never waited on in the server: a session waiting there holds a snapshot,
    /// and the other run's `CREATE INDEX CONCURRENTLY` would wait for it for ever.
    pub(crate) async fn lock(&mut self) -> Result<(), Ended> {
        let began = Instant::now();
        let mut said: Option<Instant> = None;
        loop {
            let asked =
                sqlx::query("SELECT pg_catalog.pg_try_advisory_lock($1)").bind(MIGRATION_LOCK);
            let taken: Vec<(bool,)> = self.ask(asked.persistent(false)).await?;
            if taken.contains(&(true,)) {
                return Ok(());
            }
            let waited = began.elapsed();
            let given_up = waited >= self.waits.lock;
            if given_up || said.is_none_or(|at| at.elapsed() >= self.waits.say) {
                said = Some(Instant::now());
                let waited_ms = millis(waited);
                let holder = sqlx::query(HOLDER).bind(MIGRATION_LOCK).persistent(false);
                let holder: Vec<(i32, Option<String>, Option<String>)> = self.ask(holder).await?;
                // None, once it let go meanwhile.
                let (pid, since, from) = match holder.into_iter().next() {
                    Some((pid, since, from)) => (Some(pid), since, from),
                    None => (None, None, None),
                };
                if given_up {
                    let ended =
                        Ended::failed("another run holds the migration lock: nothing was run");
                    return Err(ended
                        .with("waited_ms", waited_ms)
                        .with_some("pid", pid)
                        .with_some("since", since)
                        .with_some("from", from));
                }
                tracing::info!(
                    target: ORM,
                    waited_ms,
                    pid,
                    since,
                    from,
                    "another run holds the migration lock: waiting",
                );
            }
            let paused = self.session.pause(ASK_EVERY).await;
            paused.map_err(|halt| self.halted(&halt))?;
        }
    }
}
