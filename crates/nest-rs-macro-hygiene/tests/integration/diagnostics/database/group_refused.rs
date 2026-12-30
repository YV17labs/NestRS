//! A group is told by its keys, and answers beside them what its rows add up to.

use nest_rs::authz::Read;
use nest_rs::core::Secret;
use nest_rs_database::__private::BelongsTo;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::{column_enum, entity};

#[column_enum]
pub enum Status {
    Open,
    Paid,
}

#[entity]
pub struct Order {
    pub id: i64,
    pub total: i64,
    pub discount: Option<i64>,
    pub status: Status,
    pub pin: Secret<String>,
    pub tags: Vec<String>,
    pub user_id: i64,
    pub user: BelongsTo<User>,
}

#[entity]
pub struct User {
    pub id: i64,
    pub name: String,
}

fn refused() {
    let orders = || Repo::<Order>::scoped(Read);
    orders().group_by(Order::status).with(Order::total);
    orders().group_by(Order::status).with(Order::user);
    orders().group_by(Order::status).with(User::id.count());
    orders().group_by(Order::user);
    orders().group_by(User::name);
    orders().group_by(Order::total.sum());
    orders().group_by(Order::pin);
    orders().group_by(Order::tags);
    let by_status = || orders().group_by(Order::status);
    by_status().having(Order::total.gt(1));
    by_status().order_by(Order::discount.sum().desc());
    by_status().order_by(User::id.asc());
    let five = by_status()
        .with(Order::id.count())
        .with(Order::id.min())
        .with(Order::id.max())
        .with(Order::id.sum())
        .with(Order::id.avg());
    let eight = five
        .with(Order::total.min())
        .with(Order::total.max())
        .with(Order::total.sum());
    eight.with(Order::total.avg());
    orders().with(Order::user).group_by(Order::status);
}

fn main() {}
