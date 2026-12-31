//! A condition looks in a select of one value, of the type of its column, and compares with one that
//! is the whole select's.

use nest_rs::authz::Read;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Order {
    pub id: i64,
    pub total: i64,
    pub code: String,
}

fn refused() {
    let orders = || Repo::<Order>::scoped(Read);
    let _ = Order::id.is_in(orders());
    let _ = Order::id.is_in(orders().select((Order::id, Order::total)));
    let _ = Order::id.not_in(orders().select(Order::code));
    let _ = Order::total.eq(orders().select(Order::total));
}

fn main() {}
