//! A group is one value, and a table has a default for each of its columns apart: none of
//! them speaks for it, and its entity does.

use nest_rs_orm_macros::{column_group, entity};

#[column_group]
pub struct Address {
    pub street: String,
    pub floor: Option<i32>,
}

#[entity]
pub struct Shop {
    pub id: i64,
    #[column(default)]
    pub home: Address,
}

#[entity]
pub struct Stall {
    pub id: i64,
    #[column(default)]
    pub billing: Option<Address>,
}

#[entity]
pub struct Depot {
    pub id: i64,
    #[column(default = Address { street: "Lyon".into(), floor: None })]
    pub sent_from: Address,
    #[column(default)]
    pub shelves: i32,
}

fn main() {}
