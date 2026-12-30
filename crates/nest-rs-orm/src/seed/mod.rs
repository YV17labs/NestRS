//! The seeders of an app, which fill its database, and the command that runs them.

mod command;
mod identities;
mod run;
mod seeder;

pub use run::{run_seed, seed};
pub use seeder::{LinkedSeeder, Seeder};
