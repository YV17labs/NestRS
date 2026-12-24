//! [`Json`] — a value kept as a document.

use std::ops::Deref;

use nest_rs_core::DecodeError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::stored_as::StoredAs;
use crate::value::{Scalar, SqlType, Value, Whole, is_no};

/// A `T` in a `jsonb`, read and written by its serde.
///
/// A condition asks one of its paths, never the whole of it: the database drops the order
/// of a document's keys and compares its numbers as numbers.
///
/// ```
/// use nest_rs_database::__private::{Json, Select};
/// use nest_rs_orm_macros::entity;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Clone, Debug, Serialize, Deserialize)]
/// struct Preferences {
///     theme: String,
///     retries: i32,
/// }
///
/// #[entity]
/// struct User {
///     id: i64,
///     preferences: Json<Preferences>,
///     /// A shape that is another's to decide.
///     received: Json<serde_json::Value>,
/// }
///
/// let dark = User::preferences.path("theme").eq("dark");
/// let few = User::preferences.path("retries").lt(3);
/// let users = Select::<User>::unscoped().filter(dark & few).statement();
/// assert!(users.text().contains(r#"t1."preferences" @> ($1::jsonb)"#));
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Json<T>(pub T);

impl<T> Deref for Json<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> Scalar for Json<T>
where
    T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
{
    const SQL: SqlType = SqlType::Json;

    fn into_value(self) -> Value {
        Value::Json(serde_json::to_string(&self.0).ok())
    }

    fn from_value(value: Value) -> Result<Self, String> {
        let text = match value {
            Value::Json(Some(text)) => text,
            other => return Err(other.kind()),
        };
        serde_json::from_str(&text).map(Self).map_err(|error| {
            let again = &mut serde_json::Deserializer::from_str(&text);
            let report = DecodeError::new(&error).located::<T, _>(again);
            let path = report.path().map(|path| format!("`{path}`: "));
            format!("{}: {}{report}", is_no::<T>(), path.unwrap_or_default())
        })
    }
}

impl<T> Whole for Json<T> where Self: Scalar {}

/// A document, which a path is asked of.
pub trait Document: Scalar {}

impl<T> Document for Json<T> where Self: Scalar {}

#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: Document>> Document for S {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_reads_back_as_itself() {
        let held = Json(51.248178375505404_f64);
        assert_eq!(Json::from_value(Scalar::into_value(held.clone())), Ok(held));
    }
}
