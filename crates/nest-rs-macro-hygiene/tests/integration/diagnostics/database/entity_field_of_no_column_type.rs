//! A field's type is its column's, and the types a column holds are a closed list.

use nest_rs_orm_macros::entity;

/// It has no serde.
#[derive(Clone, Debug)]
pub struct Plain;

#[entity]
pub struct Endpoint {
    pub id: i64,
    pub hits: u64,
    pub timeout: std::time::Duration,
    pub payload: nest_rs::database::__private::Json<Plain>,
}

fn main() {}
