//! A size stands on a column that holds it, within what the database takes.

use nest_rs::database::__private::Decimal;
use nest_rs_orm_macros::{column_group, entity};

#[entity]
pub struct Counted {
    pub id: i64,
    #[column(length = 200)]
    pub votes: i64,
}

#[entity]
pub struct Worded {
    pub id: i64,
    #[column(precision = 10, scale = 2)]
    pub label: String,
}

#[entity]
pub struct Empty {
    pub id: i64,
    #[column(index, length = 0)]
    pub code: Option<String>,
}

#[entity]
pub struct Boundless {
    pub id: i64,
    #[column(length = 20_000_000)]
    pub body: String,
}

#[entity]
pub struct Reversed {
    pub id: i64,
    #[column(precision = 2, scale = 10)]
    pub price: Decimal,
}

#[column_group]
pub struct Parcel {
    #[column(length = 8)]
    pub weight: Decimal,
}

#[entity]
pub struct Sent {
    pub id: i64,
    pub parcel: Parcel,
}

fn main() {}
