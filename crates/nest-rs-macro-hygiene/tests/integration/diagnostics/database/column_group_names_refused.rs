//! What the columns of a group are called, and whether an absent one can be told, is read
//! off the entity as it compiles.

use nest_rs_orm_macros::{column_group, entity};

#[column_group]
pub struct Address {
    pub street: String,
    pub city: String,
}

#[column_group]
pub struct Note {
    pub text: Option<String>,
}

#[entity]
pub struct Letter {
    pub id: i64,
    pub note: Option<Note>,
}

#[entity]
pub struct Parcel {
    pub id: i64,
    pub shipping: Address,
    pub shipping_city: String,
}

#[entity]
pub struct Crate {
    pub id: i64,
    pub aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa: Address,
}

fn main() {}
