//! [`PostgresEngine`] — Postgres, one connection at a time through sqlx's.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{BoxFuture, ready};
use futures_util::{FutureExt as _, TryStreamExt as _};
use nest_rs_config::{ClientTls, ConfigError};
use nest_rs_core::{AppIdentity, error_message};
use sqlx::postgres::{
    PgConnectOptions, PgConnection, PgDatabaseError, PgErrorPosition, PgSeverity, PgSslMode,
};
use sqlx::{
    AssertSqlSafe, ConnectOptions as _, Connection as _, Either, Error as SqlxError, Executor as _,
    Postgres, Row as _,
};

use crate::config::{DatabaseConfig, Pooler};
use crate::engine::{Answer, Catalog, Engine, Ran, Session};
use crate::engine_error::{At, EngineError, ErrorClass, Names};
use crate::engines::{postgres_catalog, postgres_value};
use crate::entity::{ColumnInfo, EntityInfo};
use crate::sql::operator;
use crate::statement::{Kind, Statement};
use crate::target::DATABASE;
use crate::url::Address;

/// The variables of libpq's that sqlx reads and leaves no way to unset.
const UNSETTABLE: [&str; 4] = ["PGHOSTADDR", "PGOPTIONS", "PGSSLCERT", "PGSSLKEY"];

/// How often the server looks, while a statement runs, whether its client is still
/// there: a caller giving up frees its place at once, and its backend this soon.
const GONE: Duration = Duration::from_secs(1);

/// What stands around a value a server quotes, whichever language it speaks.
const QUOTES: [char; 4] = ['"', '«', '„', '“'];

pub(crate) struct PostgresEngine;

impl Engine for PostgresEngine {
    fn system(&self) -> &'static str {
        "postgresql"
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "libpq's own names, which no prefix renames and no config may read"
    )]
    fn check(&self) -> Result<(), ConfigError> {
        match UNSETTABLE
            .iter()
            .find(|name| std::env::var_os(name).is_some())
        {
            Some(name) => Err(ConfigError::parse(
                *name,
                "would change the connection, which the database's URL alone describes: unset it",
            )),
            None => Ok(()),
        }
    }

    fn open<'a>(
        &'a self,
        address: &'a Address,
        config: &'a DatabaseConfig,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, EngineError>> {
        async {
            let connection = connected(options(address, config), config).await?;
            Ok(Box::new(PostgresSession {
                connection,
                persistent: config.pooler.is_none(),
            }) as Box<dyn Session>)
        }
        .boxed()
    }
}

/// Where a connection opens and who it signs in as, all of it read off `address`:
/// the caller names it.
///
/// sqlx starts from libpq's `PG*` variables, so each setting it reads there is set
/// again here or by the caller, the authority where there is a server to verify, or
/// refused by [`check`](Engine::check).
pub(crate) fn signed_in(address: &Address) -> PgConnectOptions {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one call: the server is verified, or the URL says `sslmode=disable`"
    )]
    let mut options = PgConnectOptions::new_without_pgpass()
        .host(&address.host)
        .port(address.port)
        .username(&address.user)
        .password(address.password.expose_secret())
        .database(&address.database)
        .ssl_mode(match address.tls {
            Some(_) => PgSslMode::VerifyFull,
            None => PgSslMode::Disable,
        })
        .disable_statement_logging();
    if let Some(tls) = &address.tls {
        options = match &tls.authority {
            Some(file) => options.ssl_root_cert(file),
            None => options.ssl_root_cert_from_pem(nest_rs_config::system_authorities().to_vec()),
        };
        if let Some((certificate, key)) = &tls.client {
            options = options.ssl_client_cert(certificate).ssl_client_key(key);
        }
    }
    options
}

/// What a connection of the pool opens with.
fn options(address: &Address, config: &DatabaseConfig) -> PgConnectOptions {
    let app = AppIdentity::current().map_or("nestrs", |app| &app.name);
    let options = signed_in(address).application_name(app);
    match config.pooler {
        None => options.options([
            ("statement_timeout", config.statement_timeout.as_millis()),
            ("client_connection_check_interval", GONE.as_millis()),
        ]),
        // It takes no setting, and gives each transaction another of the server's
        // connections, where nothing prepared before is.
        Some(Pooler::Transaction) => options.extra_float_digits(None).statement_cache_capacity(0),
    }
}

struct PostgresSession {
    connection: PgConnection,
    /// Whether a prepared statement is kept: behind a pooler, the next run may reach a
    /// connection that does not hold it.
    persistent: bool,
}

impl PostgresSession {
    /// What the server answers `statement`, read to its end.
    async fn answer(&mut self, statement: &Statement) -> Result<Answer, EngineError> {
        let text = AssertSqlSafe(statement.text.clone());
        let mut answer = Answer::default();
        let Some(bound) = &statement.bound else {
            let done = self.connection.execute(sqlx::raw_sql(text)).await;
            answer.rows = done.map_err(|met| refused(&met))?.rows_affected();
            return Ok(answer);
        };
        let arguments = postgres_value::arguments(&bound.values)?;
        let query = sqlx::query_with::<Postgres, _>(text, arguments).persistent(self.persistent);
        let refused = |met| held_alike(&met, bound.entity).unwrap_or_else(|| refused(&met));
        let mut answers = self.connection.fetch_many(query);
        // To its end, whatever a row holds: the connection is then the next caller's.
        while let Some(next) = answers.try_next().await.map_err(refused)? {
            match next {
                Either::Left(done) => answer.rows = done.rows_affected(),
                Either::Right(row) => {
                    if let Ok(values) = &mut answer.values
                        && let Err(met) = postgres_value::read(&row, bound, values)
                    {
                        answer.values = Err(met);
                    }
                }
            }
        }
        Ok(answer)
    }

    /// What the server answers `commit`, by the commands it completed: a session it ends, or a
    /// cancel, is held until the next line it logs, which it may write once the last is done.
    async fn committed(mut self: Box<Self>, commit: &Statement) -> Ran {
        let text = sqlx::raw_sql(AssertSqlSafe(commit.text.clone()));
        let (mut completed, mut answers) = (0, self.connection.fetch_many(text));
        let met = loop {
            match answers.try_next().await {
                Ok(Some(_)) => completed += 1,
                Ok(None) => break None,
                Err(met) => break Some(refused(&met)),
            }
        };
        drop(answers);
        match (completed, met) {
            (COMMANDS, None) => (Some(self), Ok(Answer::default())),
            (_, None) => {
                let said = "the server did not say that the commit was made";
                (
                    None,
                    Err(EngineError::met(ErrorClass::ConnectionLost, said)),
                )
            }
            (COMMANDS, Some(met)) => {
                tracing::warn!(
                    target: DATABASE,
                    error = %error_message(&met),
                    "connection closed as its commit was made",
                );
                (None, Ok(Answer::default()))
            }
            // Its savepoint is what was refused, and the transaction stands.
            (0, Some(met)) => (None, Err(met)),
            (_, Some(met)) => (Some(self), Err(met)),
        }
    }
}

/// How many commands [`Statement::commit`] sends, the `COMMIT` last.
const COMMANDS: usize = 2;

impl Session for PostgresSession {
    fn bound(&mut self) -> BoxFuture<'_, Result<Option<Duration>, EngineError>> {
        async {
            // In milliseconds, where `SHOW` picks a unit; `0` is off.
            let row = self
                .connection
                .fetch_one(sqlx::raw_sql(concat!(
                    "SELECT setting::pg_catalog.int8 FROM pg_catalog.pg_settings WHERE name",
                    operator!("="),
                    "'statement_timeout'"
                )))
                .await
                .map_err(|met| refused(&met))?;
            let millis: i64 = row.try_get(0).map_err(|met| refused(&met))?;
            let millis = u64::try_from(millis).unwrap_or_default();
            Ok((millis > 0).then(|| Duration::from_millis(millis)))
        }
        .boxed()
    }

    fn ask(&mut self) -> BoxFuture<'_, Result<(), EngineError>> {
        let asked = self.connection.ping();
        asked.map(|met| met.map_err(|met| refused(&met))).boxed()
    }

    fn run(mut self: Box<Self>, statement: Arc<Statement>) -> BoxFuture<'static, Ran> {
        async move {
            if statement.kind == Kind::Commit {
                return self.committed(&statement).await;
            }
            let answer = self.answer(&statement).await;
            (Some(self as Box<dyn Session>), answer)
        }
        .boxed()
    }

    fn catalog(
        &mut self,
        entities: &[&'static EntityInfo],
    ) -> BoxFuture<'_, Result<Catalog, EngineError>> {
        let (text, asked) = (postgres_catalog::text(entities), entities.len());
        let answers = self.connection.fetch(sqlx::raw_sql(AssertSqlSafe(text)));
        async move {
            let mut rows = Vec::new();
            let ended = answers.try_for_each(|row| {
                rows.push(row);
                ready(Ok(()))
            });
            let ended = ended.await.map_err(|met| refused(&met));
            postgres_catalog::read(&rows, ended, asked)
        }
        .boxed()
    }

    fn goodbye(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>> {
        let said = self.connection.close();
        said.map(|met| met.map_err(|met| refused(&met))).boxed()
    }
}

/// The oldest server there is `RETURNING old` on, which a write is judged by.
const OLDEST: u32 = 18;

/// The connection `options` open, to a server the framework runs on.
pub(crate) async fn connected(
    options: PgConnectOptions,
    config: &DatabaseConfig,
) -> Result<PgConnection, EngineError> {
    let connected = options.connect().await;
    let connection = connected.map_err(|met| refused_at_opening(&met, config))?;
    // `180006` is 18.6. A pooler says the one of the server behind it.
    let version = connection
        .server_version_num()
        .map(|version| version / 10_000);
    match version {
        Some(version) if version < OLDEST => Err(EngineError::met(
            ErrorClass::TooOld,
            format!("the server is PostgreSQL {version}, and {OLDEST} is the oldest it runs on"),
        )),
        _ => Ok(connection),
    }
}

/// What a connection met as it opened.
fn refused_at_opening(met: &SqlxError, config: &DatabaseConfig) -> EngineError {
    let server = match met {
        SqlxError::Tls(why) => return EngineError::met(ErrorClass::Tls, error_message(&**why)),
        SqlxError::Io(why) if ClientTls::negotiation_failed(why) => {
            return EngineError::met(ErrorClass::Tls, error_message(why));
        }
        // Its text may quote a line of the key.
        SqlxError::Configuration(_) => {
            return EngineError::met(
                ErrorClass::Tls,
                "a certificate or a key the URL names does not read as one",
            );
        }
        met => match server(met) {
            Some(server) => server,
            None => return unanswered(met, ErrorClass::Unreachable),
        },
    };
    let (code, words) = (server.code(), server.message());
    let class = match code {
        "28P01" | "28000" => ErrorClass::Credentials,
        "3D000" => ErrorClass::UnknownDatabase,
        "53300" => ErrorClass::TooManyConnections,
        // PgBouncer's, whose code says no more than a protocol violation.
        "08P01" if config.pooler.is_none() && words.contains("unsupported startup parameter") => {
            ErrorClass::Pooler
        }
        // Starting, stopping, out of something, or a pooler that cannot reach it.
        code if ["57P", "53", "08"]
            .iter()
            .any(|kind| code.starts_with(kind)) =>
        {
            ErrorClass::Unreachable
        }
        _ => ErrorClass::Refused,
    };
    // The server writes a value it was sent between quotes.
    let words = (!words.contains(QUOTES)).then(|| format!(": {words}"));
    EngineError::refused(class, code, &words.unwrap_or_default())
}

/// What an open connection met. The server's message, its detail and its hint quote
/// rows, so its code and the names it gives are all that is kept.
pub(crate) fn refused(met: &SqlxError) -> EngineError {
    let Some(server) = server(met) else {
        return unanswered(met, ErrorClass::ConnectionLost);
    };
    if server.severity() == PgSeverity::Panic {
        // The whole server goes down under it, so its code refuses nothing: a `COMMIT` that met one
        // may be made as the server comes back.
        let said = format!("the server went down on {}", server.code());
        return EngineError::met(ErrorClass::ConnectionLost, said);
    }
    let class = match (server.severity(), server.code()) {
        (PgSeverity::Fatal, _) => ErrorClass::ConnectionLost,
        (_, "25P02") => ErrorClass::TransactionAborted,
        (_, "55P03") => ErrorClass::Contended,
        (_, "40001" | "40P01") => ErrorClass::Conflict,
        (_, "57014") => ErrorClass::Cancelled,
        (_, UNIQUE_VIOLATION) => ErrorClass::UniqueViolation,
        // An upsert giving one key twice. A subquery answering several rows has the same code.
        (_, "21000") if server.routine() == Some("ExecOnConflictUpdate") => {
            ErrorClass::UniqueViolation
        }
        // The second is what `ON DELETE RESTRICT` raises.
        (_, "23503" | "23001") => ErrorClass::ForeignKeyViolation,
        // A null, a check, and the class of what no column holds.
        (_, "23502" | "23514") => ErrorClass::Rejected,
        (_, code) if code.starts_with("22") => ErrorClass::Rejected,
        _ => ErrorClass::Refused,
    };
    let said: Vec<String> = [
        ("constraint", server.constraint()),
        ("table", server.table()),
        ("column", server.column()),
    ]
    .into_iter()
    .filter_map(|(what, name)| Some(format!("{what} {:?}", name?)))
    .collect();
    let said = (!said.is_empty()).then(|| format!(" on {}", said.join(", ")));
    let refused = EngineError::refused(class, server.code(), &said.unwrap_or_default());
    let refused = refused.naming(named(server));
    match (server.code(), server.position()) {
        // Another type, one of the same kind, no such type, no such schema.
        ("42804" | "42846" | "42704" | "3F000", Some(PgErrorPosition::Original(at))) => {
            refused.pointing(At::Text(at))
        }
        ("42P01", Some(PgErrorPosition::Original(at))) => refused.pointing(At::Table(at)),
        _ => refused,
    }
}

const UNIQUE_VIOLATION: &str = "23505";

fn named(server: &PgDatabaseError) -> Names {
    Names {
        constraint: server.constraint().map(Into::into),
        table: server.table().map(Into::into),
        column: server.column().map(Into::into),
    }
}

/// That another row of `entity` holds the same values of a unique key, by the fields they are
/// in: the server's detail names their columns, `Key (org_id, slug)=(…)`, then quotes the
/// values, which are left unread. A partition names a table of its own, and an index over an
/// expression no column: the server's names are then said.
fn held_alike(met: &SqlxError, entity: &EntityInfo) -> Option<EngineError> {
    let server = server(met)?;
    let table = entity.table.to_string();
    let own = table.rsplit('.').next() == server.table();
    if server.code() != UNIQUE_VIOLATION || !own {
        return None;
    }
    let (_, key) = server.detail()?.split_once('(')?;
    let (names, _) = key.split_once(")=(")?;
    let field = |name: &str| {
        let name = name.trim_matches('"');
        let held = |column: &ColumnInfo| column.name.to_string() == name;
        entity.columns.iter().position(held)
    };
    let places: Option<Vec<usize>> = names.split(", ").map(field).collect();
    let fields = places?
        .into_iter()
        .map(|place| format!("`{}`", entity.field(place)));
    let said = format!(
        ": another row holds the same {}",
        fields.collect::<Vec<_>>().join(" and ")
    );
    let refused = EngineError::refused(ErrorClass::UniqueViolation, UNIQUE_VIOLATION, &said);
    Some(refused.naming(named(server)))
}

fn server(met: &SqlxError) -> Option<&PgDatabaseError> {
    met.as_database_error()?.try_downcast_ref()
}

/// What was met short of the server's answer.
fn unanswered(met: &SqlxError, class: ErrorClass) -> EngineError {
    match met {
        SqlxError::Io(why) => EngineError::met(class, error_message(why)),
        // Its text may quote what was read.
        _ => EngineError::met(class, "the database's answer does not follow its protocol"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::DatabasePool;

    fn config(pooler: Option<Pooler>) -> DatabaseConfig {
        DatabaseConfig {
            url: "postgres://app@db/app".into(),
            pooler,
            ..DatabaseConfig::default()
        }
    }

    /// All a connection opens with: sqlx gives no other way to read some of it.
    fn printed(config: &DatabaseConfig) -> String {
        let address = config.url.address().expect("a URL");
        format!("{:?}", options(&address, config))
    }

    #[test]
    fn behind_a_pooler_no_prepared_statement_is_kept() {
        let printed = printed(&config(Some(Pooler::Transaction)));
        assert!(printed.contains("statement_cache_capacity: 0,"));
    }

    /// Read off the options whole: a setting sqlx takes from a variable of libpq's that
    /// is not set again would differ. One that cannot be set again opens no pool.
    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn none_of_libpqs_variables_counts() {
        figment::Jail::expect_with(|jail| {
            jail.clear_env();
            let config = config(None);
            let unset = printed(&config);
            for (name, value) in [
                ("PGHOST", "elsewhere"),
                ("PGPORT", "6432"),
                ("PGUSER", "other"),
                ("PGPASSWORD", "s3cr3t"),
                ("PGDATABASE", "other"),
                ("PGAPPNAME", "other"),
                ("PGSSLMODE", "disable"),
                ("PGSSLROOTCERT", "/other.pem"),
            ] {
                jail.set_env(name, value);
            }
            assert!(printed(&config) == unset, "one of them counts");
            for name in ["PGHOSTADDR", "PGOPTIONS", "PGSSLCERT", "PGSSLKEY"] {
                jail.clear_env();
                jail.set_env(name, "marked");
                let refused = DatabasePool::new(&config).expect_err(name).to_string();
                assert!(refused.contains(name), "{refused}");
                assert!(!refused.contains("marked"), "{refused}");
            }
            Ok(())
        });
    }
}
