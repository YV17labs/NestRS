//! A group is a struct with named fields, each naming its column in every build.

use nest_rs_orm_macros::column_group;

#[column_group]
pub struct Pair(String, String);

#[column_group]
pub struct Nothing {}

#[column_group(name = "address")]
#[derive(Debug)]
pub struct Address {
    #[column(name = "road")]
    pub street: String,
    #[cfg(windows)]
    pub city: String,
}

fn main() {}
