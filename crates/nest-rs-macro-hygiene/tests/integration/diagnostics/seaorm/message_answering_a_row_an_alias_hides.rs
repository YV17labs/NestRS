//! A message's reply behind an alias is opened, as a route's answer is.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
    #[sea_orm(table_name = "secrets")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub password_hash: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use nest_rs::ws::{gateway, messages};

type Rows = Option<Vec<secret::Model>>;

#[gateway(path = "/secrets")]
pub struct SecretsGateway;

#[messages]
impl SecretsGateway {
    #[subscribe_message("secret.all")]
    #[public]
    async fn all(&self) -> Rows {
        loop {}
    }
}

fn main() {}
