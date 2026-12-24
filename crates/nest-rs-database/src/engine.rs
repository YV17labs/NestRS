//! [`Engine`] and [`Session`] — what the pool asks of a kind of database
//! server, and of one session with it.

use std::time::Duration;

use futures_util::future::BoxFuture;
use nest_rs_config::ConfigError;

use crate::config::DatabaseConfig;
use crate::engine_error::EngineError;
use crate::engines::PostgresEngine;
use crate::statement::Statement;
use crate::url::Address;
use crate::value::Value;

/// One kind of database server.
pub(crate) trait Engine: Send + Sync {
    /// Its name in OpenTelemetry's `db.system.name`.
    fn system(&self) -> &'static str;

    /// Refuses a process whose environment would change what the URL says.
    fn check(&self) -> Result<(), ConfigError>;

    /// One session with the server at `address`, for as long as its caller waits.
    fn open<'a>(
        &'a self,
        address: &'a Address,
        config: &'a DatabaseConfig,
    ) -> BoxFuture<'a, Result<Box<dyn Session>, EngineError>>;
}

/// One session with a server, closed by its drop. No method waits on a clock of
/// its own.
pub(crate) trait Session: Send {
    /// How long the server lets a statement run, read back from it; `None` where
    /// nothing bounds one.
    fn bound(&mut self) -> BoxFuture<'_, Result<Option<Duration>, EngineError>>;

    /// Ask the server whether it still answers.
    fn ask(&mut self) -> BoxFuture<'_, Result<(), EngineError>>;

    /// Run `statement`, its answer read to its end.
    fn run(&mut self, statement: &Statement) -> BoxFuture<'_, Result<Answer, EngineError>>;

    /// Say goodbye to the server, then close.
    fn goodbye(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>>;
}

/// What the server answered a statement.
pub(crate) struct Answer {
    /// How many rows it read or wrote.
    pub(crate) rows: u64,
    /// The values read, row by row, or the first no field reads.
    pub(crate) values: Result<Vec<Value>, EngineError>,
}

/// The engine a URL's `scheme` names.
pub(crate) fn engine_of(scheme: &str) -> Option<&'static dyn Engine> {
    match scheme {
        "postgres" | "postgresql" => Some(&PostgresEngine),
        _ => None,
    }
}
