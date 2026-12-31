//! `schema` is read by `#[input]`, which judges the value once its fields passed: a key it would
//! not read is refused.

use nest_rs::core::input;

#[input]
#[validate(schema(function = "check", codes = "late"))]
#[validate(schema(code = "late"))]
pub struct OrderDto {
    pub note: String,
}

fn main() {}
