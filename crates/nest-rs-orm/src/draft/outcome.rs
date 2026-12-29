//! [`Outcome`] — what a draft came to.

use super::file::DraftFile;

/// What a draft came to.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Outcome {
    /// It holds each file to write, none where the entities and the migrations agree.
    Drafted {
        /// The files, in their order.
        files: Vec<DraftFile>,
        /// A line for each difference, and what was made of it.
        said: Vec<String>,
    },
}
