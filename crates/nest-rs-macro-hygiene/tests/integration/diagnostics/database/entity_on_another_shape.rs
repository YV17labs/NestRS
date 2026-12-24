//! An entity is a struct with named fields and no parameter: each field is a column,
//! and a column holds one type. What the macro derives is not derived again.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post(i64);

#[entity]
pub enum PostStatus {
    Draft,
    Published,
}

#[entity]
pub struct Marker;

#[entity]
pub struct Row<T> {
    pub id: i64,
    pub held: T,
}

#[entity]
#[derive(PartialEq, Clone, std::fmt::Debug)]
pub struct Tag {
    pub id: i64,
}

fn main() {}
