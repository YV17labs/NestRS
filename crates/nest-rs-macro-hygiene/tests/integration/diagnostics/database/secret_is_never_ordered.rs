//! A secret is compared for equality alone: an order of it, or a search in it, would tell it
//! letter by letter.

use nest_rs::core::Secret;
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    pub id: i64,
    pub token: Secret<String>,
    pub reset: Option<Secret<String>>,
}

fn probe() -> Secret<String> {
    Secret::from("a")
}

fn main() {
    let _ = User::token.eq(probe()) | User::token.is_in([probe()]) | User::reset.is_null();
    let _ = User::token.gt(probe());
    let _ = User::token.within(probe()..);
    let _ = User::reset.asc();
    let _ = User::token.in_order_of([probe()]);
    let _ = User::token.contains("a");
    let _ = User::token.gte(probe());
    let _ = User::token.lt(probe());
    let _ = User::token.lte(probe());
    let _ = User::token.desc();
}
