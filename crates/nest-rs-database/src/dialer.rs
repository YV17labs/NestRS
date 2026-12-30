//! [`Dialer`] — how a connection is opened, whoever asks for one.

use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use anyhow::ensure;
use futures_util::future::BoxFuture;
use nest_rs_config::{__private::is_loopback, Config as _, ConfigError, Namespaced as _, Surface};
use nest_rs_core::{Attempt, Backoff, Proving, Unproved, process_seed, prove};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::config::DatabaseConfig;
use crate::connection::{Connection, answered};
use crate::engine_error::{EngineError, ErrorClass};
use crate::target::DATABASE;
use crate::url::Address;

/// How long a file read again is not read once more: every connection the server
/// refuses together asks for it.
const READ_EVERY: Duration = Duration::from_secs(1);

/// What every connection of one pool, or of one command, is opened with.
pub(crate) struct Dialer {
    pub(crate) config: DatabaseConfig,
    /// Its user and its password change with the file the URL is read from.
    address: RwLock<Arc<Address>>,
    /// When that file was last read again.
    read_again: Mutex<Option<Instant>>,
}

impl Dialer {
    /// It dials nothing.
    ///
    /// A database reached in plaintext off this machine, which only a written
    /// `sslmode=disable` asks for, is said once at `warn` in a deployed profile.
    pub(crate) fn new(config: &DatabaseConfig) -> Result<Self, ConfigError> {
        config.check()?;
        let address = config.url.address()?;
        address.engine.check()?;
        let plaintext =
            address.tls.is_none() && !address.is_socket() && !is_loopback(&address.host);
        if plaintext && let Some(environment) = Surface::Open.opened_in_deployment() {
            tracing::warn!(
                target: DATABASE,
                environment = environment.as_str(),
                endpoint = address.endpoint(),
                "The database is reached in plaintext outside a dev profile: its queries and \
                 their results travel unencrypted",
            );
        }
        Ok(Self {
            address: RwLock::new(Arc::new(address)),
            config: config.clone(),
            read_again: Mutex::default(),
        })
    }

    pub(crate) fn address(&self) -> Arc<Address> {
        let address = self.address.read();
        Arc::clone(&address.unwrap_or_else(PoisonError::into_inner))
    }

    /// A connection, dialled once, or twice where the password was renewed. Boxed: each statement's
    /// future holds one, for the connection it may find lost.
    pub(crate) fn dial_once(&self) -> BoxFuture<'_, Result<Connection, EngineError>> {
        Box::pin(self.dialled_once())
    }

    async fn dialled_once(&self) -> Result<Connection, EngineError> {
        let (asked, address) = (Instant::now(), self.address());
        let refused = match self.open(&address).await {
            Err(met) if met.class() == ErrorClass::Credentials => met,
            opened => return opened,
        };
        let mut read_again = self.read_again.lock().await;
        let current = self.address();
        if !Arc::ptr_eq(&address, &current) {
            // Another caller took the renewed password meanwhile.
            drop(read_again);
            return self.open(&current).await;
        }
        if read_again.is_some_and(|at| asked < at + READ_EVERY) {
            return Err(refused);
        }
        let endpoint = current.endpoint();
        let renewed = self.renewed(&current).await;
        *read_again = Some(Instant::now());
        match renewed {
            Ok(None) => Err(refused),
            Ok(Some(connection)) => {
                tracing::info!(target: DATABASE, endpoint, "database password read again");
                Ok(connection)
            }
            Err(why) => {
                tracing::warn!(
                    target: DATABASE,
                    endpoint,
                    error = %nest_rs_core::error_message(why.as_ref()),
                    "database password read again and not taken",
                );
                Err(refused)
            }
        }
    }

    /// A connection as whom the URL's file names now, in force from then on; `None`
    /// where the URL was written inline.
    async fn renewed(&self, current: &Address) -> anyhow::Result<Option<Connection>> {
        let url = self.config.url.clone();
        let read = tokio::task::spawn_blocking(move || url.read_again()).await??;
        let Some(read) = read else {
            return Ok(None);
        };
        ensure!(
            read.user != current.user || read.password != current.password,
            "its file holds the same user and password"
        );
        // The rest is what the boot proved: another server is taken by a restart.
        let address = Address {
            user: read.user,
            password: read.password,
            ..current.clone()
        };
        let connection = self.proved(&address).await?;
        *self.address.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(address);
        Ok(Some(connection))
    }

    async fn open(&self, address: &Address) -> Result<Connection, EngineError> {
        let opening = address.engine.open(address, &self.config);
        let session = answered(self.config.connect_timeout, opening).await?;
        Ok(Connection::new(session))
    }

    /// A connection whose server cancels a statement at the pool's bound, read back
    /// from it: a pooler, or the role, may keep another.
    async fn proved(&self, address: &Address) -> Result<Connection, EngineError> {
        let mut connection = self.open(address).await?;
        let bound = connection.bound(self.config.connect_timeout).await?;
        if bound.is_none_or(|bound| bound > self.config.statement_timeout) {
            let bound = bound.map_or("no `statement_timeout`".to_owned(), |bound| {
                format!("a `statement_timeout` of {bound:?}")
            });
            return Err(EngineError::met(
                ErrorClass::Unbounded,
                format!("the server gives its sessions {bound}"),
            ));
        }
        Ok(connection)
    }

    /// The boot's connection, or one sentence on what to change.
    pub(crate) async fn boot(&self) -> anyhow::Result<Connection> {
        let address = self.address();
        let endpoint = &*address.endpoint();
        tracing::info!(target: DATABASE, endpoint, "connecting to database");
        let proved = self.dialled(endpoint, || self.proved(&address)).await;
        let connection = proved.map_err(|met| self.said(&address, met))?;
        tracing::info!(
            target: DATABASE,
            endpoint,
            max_connections = self.config.max_connections,
            "database connected",
        );
        Ok(connection)
    }

    /// What `once` opens at `endpoint`, dialled again within the connect timeout while
    /// what it meets may clear, each time said.
    pub(crate) async fn dialled<T, F>(
        &self,
        endpoint: &str,
        mut once: impl FnMut() -> F,
    ) -> Result<T, EngineError>
    where
        F: Future<Output = Result<T, EngineError>>,
    {
        let proved = prove(
            self.config.connect_timeout,
            Backoff::RECONNECT,
            process_seed(),
            |proving| {
                if let Proving::Retrying { attempt, error } = proving {
                    tracing::warn!(
                        target: DATABASE,
                        endpoint,
                        attempt,
                        error = %nest_rs_core::error_message(error),
                        "database unreachable — retrying within the connect budget",
                    );
                }
            },
            |_left| {
                let once = once();
                async { once.await.map_err(attempt) }
            },
        );
        proved.await.map_err(last)
    }

    /// What was `met`, under one sentence on what to change.
    pub(crate) fn said(&self, address: &Address, met: EngineError) -> anyhow::Error {
        let sentence = self.sentence(address, &met);
        anyhow::Error::new(met).context(sentence)
    }

    /// What to change after what the first connection `met`.
    fn sentence(&self, address: &Address, met: &EngineError) -> String {
        let of = DatabaseConfig::NAMESPACE;
        let (url, endpoint) = (self.config.url.variable(), address.endpoint());
        match met.class() {
            // `28P01` is a password alone; this is also a line of `pg_hba.conf`.
            ErrorClass::Credentials if met.code() == Some("28000") => format!(
                "The database at {endpoint} does not admit the user of {url}: check that user, \
                 whom the server's `pg_hba.conf` may refuse from this address or without TLS{}",
                if address.tls.is_none() && !address.is_socket() {
                    ", and drop `sslmode=disable`"
                } else {
                    ""
                },
            ),
            ErrorClass::Credentials => format!(
                "The database at {endpoint} does not let the user of {url} in: check the user \
                 and the password it gives"
            ),
            ErrorClass::UnknownDatabase => format!(
                "The server at {endpoint} has no database named {:?}: create it, or name another \
                 in {url}",
                address.database,
            ),
            ErrorClass::Tls => format!(
                "The database at {endpoint} is not one TLS verifies: name the authority that \
                 signed its certificate in {url}'s `sslrootcert`, or write `sslmode=disable` if \
                 it has no TLS"
            ),
            ErrorClass::TooManyConnections => format!(
                "The database at {endpoint} has no connection left: lower {}, or raise the \
                 server's `max_connections`",
                DatabaseConfig::MAX_CONNECTIONS.var(of),
            ),
            ErrorClass::Pooler => format!(
                "What answers at {endpoint} is a pooler that takes no setting: write \
                 {}=transaction",
                DatabaseConfig::POOLER.var(of),
            ),
            ErrorClass::Unbounded => format!(
                "The database at {endpoint} lets a statement run past {}: write it on the role, \
                 `ALTER ROLE ... SET statement_timeout = '{}s'`",
                DatabaseConfig::STATEMENT_TIMEOUT.var(of),
                self.config.statement_timeout.as_secs(),
            ),
            ErrorClass::TooOld => {
                format!("The database at {endpoint} is older than the ORM runs on: upgrade it")
            }
            class if class.may_clear() => format!(
                "The database at {endpoint} did not answer within the {:?} of {}: check that it \
                 runs and that {url} names it",
                self.config.connect_timeout,
                DatabaseConfig::CONNECT_TIMEOUT.var(of),
            ),
            _ => format!("The database at {endpoint} refused the connection"),
        }
    }
}

/// What `once` answers within `wait`, asked again while what it meets may clear.
pub(crate) async fn retried<T, F: Future<Output = Result<T, EngineError>>>(
    wait: Duration,
    mut once: impl FnMut() -> F,
) -> Result<T, EngineError> {
    let met = prove(
        wait,
        Backoff::RECONNECT,
        process_seed(),
        |_proving| {},
        |_left| {
            let once = once();
            async { once.await.map_err(attempt) }
        },
    );
    met.await.map_err(last)
}

fn attempt(met: EngineError) -> Attempt<EngineError, EngineError> {
    if met.class().may_clear() {
        Attempt::Failed(met)
    } else {
        Attempt::Refused(met)
    }
}

fn last(unproved: Unproved<EngineError, EngineError>) -> EngineError {
    match unproved {
        Unproved::Refused(met) => met,
        Unproved::Spent { last, .. } => last.unwrap_or_else(EngineError::unanswered),
    }
}
