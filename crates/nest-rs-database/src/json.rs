//! [`Json`] — a value kept as a document.

use std::borrow::Cow;
use std::ops::Deref;

use nest_rs_core::__private::reveal_secrets;
use nest_rs_core::DecodeError;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::finite::Finite;
use crate::stored_as::StoredAs;
use crate::value::{Scalar, SqlType, Value, Whole, is_no};

/// Why a value is no document.
const NO_JSON: &str =
    "a value has no JSON form: a NaN, an infinity, or a document its type refuses to write";

/// Why a document is not sent: a path of it asks for an order as it asks for the rest.
const SECRET: &str = "a document holds a `Secret`, which one of its paths would tell letter by \
                      letter: keep it in a column of its own";

/// `value` as a document holds it, or why none does. serde_json writes a NaN and an infinity
/// as it writes nothing: `null`.
pub(crate) fn written(value: &impl Serialize) -> Result<String, &'static str> {
    let text = serde_json::to_string(value).ok();
    let held = |text: &String| !text.contains("null") || value.serialize(Finite).is_ok();
    text.filter(held).ok_or(NO_JSON)
}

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

// By hand: a derive would carry this rustdoc into every document.
impl<T: JsonSchema> JsonSchema for Json<T> {
    fn inline_schema() -> bool {
        T::inline_schema()
    }

    fn schema_name() -> Cow<'static, str> {
        T::schema_name()
    }

    fn schema_id() -> Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

impl<T> Scalar for Json<T>
where
    T: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
{
    const SQL: SqlType = SqlType::Json;

    fn into_value(self) -> Value {
        let (written, secret) = reveal_secrets(|| written(&self.0));
        Value::Json(if secret { Err(SECRET) } else { written })
    }

    fn from_value(value: Value) -> Result<Self, String> {
        let text = match value {
            Value::Json(Ok(text)) => text,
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
    use nest_rs_core::Secret;

    use super::*;

    #[test]
    fn a_secret_in_a_document_is_read_and_never_written() {
        #[derive(Clone, Serialize, Deserialize)]
        struct Webhook {
            url: String,
            key: Option<Secret<String>>,
        }

        let document = r#"{"url":"https://a.b","key":"k3y"}"#;
        let read = Json::<Webhook>::from_value(Value::Json(Ok(document.into())));
        let Json(held) = read.expect("a webhook");
        let key = held.key.as_ref().expect("its key");
        assert_eq!(key.expose_secret(), "k3y");

        let none = Webhook {
            key: None,
            ..held.clone()
        };
        let written = |held| match Scalar::into_value(Json(held)) {
            Value::Json(written) => written,
            other => panic!("{other:?} is no document"),
        };
        assert_eq!(written(held), Err(SECRET));
        let whole = r#"{"url":"https://a.b","key":null}"#;
        assert_eq!(written(none), Ok(whole.into()));
    }

    #[test]
    fn a_float_reads_back_as_itself() {
        let held = Json(51.248178375505404_f64);
        assert_eq!(Json::from_value(Scalar::into_value(held.clone())), Ok(held));
    }
}
