//! An enum in a column is one of unit variants, each of its own label, in every build.

use nest_rs_orm_macros::column_enum;

#[column_enum]
pub struct Status {
    pub open: bool,
}

#[column_enum]
pub enum Outcome {
    Kept,
    Refused(String),
}

#[column_enum]
pub enum Nothing {}

#[column_enum(type = "x y")]
pub enum Spaced {
    One,
}

#[column_enum(name = "status")]
pub enum Named {
    One,
}

#[column_enum]
#[derive(Clone)]
pub enum Labelled {
    #[column(name = "")]
    Empty,
    InReview,
    #[column(name = "in_review")]
    Reviewed,
    #[cfg(windows)]
    Conditional,
}

fn main() {}
