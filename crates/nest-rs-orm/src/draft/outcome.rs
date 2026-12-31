//! [`Outcome`] — what a draft came to, as its command prints it.

use std::fmt;

use nest_rs_core::__private::LineSafe;

use super::answer::Answer;
use super::file::DraftFile;
use super::object::Object;
use super::question::{Question, kept, typed};

/// What a draft came to.
#[derive(Clone, Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2, matched whole by its command"
)]
pub enum Outcome {
    /// It holds each file to write, none where nothing differs.
    Drafted {
        /// The files, in their order.
        files: Vec<DraftFile>,
        /// A line for each difference, and what was made of it.
        said: Vec<String>,
        /// What stays, and no entity says.
        kept: Vec<Kept>,
        /// What an entity has no word for, and nothing compared.
        unchecked: Vec<String>,
        /// How many more there are on tables it does not change.
        elsewhere: usize,
    },
    /// Nothing is written while a question stands.
    Asked {
        /// The name the draft was given.
        name: String,
        /// The answers it was given already.
        answers: Vec<Answer>,
        /// Each question left.
        questions: Vec<Question>,
    },
}

/// One thing that stays, and no entity says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    pub(super) of: Object,
    /// The word that drops it.
    pub name: String,
    /// What it still does, where one may not expect it.
    pub(super) note: Option<String>,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Asked {
                name,
                answers,
                questions,
            } => {
                for question in questions {
                    writeln!(f, "{question}")?;
                }
                let mut whole = answers.clone();
                whole.extend(kept(questions));
                let again = format!("nestrs g migration {name} {}", typed(&whole));
                write!(
                    f,
                    "\nnothing was written: run it again with an answer to each. This keeps all \
                     that may be kept:\n  {}",
                    again.trim_end()
                )
            }
            Self::Drafted {
                files,
                said,
                kept,
                unchecked,
                elsewhere,
            } => {
                match (&files[..], &said[..]) {
                    ([], []) => f.write_str(
                        "Nothing to draft. A migration written by hand: nestrs g migration <name> \
                         --empty",
                    )?,
                    _ => f.write_str(&said.join("\n"))?,
                }
                if !unchecked.is_empty() || *elsewhere > 0 {
                    f.write_str("\n\nNot compared, so check by hand:")?;
                }
                for line in unchecked {
                    write!(f, "\n  {}", LineSafe(line))?;
                }
                if *elsewhere > 0 {
                    let and = if unchecked.is_empty() { "" } else { "and " };
                    write!(
                        f,
                        "\n  {and}{elsewhere} more on tables this draft leaves alone, listed once \
                         nothing is left to draft"
                    )?;
                }
                stays(f, kept)
            }
        }
    }
}

/// What stays, the tables on one line, and what drops one of it or keeps it for good.
fn stays(f: &mut fmt::Formatter<'_>, kept: &[Kept]) -> fmt::Result {
    let (tables, others): (Vec<_>, Vec<_>) = kept
        .iter()
        .partition(|kept| matches!(kept.of, Object::Table(_)));
    let Some(first) = others.first().or(tables.first()) else {
        return Ok(());
    };
    f.write_str("\n\nLeft in place, no entity uses them:")?;
    let names: Vec<_> = tables.iter().map(|table| table.name.as_str()).collect();
    match names[..] {
        [] => {}
        [one] => write!(f, "\n  table {}", LineSafe(one))?,
        _ => write!(f, "\n  tables {}", LineSafe(&names.join(", ")))?,
    }
    for Kept { of, name, note } in &others {
        write!(f, "\n  {} {}", of.kind(), LineSafe(name))?;
        note.iter().try_for_each(|note| write!(f, ": {note}"))?;
    }
    let drop = typed(&[Answer::Drop(first.name.clone())]);
    write!(
        f,
        "\nto drop one, once no release still running reads it: nestrs g migration <name> {drop}\n\
         to keep one for good: .keeping([{:?}]) in crates/seed/src/bin/draft.rs",
        first.name
    )
}
