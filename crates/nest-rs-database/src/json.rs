//! [`Json`] — a value kept as a document.

use std::borrow::Cow;
use std::ops::Deref;

use nest_rs_core::__private::reveal_secrets;
use nest_rs_core::__private::rules::{Rules, Through};
use nest_rs_core::__private::validator::ValidationErrors;
use nest_rs_core::DecodeError;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::finite::Finite;
use crate::stored_as::StoredAs;
use crate::value::{Scalar, SqlType, Value, Whole, is_no};

/// Why a value is no document.
const NO_JSON: &str = "a value has no JSON form a row gives back: a NaN, an infinity, a document \
                       nested past 127 levels, or one its type refuses to write";

/// Why a document is not sent: a path of it asks for an order as it asks for the rest.
const SECRET: &str = "a document holds a `Secret`, which one of its paths would tell letter by \
                      letter: keep it in a column of its own";

/// The document holding `value`, which `within` writes the rest of. serde_json writes a NaN
/// and an infinity as it writes nothing, `null`, and what is nested past what it reads.
pub(crate) fn document(value: &impl Serialize, within: impl FnOnce(String) -> String) -> Value {
    let held = |text: &String| {
        (!text.contains("null") || value.serialize(Finite).is_ok())
            && (text.matches(['[', '{']).count() < 128
                || serde_json::from_str::<serde_json::Value>(text).is_ok())
    };
    let text = serde_json::to_string(value).ok().filter(held);
    text.map_or(Value::Refused(SqlType::Json, NO_JSON), |text| {
        Value::Json(within(text))
    })
}

/// `value` as a column keeps it, whole or at a place of a document.
pub(crate) fn kept(value: &impl Serialize) -> Value {
    let (written, secret) = reveal_secrets(|| document(value, |text| text));
    if secret {
        return Value::Refused(SqlType::Json, SECRET);
    }
    written
}

/// Whether a `jsonb` holds the two texts alike: whatever the order of their keys, and each number for
/// what it counts.
pub(crate) fn is_one_document(one: &str, other: &str) -> bool {
    let read = |text| serde_json::from_str::<serde_json::Value>(&exact(text)).ok();
    one == other || read(one).is_some_and(|one| read(other) == Some(one))
}

/// The document of `text`, each number a text of what it counts, which a float would round, and told
/// from the texts it holds.
fn exact(text: &str) -> String {
    let mut told = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| matches!(c, '"' | '-' | '0'..='9')) {
        let (before, from) = rest.split_at(at);
        told.push_str(before);
        rest = if let Some(from) = from.strip_prefix('"') {
            let mut escaped = false;
            let past = |c: char| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            };
            let ends = from.find(past).map_or(from.len(), |at| at + 1);
            told.push_str("\"t");
            told.push_str(&from[..ends]);
            &from[ends..]
        } else {
            let past = |c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E');
            let (number, rest) = from.split_at(from.find(past).unwrap_or(from.len()));
            told.push_str(&format!("\"n{}\"", counted(number)));
            rest
        };
    }
    told.push_str(rest);
    told
}

/// What `number` counts, written in one way.
fn counted(number: &str) -> String {
    let (held, power) = number.split_once(['e', 'E']).unwrap_or((number, "0"));
    let (sign, held) = match held.strip_prefix('-') {
        Some(held) => ("-", held),
        None => ("", held),
    };
    let (whole, part) = held.split_once('.').unwrap_or((held, ""));
    let digits = format!("{whole}{part}");
    let told = digits.trim_end_matches('0');
    match (told.trim_start_matches('0'), power.parse::<i32>()) {
        ("", _) => "0".to_owned(),
        (_, Err(_)) => number.to_owned(),
        (told_by, Ok(power)) => {
            let power = i64::from(power) + (digits.len() - told.len()) as i64 - part.len() as i64;
            format!("{sign}{told_by}e{power}")
        }
    }
}

/// A `T` in a `jsonb`, read and written by its serde.
///
/// A condition asks one of its paths, never the whole of it: the database drops the order
/// of a document's keys and compares its numbers as numbers.
///
/// One holding a `Secret` is read and never sent, since a path of it would tell the secret
/// letter by letter: it takes a column of its own. A number no `i64`, `u64` nor `f64` holds
/// is rounded, as serde_json reads it: keep it as a `Decimal`, which is a text there.
///
/// ```
/// use nest_rs_database::__private::Json;
/// use nest_rs_orm::__private::Repo;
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
/// let users = Repo::<User>::unscoped().filter(dark & few).statement().unwrap();
/// assert!(users.text().contains(r#"t1."preferences" OPERATOR(pg_catalog.@>) ($1::pg_catalog.jsonb)"#));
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

/// Held to the rules of the value it keeps.
#[diagnostic::do_not_recommend]
impl<T: Rules<Reach>, Reach> Rules<Through<Reach>> for Json<T> {
    fn check(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(&self.0)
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
        kept(&self.0)
    }

    fn from_value(value: Value) -> Result<Self, String> {
        let text = match value {
            Value::Json(text) => text,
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
    use nest_rs_core::__private::rules::{HeldRules, HeldRun as _};
    use nest_rs_core::__private::validator::Validate;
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
        let read = Json::<Webhook>::from_value(Value::Json(document.into()));
        let Json(held) = read.expect("a webhook");
        let key = held.key.as_ref().expect("its key");
        assert_eq!(key.expose_secret(), "k3y");

        let none = Webhook {
            key: None,
            ..held.clone()
        };
        let refused = Value::Refused(SqlType::Json, SECRET);
        assert_eq!(Scalar::into_value(Json(held)), refused);
        let whole = r#"{"url":"https://a.b","key":null}"#;
        assert_eq!(Scalar::into_value(Json(none)), Value::Json(whole.into()));
    }

    #[test]
    fn a_document_is_held_to_the_rules_of_the_value_it_keeps() {
        struct Country(&'static str);
        impl Validate for Country {
            fn validate(&self) -> Result<(), ValidationErrors> {
                match self.0.len() {
                    2 => Ok(()),
                    _ => Err(ValidationErrors::new()),
                }
            }
        }
        let held = |country| {
            let kept = Json(Some(Country(country)));
            (&HeldRules::<_, true, false>(&kept)).__nestrs_run()
        };
        assert!(held("FRA").is_err());
        assert!(held("FR").is_ok());
    }

    #[test]
    fn a_float_reads_back_as_itself() {
        let held = Json(51.248178375505404_f64);
        assert_eq!(Json::from_value(Scalar::into_value(held.clone())), Ok(held));
    }

    #[test]
    fn a_document_is_one_however_it_is_written() {
        for (one, other) in [
            (r#"{"a":1,"b":[["z",1]]}"#, r#"{"b": [["z", 1]], "a": 1}"#),
            ("[1.50,-0.0,100,0.001]", "[1.5, 0, 1e2, 1E-3]"),
            (r#"{"a":1,"a":2}"#, r#"{"a": 2}"#),
            (r#""\u00e9\\\"1""#, r#""é\\\"1""#),
            ("1e300", &format!("1{}", "0".repeat(300))),
        ] {
            assert!(is_one_document(one, other), "{one} {other}");
        }
        let (most, less) = (u128::MAX.to_string(), (u128::MAX - 1).to_string());
        for (one, other) in [
            (most.as_str(), less.as_str()),
            ("1", "-1"),
            ("10", "1"),
            ("0.1", "0.01"),
            ("1", r#""1""#),
            (r#""1e0""#, r#""1.0""#),
            (r#""n1e0""#, "1"),
            ("[1,2]", "[2,1]"),
            (r#"{"a":null}"#, "{}"),
            (r#"{"a\\":1}"#, r#"{"a\\":2}"#),
            ("1e99999999999", "1e99999999998"),
        ] {
            assert!(!is_one_document(one, other), "{one} {other}");
        }
    }
}
