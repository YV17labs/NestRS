//! The app's pool as the database conventions read a connection pool — its
//! connections by state, its bounds and the callers it timed out — observed
//! through `nest_rs_core::connection_pool`.
//!
//! sqlx tells no waiter's count and no acquire's duration, so the pool reports
//! neither `pending_requests` nor `wait_time`, `create_time` or `use_time`
//! (`.claude/upstream/sqlx.md`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nest_rs_core::connection_pool::{self, ConnectionPool, PoolConnections};
use sea_orm::sqlx::PgPool;
use sea_orm::{ConnAcquireErr, DatabaseConnection, DatabaseConnectionType, DbErr};

/// The callers refused once the pool's whole acquire timeout passed; one its own
/// deadline cut short of it is not counted. `Repo` holds one pool per binary, so
/// the process's count is its pool's.
static ACQUIRE_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

/// One pool, named as the conventions name a pool that has none of its own.
pub(crate) struct SeaOrmPool {
    pool: PgPool,
    name: String,
}

impl SeaOrmPool {
    /// `db`'s pool, observed for as long as the handle returned lives; `None`
    /// for a connection holding no Postgres pool.
    pub(crate) fn observed(db: &DatabaseConnection) -> Option<Arc<Self>> {
        let DatabaseConnectionType::SqlxPostgresPoolConnection(_) = db.inner else {
            return None;
        };
        let pool = db.get_postgres_connection_pool().clone();
        let options = pool.connect_options();
        let server = format!("{}:{}", options.get_host(), options.get_port());
        let name = match options.get_database() {
            Some(database) => format!("{server}/{database}"),
            None => server,
        };
        let observed = Arc::new(Self { pool, name });
        connection_pool::observe(&observed);
        Some(observed)
    }
}

/// Count `err` where it is a caller the pool's acquire timeout refused.
pub(crate) fn count_timeout(err: &DbErr) {
    if is_acquire_timeout(err) {
        ACQUIRE_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Whether `err` is a caller the pool's acquire timeout refused: no statement
/// left.
pub(crate) fn is_acquire_timeout(err: &DbErr) -> bool {
    matches!(err, DbErr::ConnectionAcquire(ConnAcquireErr::Timeout))
}

/// A connection `pool` lends a caller acquiring from sqlx itself, which sea-orm's
/// acquire, counted by [`count_timeout`], never sees: a wait the pool's acquire
/// timeout ended is counted here and nowhere else, so such a caller holds no
/// count of its own.
#[cfg(feature = "schedule")]
pub(crate) async fn acquire(
    pool: &PgPool,
) -> Result<sea_orm::sqlx::pool::PoolConnection<sea_orm::sqlx::Postgres>, sea_orm::sqlx::Error> {
    let lent = pool.acquire().await;
    if matches!(lent, Err(sea_orm::sqlx::Error::PoolTimedOut)) {
        ACQUIRE_TIMEOUTS.fetch_add(1, Ordering::Relaxed);
    }
    lent
}

impl ConnectionPool for SeaOrmPool {
    fn name(&self) -> &str {
        &self.name
    }

    fn connections(&self) -> Option<PoolConnections> {
        if self.pool.is_closed() {
            return None;
        }
        let open = u64::from(self.pool.size());
        let idle = u64::try_from(self.pool.num_idle())
            .unwrap_or(u64::MAX)
            .min(open);
        let options = self.pool.options();
        Some(PoolConnections::new(
            idle,
            open.saturating_sub(idle),
            u64::from(options.get_max_connections()),
            u64::from(options.get_min_connections()),
        ))
    }

    fn timeouts(&self) -> u64 {
        ACQUIRE_TIMEOUTS.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_giving_up_on_a_connection_is_counted_and_nothing_else_is() {
        let before = ACQUIRE_TIMEOUTS.load(Ordering::Relaxed);
        count_timeout(&DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed));
        count_timeout(&DbErr::RecordNotFound("posts".to_owned()));
        assert_eq!(ACQUIRE_TIMEOUTS.load(Ordering::Relaxed), before);

        count_timeout(&DbErr::ConnectionAcquire(ConnAcquireErr::Timeout));
        assert_eq!(ACQUIRE_TIMEOUTS.load(Ordering::Relaxed), before + 1);
    }

    /// A caller acquiring from sqlx itself is counted once where the pool's
    /// timeout ended its wait, and is handed sqlx's own answer.
    #[cfg(feature = "schedule")]
    #[tokio::test(start_paused = true)]
    async fn an_acquire_the_pools_timeout_ended_is_counted_once_and_answers_as_sqlx_does() {
        let mut options = sea_orm::ConnectOptions::new("postgres://nestrs@127.0.0.1:1/nowhere");
        options
            .connect_lazy(true)
            .acquire_timeout(std::time::Duration::from_millis(50));
        let db = sea_orm::Database::connect(options)
            .await
            .expect("a lazy pool dials nothing");
        let before = ACQUIRE_TIMEOUTS.load(Ordering::Relaxed);
        let lent = acquire(db.get_postgres_connection_pool()).await;
        assert!(
            matches!(lent, Err(sea_orm::sqlx::Error::PoolTimedOut)),
            "{:?}",
            lent.as_ref().err()
        );
        assert_eq!(ACQUIRE_TIMEOUTS.load(Ordering::Relaxed), before + 1);
    }
}
