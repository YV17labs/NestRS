//! A type of the app's says which of the values it is stored as are its own.

use nest_rs_orm_macros::column_type;

#[column_type(String)]
pub struct Email(String);

fn main() {}
