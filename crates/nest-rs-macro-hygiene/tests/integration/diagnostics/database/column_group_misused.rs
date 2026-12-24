//! A group stands over several columns: it is no key, no index and no member of another,
//! and each of its columns has a name of its own.

use nest_rs::database::__private::Json;
use nest_rs_orm_macros::{column_group, entity};

#[column_group]
pub struct Address {
    pub street: String,
    pub city: String,
}

#[column_group]
pub struct Note {
    pub text: Option<String>,
    pub author: Option<String>,
}

#[column_group]
pub struct Site {
    pub address: Address,
}

#[column_group]
pub struct Score {
    pub votes: u64,
}

#[column_group]
pub struct Received {
    pub body: Json<String>,
}

#[entity]
pub struct Depot {
    pub id: Address,
}

#[entity]
pub struct Shop {
    pub id: i64,
    #[column(index)]
    pub address: Address,
}

#[entity]
pub struct Stall {
    pub id: i64,
    #[column(generated)]
    pub address: Address,
}

#[entity]
pub struct Customer {
    pub id: i64,
    pub shipping: Address,
}

fn main() {
    let _ = Customer::shipping.eq("Lyon");
    let _ = Customer::shipping.ne("Lyon");
}
