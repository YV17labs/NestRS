//! A migration drafted from what the entities say and no migration makes: played on a scratch
//! database statement by statement, and read again after each.

mod answer;
mod answers;
mod ask;
mod cast;
mod columns;
mod command;
mod defaults;
mod drafting;
mod file;
mod foreign_keys;
mod indexes;
mod joined;
mod labels;
mod names;
mod notes;
mod object;
mod outcome;
mod piece;
mod question;
mod rehearsal;
mod renames;
mod retype;
mod run;
mod squash;
mod standing;
mod tables;
mod unchecked;

pub use answer::Answer;
pub use drafting::drafted;
pub use file::DraftFile;
pub use outcome::{Kept, Outcome};
pub use question::Question;
pub use run::{Draft, draft, run_draft};
