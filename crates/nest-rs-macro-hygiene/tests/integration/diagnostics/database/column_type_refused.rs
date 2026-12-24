//! A type of the app's is a tuple struct of one field, stored as what the attribute says.

use nest_rs_orm_macros::column_type;

#[column_type]
pub struct Untold(String);

#[column_type(String)]
pub struct Named {
    pub text: String,
}

#[column_type(String)]
pub struct Pair(String, String);

#[column_type(String)]
pub struct Held<T>(T);

#[column_type(String)]
#[derive(Clone)]
pub struct Copied(String);

#[column_type(u64)]
pub struct Votes(u64);

fn main() {}
