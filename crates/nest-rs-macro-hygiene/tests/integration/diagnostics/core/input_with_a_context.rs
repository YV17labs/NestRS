//! Nothing gives a rule of an `#[input]` a context: `validator` would leave the struct without
//! `Validate`, and no edge would run any of its rules.

use nest_rs::core::input;

pub struct Limits;

#[input]
#[validate(context = Limits)]
pub struct OrderDto {
    #[validate(length(min = 1))]
    pub note: String,
    #[validate(custom(function = "within", use_context))]
    pub lines: Vec<String>,
}

fn main() {}
