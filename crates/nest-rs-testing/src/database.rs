//! A throwaway Postgres database fixture for e2e tests (the `orm` feature),
//! on its own or as the database a test app boots on.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use nest_rs_core::AppBuilder;
use nest_rs_seaorm::{RepoError, SeaOrmConfig};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
};
use sea_orm_migration::MigratorTrait;

use crate::TestAppBuilder;
use crate::env::load_project_env;

/// The database a test app creates at its boot.
pub(crate) type DatabaseFixture =
    fn() -> Pin<Box<dyn Future<Output = Result<EphemeralDatabase>> + Send>>;

impl TestAppBuilder {
    /// Boot on a database of the test's own: created on the server
    /// `<PREFIX>_SEAORM__URL` names, migrated by `M`, its connection seeded as
    /// the app's pool — so `SeaOrmModule` opens none — and dropped once the app
    /// is, closed or dropped. What [`EphemeralDatabase`] does, held by the app.
    ///
    /// ```no_run
    /// # use nest_rs_core::module;
    /// # use nest_rs_testing::TestApp;
    /// # use sea_orm_migration::{MigrationTrait, MigratorTrait};
    /// # struct Migrator;
    /// # impl MigratorTrait for Migrator {
    /// #     fn migrations() -> Vec<Box<dyn MigrationTrait>> { Vec::new() }
    /// # }
    /// # #[module]
    /// # struct BlogModule;
    /// # #[nest_rs_core::main]
    /// # async fn main() -> anyhow::Result<()> {
    /// let app = TestApp::builder()
    ///     .module::<BlogModule>()
    ///     .ephemeral_database::<Migrator>()
    ///     .build()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn ephemeral_database<M: MigratorTrait + 'static>(mut self) -> Self {
        self.database = Some(|| Box::pin(EphemeralDatabase::create::<M>()));
        self
    }
}

/// `inner` with the database `fixture` creates seeded as its pool, and that
/// database, for the app to keep.
pub(crate) async fn seeded(
    inner: AppBuilder,
    fixture: Option<DatabaseFixture>,
) -> Result<(AppBuilder, Option<EphemeralDatabase>)> {
    let Some(create) = fixture else {
        return Ok((inner, None));
    };
    let database = create().await?;
    Ok((inner.provide_arc(database.connection()), Some(database)))
}

/// Fresh Postgres database created for one e2e run, migrated, then **dropped
/// when this guard drops** — for a test that boots no app: an app boots on one
/// it holds with [`TestAppBuilder::ephemeral_database`].
///
/// Every connection it opens is the app's pool's
/// ([`SeaOrmConfig::connect_options`]): TLS verified, or off by `sslmode=disable`
/// in the URL or libpq's `PGSSLMODE=disable` beside a URL naming no mode, and a
/// mode asking for TLS without verification refused.
///
/// The next [`create`](Self::create) on the server drops what a killed run left
/// there once it is five minutes old, and never a database whose guard lives.
pub struct EphemeralDatabase {
    admin_url: String,
    name: String,
    url: String,
    connection: Arc<DatabaseConnection>,
    /// The session holding `name`, which ends with the process at the latest.
    _held: DatabaseConnection,
}

impl EphemeralDatabase {
    /// Create and migrate a fresh database, taking the admin URL from
    /// `<PREFIX>_SEAORM__URL`; errors if it is unset.
    pub async fn create<M: MigratorTrait>() -> Result<Self> {
        load_project_env();
        // Through the reader, so `<PREFIX>_SEAORM__URL_FILE` answers too.
        let key = nest_rs_seaorm::SeaOrmConfig::URL.key();
        let env = nest_rs_config::ConfigService::for_namespace("seaorm");
        let admin_url = env.get(key)?.ok_or_else(|| {
            anyhow!(
                "{} is unset in the environment and the `.env` cascade — point it at a \
                 reachable Postgres for e2e",
                env.spellings(key),
            )
        })?;
        Self::create_with::<M>(&admin_url).await
    }

    /// Create and migrate a fresh database against an explicit admin URL. What
    /// the server refuses, a migration's statement included, is a [`RepoError`]:
    /// said by its SQLSTATE, never by the value its message quotes.
    pub async fn create_with<M: MigratorTrait>(admin_url: &str) -> Result<Self> {
        let mut session = options(admin_url)?;
        // One connection, never closed while idle: the lock is its session's.
        session
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None);
        let admin = Database::connect(session).await.map_err(RepoError::from)?;
        let name = unique_name();

        // Concurrent CREATEs fail with "source database template1 is being
        // accessed by other users".
        {
            let _guard = CREATE_LOCK.lock().await;
            reap_stale(&admin).await;
            let key = key(&format!("'{name}'::text"));
            admin
                .execute_unprepared(&format!("SELECT pg_advisory_lock({key})"))
                .await
                .map_err(RepoError::from)?;
            admin
                .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
                .await
                .map_err(RepoError::from)?;
        }

        let url = crate::url_on(admin_url, &name);
        let mut options = options(&url)?;
        options.statement_timeout(nest_rs_seaorm::__private::DEFAULT_STATEMENT_TIMEOUT);
        let connection = Database::connect(options).await.map_err(RepoError::from)?;
        M::up(&connection, None).await.map_err(RepoError::from)?;

        Ok(Self {
            admin_url: admin_url.to_owned(),
            name,
            url,
            connection: Arc::new(connection),
            _held: admin,
        })
    }

    /// The live connection to the ephemeral database, to migrate or seed it.
    pub fn connection(&self) -> Arc<DatabaseConnection> {
        self.connection.clone()
    }

    /// The full connection URL of the ephemeral database.
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for EphemeralDatabase {
    fn drop(&mut self) {
        // A dedicated runtime on its own thread, so teardown works whatever the
        // test runtime's flavour.
        let admin_url = std::mem::take(&mut self.admin_url);
        let name = std::mem::take(&mut self.name);
        #[expect(
            clippy::let_underscore_must_use,
            reason = "teardown is best-effort: the next create's reaper drops what a failed one leaves"
        )]
        let _ = std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                if let Ok(options) = options(&admin_url)
                    && let Ok(admin) = Database::connect(options).await
                {
                    let _ = admin
                        .execute_unprepared(&format!(
                            "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
                        ))
                        .await;
                }
            });
        })
        .join();
    }
}

static CREATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Past this a [`PREFIX`]`*` database no session holds is an orphan.
const STALE_AFTER_NANOS: u128 = 5 * 60 * 1_000_000_000;

/// The namespace every ephemeral database is created under, and the one the
/// reaper sweeps, reading the creation time after it.
const PREFIX: &str = "nest_rs_e2e";

/// The key of the lock a database named `name`, an SQL `text`, is held by.
fn key(name: &str) -> String {
    format!("hashtextextended({name}, 0::bigint)")
}

/// Drop every ephemeral database past its age that no session holds: `pg_locks`
/// shows every session's locks, whatever database of the server it is on.
///
/// `LIKE` takes a `text`: a `name LIKE name` another role left in the admin's
/// database would be nearer, and a `true` from it takes in every other database.
async fn reap_stale(admin: &DatabaseConnection) {
    let stmt = Statement::from_string(
        DbBackend::Postgres,
        format!(
            "SELECT datname FROM pg_database WHERE datname::text LIKE '{PREFIX}\\_%' \
             AND NOT EXISTS (SELECT FROM pg_locks WHERE locktype = 'advisory' \
             AND ((classid::bigint << 32) | objid::bigint) = {})",
            key("datname::text"),
        ),
    );
    let Ok(rows) = admin.query_all_raw(stmt).await else {
        return;
    };
    let now = now_nanos();
    for row in rows {
        let Ok(name) = row.try_get::<String>("", "datname") else {
            continue;
        };
        let stale = match created_nanos(&name) {
            Some(created) => now.saturating_sub(created) > STALE_AFTER_NANOS,
            None => true,
        };
        if stale {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the reaper is best-effort: an orphan it cannot drop is retried by the next run"
            )]
            let _ = admin
                .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
                .await;
        }
    }
}

/// The `<nanos>` of a [`unique_name`].
fn created_nanos(name: &str) -> Option<u128> {
    name.strip_prefix(PREFIX)?
        .split('_')
        .nth(2)?
        .parse::<u128>()
        .ok()
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or_default(|d| d.as_nanos())
}

fn unique_name() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{PREFIX}_{}_{}_{}", std::process::id(), now_nanos(), seq)
}

/// `url`'s connect options, as the app's pool opens its connections.
fn options(url: &str) -> Result<ConnectOptions> {
    Ok(SeaOrmConfig {
        url: url.into(),
        ..SeaOrmConfig::default()
    }
    .connect_options()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_round_trips_through_the_reaper() {
        let name = unique_name();
        assert!(name.starts_with(PREFIX));
        assert!(created_nanos(&name).is_some_and(|n| n > 0));
        assert_eq!(created_nanos("nest_rs_e2e_nope"), None);
    }
}
