//! A group is several columns: each member says its own size.

use nest_rs_orm_macros::{column_group, entity};

#[column_group]
pub struct Place {
    #[column(length = 2)]
    pub country: String,
    pub city: String,
}

#[entity]
pub struct Product {
    pub id: i64,
    #[column(length = 2)]
    pub made_in: Place,
}

fn main() {}
