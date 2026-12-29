//! A migration drafted from what the entities say and no migration makes: played on a scratch
//! database statement by statement, and read again after each.

mod cast;
mod columns;
mod drafting;
mod file;
mod foreign_keys;
mod indexes;
mod labels;
mod names;
mod outcome;
mod piece;
mod rehearsal;
mod standing;
mod tables;

pub use drafting::drafted;
pub use file::DraftFile;
pub use outcome::Outcome;
