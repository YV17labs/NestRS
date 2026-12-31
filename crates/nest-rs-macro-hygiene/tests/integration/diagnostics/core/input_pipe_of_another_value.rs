//! A field's pipe takes what the field holds, keeps its type and refuses nothing.

use nest_rs::core::input;
use nest_rs::pipes::{ParseInt, Trim};

#[input]
pub struct SignUpDto {
    #[pipe(Trim)]
    pub age: u8,
    #[pipe(ParseInt)]
    pub floor: Option<String>,
}

fn main() {}
