//! A rule under a `#[cfg_attr]` is read by `validator` and by nothing here: a `skip` there would be
//! ignored and a `nested` would run each level twice.

use nest_rs::core::input;

#[input]
pub struct Address {
    #[validate(length(equal = 2))]
    pub country: String,
}

#[input]
pub struct OrderDto {
    #[cfg_attr(all(), validate(skip))]
    pub draft: Address,
    #[cfg_attr(unix, doc = "Where it goes.", validate(nested))]
    pub shipping: Address,
}

fn main() {}
