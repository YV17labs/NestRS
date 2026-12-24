//! The migrations of a database, listed by the app and compiled into its binary,
//! and the command that applies and undoes them.

mod apply;
mod command;
mod ended;
mod environment;
mod failure;
mod lock;
mod migration;
mod plan;
mod record;
mod run;
mod session;
mod sqlstate;
mod status;
mod wipe;

pub use migration::{Down, Migration, Part};
#[cfg(feature = "test-support")]
pub(crate) use record::CREATE;
#[cfg(feature = "test-support")]
pub(crate) use run::apply_all;
pub use run::{Waits, migrate, run};
