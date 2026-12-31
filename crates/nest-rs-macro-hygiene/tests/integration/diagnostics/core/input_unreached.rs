//! A field holding a value whose type declares rules, where nothing would run them: refused, since
//! the value would come in past its rules and say nothing.

use std::cell::RefCell;
use std::collections::BTreeMap;

use nest_rs::core::input;

#[input]
pub struct Address {
    #[validate(length(equal = 2))]
    pub country: String,
}

#[input]
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Country {
    #[validate(length(equal = 2))]
    pub code: String,
}

/// A type of the app's own that declares no rule, and so ends a tuple's reach.
#[derive(
    nest_rs::core::__private::serde::Serialize,
    nest_rs::core::__private::serde::Deserialize,
    nest_rs::core::__private::schemars::JsonSchema,
)]
#[serde(crate = "nest_rs::core::__private::serde")]
#[schemars(crate = "nest_rs::core::__private::schemars")]
pub struct Slot(u32);

#[input]
pub struct OrderDto {
    pub stops: Vec<(Slot, Address)>,
    pub cell: RefCell<Address>,
    pub sold: BTreeMap<Country, u32>,
    pub held: BTreeMap<Country, Address>,
    pub answer: Result<u32, Address>,
    #[validate(skip)]
    pub draft: (Slot, Address),
    pub slots: Vec<(Slot, u32)>,
}

fn main() {}
