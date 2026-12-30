//! `#[input]` runs the rules of what each field holds, so the words of `validator` that ask for it say
//! nothing, and are refused rather than ignored.

use nest_rs::core::input;

#[input]
pub struct Address {
    #[validate(length(equal = 2))]
    pub country: String,
}

#[input]
pub struct OrderDto {
    #[validate(nested)]
    pub shipping: Option<Address>,
    #[validate(length(min = 1), nested = true)]
    pub others: Vec<Address>,
}

#[input]
#[validate(nest_all_fields)]
pub struct QuoteDto {
    pub shipping: Address,
}

fn main() {}
