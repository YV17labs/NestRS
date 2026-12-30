//! A size is a text's length, or both numbers of a `Decimal`.

use nest_rs::database::__private::Decimal;
use nest_rs_orm_macros::{column_group, entity};

#[entity]
pub struct Product {
    pub id: i64,
    #[column(precision = 10)]
    pub price: Decimal,
    #[column(scale = 2)]
    pub rate: Decimal,
    #[column(unique, length = 200, precision = 10, scale = 2)]
    pub name: String,
}

#[column_group]
pub struct Place {
    #[column(name = "x")]
    pub country: String,
    #[column(precision = 9)]
    pub latitude: Decimal,
    #[column(size = 9)]
    pub city: String,
}

#[column_group]
pub struct Point {
    #[column(precision = 9, scale = 6)]
    pub longitude: Decimal,
}

fn main() {}
