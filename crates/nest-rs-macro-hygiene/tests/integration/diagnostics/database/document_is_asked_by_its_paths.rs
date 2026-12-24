//! A document is never compared whole, ordered nor listed: a condition asks one of its
//! paths, written in the source.

use nest_rs::database::__private::Json;
use nest_rs_orm_macros::entity;
use serde_json::Value;

#[entity]
pub struct User {
    pub id: i64,
    pub preferences: Json<Value>,
}

#[entity]
pub struct Journal {
    pub id: i64,
    pub entries: Vec<Json<Value>>,
}

pub struct Theme;

fn main() {
    let _ = User::preferences.eq(Json(Value::Null));
    let _ = User::preferences.is_in([Json(Value::Null)]);
    let _ = User::preferences.asc();
    let _ = User::preferences.path("theme").eq(Theme);
    let _ = User::preferences.path("amount").gt("9.99");
    let _ = User::preferences.path("theme").ne("dark");
    let _ = User::preferences.path(String::from("theme"));
}
