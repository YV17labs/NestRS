//! The seeders of an app, which fill its database, the command that runs them, and the factories,
//! which make rows for them and for a test.

mod command;
mod definition;
mod factory;
mod factory_settable;
mod fake;
mod identities;
mod making;
mod row_seed;
mod run;
mod seeder;
mod told;

pub use self::fake::Fake;
pub use definition::{Definition, define};
pub use factory::Factory;
pub use factory_settable::FactorySettable;
pub use making::Making;
#[cfg(feature = "test-support")]
pub(crate) use run::seeded;
pub(crate) use run::seeds;
pub use run::{run_seed, seed};
pub use seeder::{LinkedSeeder, Seeder};
pub use told::Told;
