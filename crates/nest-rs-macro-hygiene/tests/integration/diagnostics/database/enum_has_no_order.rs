//! An enum's order is said where it is asked: the database's is not the one it is written in.

use nest_rs_orm_macros::{column_enum, entity};

#[column_enum]
pub enum Status {
    Open,
    Closed,
}

#[entity]
pub struct Ticket {
    pub id: i64,
    pub status: Status,
}

fn main() {
    let _ = Ticket::status.gt(Status::Open);
    let _ = Ticket::status.within(Status::Open..);
    let _ = Ticket::status.asc();
}
