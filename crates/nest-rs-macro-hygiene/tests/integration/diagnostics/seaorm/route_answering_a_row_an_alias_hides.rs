//! A row crosses no wire behind an alias either, whatever the alias takes: the probe opens
//! the type an answer resolves to.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(
        Clone,
        Debug,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        DeriveEntityModel,
        serde::Serialize,
        nest_rs::http::schemars::JsonSchema,
    )]
    #[schemars(crate = "nest_rs::http::schemars")]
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

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet, LinkedList};

use nest_rs::http::{Created, HttpError, Json, Paginated, controller, routes};

type Rows = Vec<secret::Model>;

type Page = Paginated<Json<Rows>>;

type Answer<T> = Result<Created<Json<Vec<(T, secret::Model)>>>, HttpError>;

type Counted = (Vec<secret::Model>, u64);

type Ordered = BTreeSet<secret::Model>;

type Distinct = HashSet<secret::Model>;

type Linked = LinkedList<secret::Model>;

type Lent<'a> = Cow<'a, [secret::Model]>;

#[controller(path = "/secrets")]
pub struct SecretsController;

#[routes]
impl SecretsController {
    #[get("/all")]
    #[public]
    fn all(&self) -> Json<Rows> {
        loop {}
    }

    #[get("/page")]
    #[public]
    fn page(&self) -> Page {
        loop {}
    }

    #[post("/")]
    #[public]
    async fn create(&self) -> Answer<String> {
        loop {}
    }

    #[get("/counted")]
    #[public]
    fn counted(&self) -> Json<Counted> {
        loop {}
    }

    #[get("/ordered")]
    #[public]
    fn ordered(&self) -> Json<Ordered> {
        loop {}
    }

    #[get("/distinct")]
    #[public]
    fn distinct(&self) -> Json<Distinct> {
        loop {}
    }

    #[get("/linked")]
    #[public]
    fn linked(&self) -> Json<Linked> {
        loop {}
    }

    #[get("/lent")]
    #[public]
    fn lent(&self) -> Json<Lent<'_>> {
        loop {}
    }
}

fn main() {}
