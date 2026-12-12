//! The schedule's Postgres binding, under the umbrella's `seaorm-schedule`
//! feature alone: `seaorm` is the pool and the database binding, no lock.

mod module;

pub use module::MacroHygieneSeaOrmScheduleModule;
