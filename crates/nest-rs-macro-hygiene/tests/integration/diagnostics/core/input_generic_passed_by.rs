//! A map's key and a `Result`'s `Err` are passed by, beside a type parameter too: one that
//! declares rules is refused there as in a type naming none.

use std::collections::BTreeMap;

use nest_rs::core::input;
use nest_rs::pipes::validator::Validate;

#[input]
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Code {
    #[validate(length(equal = 2))]
    pub code: String,
}

#[input]
pub struct Page<T: Validate> {
    pub by_code: BTreeMap<Code, T>,
    pub answers: Vec<Result<T, Code>>,
    #[validate(skip)]
    pub drafts: BTreeMap<Code, T>,
    pub named: BTreeMap<String, T>,
}

fn main() {}
