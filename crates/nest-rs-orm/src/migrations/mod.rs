//! The migrations of a database, listed by the app and compiled into its binary,
//! and the command that applies and undoes them.

mod apply;
mod command;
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

#[cfg(feature = "seed")]
pub(crate) use environment::FoundEnvironment;
pub(crate) use failure::lost;
#[cfg(feature = "seed")]
pub(crate) use lock::{ASK_EVERY, SEEDING};
pub use migration::{Down, Migration, Part};
pub(crate) use record::{CREATE, SEAORM_OWNER, SEAORM_READ, another_role, seaorm_names};
pub(crate) use run::apply_all;
pub use run::{Waits, migrate, run_migrate};
#[cfg(feature = "seed")]
pub(crate) use session::{Halt, Session};
