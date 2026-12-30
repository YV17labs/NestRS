//! [`Engine`] and [`Session`] — what the pool asks of a kind of database
//! server, and of one session with it.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use nest_rs_config::ConfigError;

use crate::config::DatabaseConfig;
use crate::engine_error::EngineError;
use crate::engines::PostgresEngine;
use crate::entity::EntityInfo;
use crate::statement::Statement;
use crate::table_shape::TableShape;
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

    /// Run `statement`, its answer read to its end, and give the session back with it: a caller
    /// may give up on a statement its transaction goes on past. A `COMMIT` answers whether it was
    /// made, whatever the server says after it.
    fn run(self: Box<Self>, statement: Arc<Statement>) -> BoxFuture<'static, Ran>;

    /// What the database holds under the table of each of `entities`, whatever the role may
    /// read of it.
    fn catalog(
        &mut self,
        entities: &[&'static EntityInfo],
    ) -> BoxFuture<'_, Result<Catalog, EngineError>>;

    /// Say goodbye to the server, then close.
    fn goodbye(self: Box<Self>) -> BoxFuture<'static, Result<(), EngineError>>;
}

/// A session once a statement ran on it, where another may, and what the server answered that
/// statement.
pub(crate) type Ran = (Option<Box<dyn Session>>, Result<Answer, EngineError>);

/// What the server answered a statement.
pub(crate) struct Answer {
    /// How many rows it read or wrote.
    pub(crate) rows: u64,
    /// The values read, row by row, or the first no field reads.
    pub(crate) values: Result<Vec<Value>, EngineError>,
}

impl Default for Answer {
    fn default() -> Self {
        Self {
            rows: 0,
            values: Ok(Vec::new()),
        }
    }
}

/// What a database holds of the tables asked for.
pub(crate) struct Catalog {
    /// Whether a migration was running as they were read.
    pub(crate) migrating: bool,
    /// The schemas a table named with none is looked for in, as a list reads.
    pub(crate) schemas: String,
    /// What stands under each name, in the order asked, where something does: nothing under
    /// any, where the migration holds one of them.
    pub(crate) tables: Vec<Option<TableShape>>,
}

/// The engine a URL's `scheme` names.
pub(crate) fn engine_of(scheme: &str) -> Option<&'static dyn Engine> {
    match scheme {
        "postgres" | "postgresql" => Some(&PostgresEngine),
        _ => None,
    }
}
