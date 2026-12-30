//! `#[input]` holds each field to the rules its type declares, so the words of `validator` that ask
//! for it are refused rather than ignored, and one on a type that declares none says so.

use nest_rs::core::input;

#[input]
pub struct Address {
    #[validate(length(equal = 2))]
    pub country: String,
}

#[derive(
    nest_rs::core::__private::serde::Serialize,
    nest_rs::core::__private::serde::Deserialize,
    nest_rs::core::__private::schemars::JsonSchema,
)]
#[serde(crate = "nest_rs::core::__private::serde")]
#[schemars(crate = "nest_rs::core::__private::schemars")]
pub enum Payment {
    Card(Address),
    Cash,
}

#[input]
pub struct OrderDto {
    #[validate(nested)]
    pub shipping: Option<Address>,
    #[validate(length(min = 1), nested = true)]
    pub others: Vec<Address>,
    #[validate(nested)]
    pub paid: Vec<Payment>,
}

#[input]
#[validate(nest_all_fields)]
pub struct QuoteDto {
    pub shipping: Address,
}

fn main() {}
