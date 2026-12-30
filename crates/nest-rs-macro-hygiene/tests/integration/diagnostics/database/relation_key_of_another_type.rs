//! A relation's key holds what the row it points to is found by, and that row is an
//! entity's.

use nest_rs::database::__private::BelongsTo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    pub id: i64,
    #[column(unique)]
    pub code: String,
}

pub struct Account;

#[entity]
pub struct Post {
    pub id: i64,
    pub author_id: Option<i32>,
    pub author: BelongsTo<User>,
    pub account_id: i64,
    pub account: BelongsTo<Account>,
    pub editor_id: i64,
    #[relation(to = code)]
    pub editor: BelongsTo<User>,
}

fn main() {}
