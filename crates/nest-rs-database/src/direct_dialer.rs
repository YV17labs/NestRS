//! [`DirectDialer`] — a session of a command's own, opened straight on the
//! server and outside the pool.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::Context as _;
use nest_rs_config::{ConfigError, Namespaced as _};
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _, Row as _};

use crate::config::DatabaseConfig;
use crate::connection::answered;
use crate::dialer::{Dialer, retried};
use crate::engine_error::{EngineError, ErrorClass};
use crate::engines::{connected, refused, signed_in};
use crate::sql::operator;
use crate::target::DATABASE;
use crate::url::Address;

/// What a session starts with, so `RESET ALL` gives it back. The server looks every
/// second whether its client is still there, in the middle of a statement too: no
/// handler answers a SIGKILL or a node lost. No timeout ends what it runs, whatever
/// the role or the database sets.
const SETTINGS: [(&str, &str); 9] = [
    ("client_connection_check_interval", "1000"),
    ("tcp_keepalives_idle", "5"),
    ("tcp_keepalives_interval", "2"),
    ("tcp_keepalives_count", "3"),
    ("statement_timeout", "0"),
    ("lock_timeout", "0"),
    ("idle_in_transaction_session_timeout", "0"),
    ("idle_session_timeout", "0"),
    ("transaction_timeout", "0"),
];

/// When the server began, alike whatever a session's time zone: what tells it from another at
/// the same address.
const SERVER: &str = "extract(epoch FROM pg_catalog.pg_postmaster_start_time())::pg_catalog.text";

const SAME: &str = operator!("=");

/// A session, as the server that holds it knows it.
#[derive(Debug)]
pub struct SessionId {
    pid: i32,
    /// After a failover, `pid` is another's.
    server: String,
}

/// Opens the session a command holds for itself, as whom and where the pool's own
/// connections open: the same URL, TLS and refusals.
pub struct DirectDialer {
    dialer: Dialer,
    /// What the server shows the session as.
    name: &'static str,
}

impl DirectDialer {
    /// For the command `name`; it dials nothing. A pooler, which lends no session, is
    /// refused.
    pub fn new(config: &DatabaseConfig, name: &'static str) -> Result<Self, ConfigError> {
        if config.pooler.is_some() {
            return Err(ConfigError::parse(
                DatabaseConfig::POOLER.var(DatabaseConfig::NAMESPACE),
                through_a_pooler(name),
            ));
        }
        let dialer = Dialer::new(config)?;
        Ok(Self { dialer, name })
    }

    /// The database it opens and where, as an operator reads it: `blog on db:5432`.
    pub fn database(&self) -> String {
        let address = self.dialer.address();
        format!("{} on {}", address.database, address.endpoint())
    }

    /// Who it signs in as.
    pub fn user(&self) -> String {
        self.dialer.address().user.clone()
    }

    /// Have `tool`, one of Postgres's own, open the database this does, as whom it does and as
    /// verified. All of it goes by the variables libpq reads, its password among them: anyone on the
    /// machine reads the words of a process. None this process holds reaches it.
    pub fn lends(&self, tool: &mut Command) {
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("PG") {
                tool.env_remove(name);
            }
        }
        let address = self.dialer.address();
        tool.env("PGHOST", address.host.trim_matches(['[', ']']))
            .env("PGPORT", address.port.to_string())
            .env("PGUSER", &address.user)
            .env("PGPASSWORD", address.password.expose_secret())
            .env("PGDATABASE", &address.database)
            // Tried before TLS, where a ticket of Kerberos is at hand.
            .env("PGGSSENCMODE", "disable");
        let Some(tls) = &address.tls else {
            tool.env("PGSSLMODE", "disable");
            return;
        };
        let system = Path::new("system");
        tool.env("PGSSLMODE", "verify-full")
            .env("PGSSLROOTCERT", tls.authority.as_deref().unwrap_or(system));
        if let Some((certificate, key)) = &tls.client {
            tool.env("PGSSLCERT", certificate).env("PGSSLKEY", key);
        }
    }

    /// A session and what the server knows it by, tried within the connect timeout, or one
    /// sentence on what to change.
    pub async fn open(&self) -> anyhow::Result<(PgConnection, SessionId)> {
        let address = self.dialer.address();
        let endpoint = address.endpoint();
        let wait = self.dialer.config.connect_timeout;
        let dialled = self
            .dialer
            .dialled(&endpoint, || answered(wait, self.session(&address)))
            .await;
        dialled.map_err(|met| match met.class() {
            ErrorClass::Pooler => anyhow::Error::new(met).context(through_a_pooler(self.name)),
            _ => self.dialer.said(&address, met),
        })
    }

    async fn session(&self, address: &Address) -> Result<(PgConnection, SessionId), EngineError> {
        let mut connection = self
            .connect(self.options(address).options(SETTINGS))
            .await?;
        let asked = AssertSqlSafe(format!(
            "SELECT setting::pg_catalog.int8, pg_catalog.pg_backend_pid(), {SERVER} \
             FROM pg_catalog.pg_settings WHERE name{SAME}'client_connection_check_interval'"
        ));
        let read = connection
            .fetch_one(sqlx::raw_sql(asked))
            .await
            .map_err(|met| refused(&met))?;
        // A pooler that takes the settings and drops them answers for its server.
        if read.try_get::<i64, _>(0).map_err(|met| refused(&met))? != 1000 {
            return Err(EngineError::met(
                ErrorClass::Pooler,
                "the session keeps none of the settings it opened with",
            ));
        }
        let id = SessionId {
            pid: read.try_get(1).map_err(|met| refused(&met))?,
            server: read.try_get(2).map_err(|met| refused(&met))?,
        };
        Ok((connection, id))
    }

    /// Cancel what `session` runs, through a second connection dialled once.
    pub async fn cancel(&self, session: &SessionId) -> Result<(), EngineError> {
        self.beside("pg_catalog.pg_cancel_backend($1)", session)
            .await
            .map(drop)
    }

    /// Whether the server still holds `session`, asked through second connections until one is
    /// answered, for `wait` at most. A refusal is an answer, and says nothing against the
    /// session: it is said at `warn`, and the session taken as held.
    pub async fn holds(&self, session: &SessionId, wait: Duration) -> Result<bool, EngineError> {
        const HELD: &str = concat!(
            "EXISTS (SELECT FROM pg_catalog.pg_stat_activity WHERE pid",
            operator!("="),
            "$1)"
        );
        retried(wait, || async {
            match self.beside(HELD, session).await {
                Err(met) if met.code().is_some() || !met.class().may_clear() => {
                    tracing::warn!(
                        target: DATABASE,
                        endpoint = self.dialer.address().endpoint(),
                        error = %nest_rs_core::error_message(&met),
                        "the server would not say whether it holds a session: taken as held",
                    );
                    Ok(true)
                }
                answered => answered,
            }
        })
        .await
    }

    /// What the server holding `session` answers to `asked`, whose `$1` is the session's pid,
    /// through a second connection dialled once. Another server is asked nothing: no.
    async fn beside(&self, asked: &str, session: &SessionId) -> Result<bool, EngineError> {
        let address = self.dialer.address();
        let asked = AssertSqlSafe(format!("SELECT {asked} WHERE {SERVER}{SAME}$2"));
        answered(self.dialer.config.connect_timeout, async {
            let mut connection = self.connect(self.options(&address)).await?;
            let answer: Option<bool> = sqlx::query_scalar(asked)
                .bind(session.pid)
                .bind(session.server.as_str())
                .persistent(false)
                .fetch_optional(&mut connection)
                .await
                .map_err(|met| refused(&met))?;
            connection.close().await.map_err(|met| refused(&met))?;
            Ok(answer.unwrap_or(false))
        })
        .await
    }

    /// Create the database the URL names, through the server's `postgres`, and say whether
    /// this call did: one another caller created meanwhile is as good.
    pub async fn create_database(&self) -> anyhow::Result<bool> {
        let address = self.dialer.address();
        let server = Address {
            database: "postgres".to_owned(),
            ..(*address).clone()
        };
        let quoted = address.database.replace('"', "\"\"");
        let statement = AssertSqlSafe(format!("CREATE DATABASE \"{quoted}\""));
        let created = answered(self.dialer.config.statement_wait(), async {
            let mut connection = self.connect(self.options(&server)).await?;
            let created = connection.execute(sqlx::raw_sql(statement)).await;
            created.map(drop).map_err(|met| refused(&met))
        })
        .await;
        match created {
            Ok(()) => Ok(true),
            Err(met) if matches!(met.code(), Some("42P04" | "23505")) => Ok(false),
            Err(met) => Err(met).with_context(|| {
                format!(
                    "The server at {} has no database named {:?}, and did not create it: \
                     create it, or name another in {}",
                    address.endpoint(),
                    address.database,
                    self.dialer.config.url.variable(),
                )
            }),
        }
    }

    fn options(&self, address: &Address) -> PgConnectOptions {
        signed_in(address).application_name(self.name)
    }

    async fn connect(&self, options: PgConnectOptions) -> Result<PgConnection, EngineError> {
        connected(options, &self.dialer.config).await
    }
}

fn through_a_pooler(name: &str) -> String {
    format!(
        "{name} holds a session, and this URL goes through a pooler: give it Postgres's own \
         address"
    )
}
