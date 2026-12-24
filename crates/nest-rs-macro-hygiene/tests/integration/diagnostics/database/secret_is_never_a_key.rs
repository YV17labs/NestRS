//! A key closes every order, so it is never a secret, alone or beside another column.

use nest_rs::core::Secret;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Session {
    #[column(key)]
    pub token: Secret<String>,
    pub opened_at: i64,
}

#[entity]
pub struct Device {
    #[column(key)]
    pub user_id: i64,
    #[column(key)]
    pub code: Secret<String>,
}

fn main() {}
