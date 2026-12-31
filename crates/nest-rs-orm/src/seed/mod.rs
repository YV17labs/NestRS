//! The seeders of an app, which fill its database, the command that runs them, and the factories,
//! which make rows for them and for a test.

mod command;
mod definition;
mod factory;
mod factory_settable;
mod fake;
mod given;
mod graph;
mod held;
mod identities;
mod making;
mod parents;
mod row_seed;
mod run;
mod seeder;
mod tenants;
mod told;

pub use self::fake::Fake;
pub use definition::{Definition, define};
pub use factory::{Factory, make, make_one};
pub use factory_settable::FactorySettable;
pub use graph::Graph;
pub use making::Making;
pub use parents::Parents;
#[cfg(feature = "test-support")]
pub(crate) use run::seeded;
pub(crate) use run::seeds;
pub use run::{run_seed, seed};
pub use seeder::{LinkedSeeder, Seeder};
pub use told::Told;
