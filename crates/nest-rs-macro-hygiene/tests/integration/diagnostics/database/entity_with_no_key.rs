//! A row is found by its key, which one to four columns make.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Report {
    pub title: String,
}

#[entity]
pub struct Reading {
    #[column(key)]
    pub year: i16,
    #[column(key)]
    pub month: i16,
    #[column(key)]
    pub day: i16,
    #[column(key)]
    pub sensor: i64,
    #[column(key)]
    pub probe: i64,
}

fn main() {}
