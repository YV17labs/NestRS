//! [`DatabaseConfig`] — the database a binary opens, and how its pool holds it.

use std::borrow::Cow;
use std::time::Duration;

use nest_rs_config::{Bound, CountBounds, DurationBounds, Floor, FromSetting, config};

use crate::url::DatabaseUrl;

const CONNECT_TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::Units(Bound::new(
        1,
        "a budget of nothing ends before any connection opens",
    )),
    Bound::new(
        60 * 60,
        "past an hour, the request that waits for a connection has long been abandoned",
    ),
);

const STATEMENT_TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::Units(Bound::new(
        1,
        "under a second the database cancels statements that only waited for their turn",
    )),
    Bound::new(
        60 * 60,
        "a statement running an hour, its locks held, belongs to an operator's tool",
    ),
);

const MAX_CONNECTIONS: CountBounds = CountBounds::new(
    Bound::new(1, "a pool of none lends nothing"),
    Bound::new(262_143, "Postgres admits no more, whatever it is told"),
);

/// The one database a binary opens. Every field is settable through its
/// `<PREFIX>_DATABASE__*` variable, its name in SCREAMING_SNAKE.
#[config(namespace = "database")]
#[derive(Clone, Debug)]
pub struct DatabaseConfig {
    /// Where the database is and who the pool signs in as, nothing of it read
    /// anywhere else: `postgres://user:password@host:5432/app`, or through a socket
    /// `postgres:///app?host=/run/postgresql&user=user&password=password`.
    ///
    /// The server's certificate is verified, against the system's authorities or the
    /// one `sslrootcert` names, unless `sslmode=disable` says it has none; `sslcert`
    /// and `sslkey` name the client's own. A user and a password read from
    /// `<PREFIX>_DATABASE__URL_FILE` are read again once the server refuses them.
    pub url: DatabaseUrl,
    /// The most connections open at once, from 1 to 262143; 10 by default.
    #[config(bounds = MAX_CONNECTIONS)]
    pub max_connections: u32,
    /// How long a caller waits for a connection, and the boot for the database,
    /// in whole seconds from 1 to 3600; 10 by default.
    #[config(bounds = CONNECT_TIMEOUT)]
    pub connect_timeout: Duration,
    /// How long one statement runs before the database cancels it, in whole
    /// seconds from 1 to 3600; 15 by default.
    #[config(bounds = STATEMENT_TIMEOUT)]
    pub statement_timeout: Duration,
    /// What stands before the server, where a pooler does: `transaction`.
    pub pooler: Option<Pooler>,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: DatabaseUrl::default(),
            max_connections: 10,
            // Both under the authentication guard's net and the HTTP edge's default
            // deadline, so a database that is out answers with its own error.
            connect_timeout: Duration::from_secs(10),
            statement_timeout: Duration::from_secs(15),
            pooler: None,
        }
    }
}

impl DatabaseConfig {
    /// How long a statement holds its caller at most: a second past its bound, since
    /// the server cancels it first and says so, which tells more than a wait cut here.
    pub(crate) fn statement_wait(&self) -> Duration {
        self.statement_timeout + Duration::from_secs(1)
    }
}

/// The mode of the pooler the URL reaches, where one stands before the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Pooler {
    /// Each transaction may run on another of the server's connections, so nothing
    /// outlives one: no setting, no prepared statement. The role then holds a
    /// statement to its bound.
    Transaction,
}

/// `transaction`, as written.
impl FromSetting for Pooler {
    fn from_setting(text: &str) -> Result<Self, Cow<'static, str>> {
        match text {
            "transaction" => Ok(Self::Transaction),
            _ => Err(
                "takes `transaction` alone, under which a pooler lending whole sessions serves too"
                    .into(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_config::{Config as _, ConfigService, var_name};

    use super::*;

    fn read(vars: &[(&'static str, &str)]) -> nest_rs_config::Result<DatabaseConfig> {
        let env = ConfigService::with_vars("database", vars.iter().copied());
        DatabaseConfig::from_env(&env, DatabaseConfig::default())
    }

    #[test]
    fn every_field_is_read_from_its_variable() {
        let config = read(&[
            ("URL", "postgres://app@db/app"),
            ("MAX_CONNECTIONS", "25"),
            ("CONNECT_TIMEOUT_SECS", "12"),
            ("STATEMENT_TIMEOUT_SECS", "7"),
            ("POOLER", "transaction"),
        ])
        .expect("each reads");
        assert_eq!(config.url.address().expect("a URL").host, "db");
        assert_eq!(config.max_connections, 25);
        assert_eq!(config.connect_timeout, Duration::from_secs(12));
        assert_eq!(config.statement_timeout, Duration::from_secs(7));
        assert_eq!(config.pooler, Some(Pooler::Transaction));
    }

    #[test]
    fn a_value_out_of_its_range_is_refused_naming_its_variable() {
        for (key, value) in [
            ("MAX_CONNECTIONS", "0"),
            ("MAX_CONNECTIONS", "262144"),
            ("CONNECT_TIMEOUT_SECS", "0"),
            ("CONNECT_TIMEOUT_SECS", "3601"),
            ("STATEMENT_TIMEOUT_SECS", "0"),
            ("STATEMENT_TIMEOUT_SECS", "3601"),
            ("POOLER", "session"),
        ] {
            let refused = read(&[(key, value)]).expect_err(key).to_string();
            assert!(refused.contains(&var_name("database", key)), "{refused}");
        }
        let pinned = DatabaseConfig {
            url: "postgres://app@db/app".into(),
            max_connections: 0,
            ..DatabaseConfig::default()
        };
        crate::pool::DatabasePool::new(&pinned).expect_err("set in code");
    }
}
