//! A whole select answers what its rows add up to, each as its type allows.

use nest_rs::authz::Read;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::{column_enum, column_type, entity};
use sea_orm::entity::prelude::Uuid;

#[column_enum]
pub enum Status {
    Open,
    Paid,
}

#[column_type(String)]
pub struct Reference(String);

impl From<String> for Reference {
    fn from(reference: String) -> Self {
        Self(reference)
    }
}

#[entity]
pub struct Order {
    pub id: i64,
    pub total: i64,
    pub title: String,
    pub reference: Reference,
    pub paid: bool,
    pub status: Status,
    pub token: Uuid,
}

#[entity]
pub struct User {
    pub id: i64,
}

fn refused() {
    let orders = || Repo::<Order>::scoped(Read);
    orders().aggregate(Order::total);
    orders().aggregate(User::id.count());
    orders().aggregate((Order::total.sum(), Order::id));
    orders().select(Order::total.sum());
    orders().filter(Order::total.sum().gt(1));
    let _ = Order::title.sum();
    let _ = Order::reference.avg();
    let _ = Order::paid.max();
    let _ = Order::status.max();
    let _ = Order::token.min();
    orders().select(Order::id).aggregate(Order::total.sum());
}

fn main() {}
