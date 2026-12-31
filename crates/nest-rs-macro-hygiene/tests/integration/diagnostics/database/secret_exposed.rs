//! A secret and bytes go out nowhere, under an `Option` or a type of the app's too.

use nest_rs::core::Secret;
use nest_rs_orm_macros::{column_type, entity};

#[column_type(Secret<String>)]
pub struct Password(Secret<String>);

impl From<Secret<String>> for Password {
    fn from(held: Secret<String>) -> Self {
        Self(held)
    }
}

#[entity]
pub struct Account {
    #[expose]
    pub id: i64,
    #[expose]
    pub token: Secret<String>,
    #[expose]
    pub old_token: Option<Secret<String>>,
    #[expose]
    pub password: Password,
    #[expose]
    pub picture: Vec<u8>,
}

fn main() {}
