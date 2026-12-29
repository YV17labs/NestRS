//! [`JsonPath`] — one place in a document, which a condition asks.

use std::marker::PhantomData;

use serde::Serialize;

use crate::changeset::Changeset;
use crate::column::Column;
use crate::comparison::Given;
use crate::condition::{Condition, Node, Unequal};
use crate::expression::{Expr, Expression};
use crate::json::{self, Document};
use crate::settable::Settable;
use crate::sql::operator;
use crate::value::{ColumnType, Scalar, Value};

/// The keys leading to a place in a document, each written in the source.
///
/// One names a key at least.
///
/// ```compile_fail,E0080
/// use nest_rs_database::__private::JsonKeys;
///
/// let none = JsonKeys::keys([]);
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no path",
    note = "a path is written in the source: `path(\"notifications.email\")`, or `path([\"a.b\", \"c\"])` where a key holds a dot"
)]
pub trait JsonKeys {
    /// They, from the outermost in.
    fn keys(self) -> Vec<&'static str>;
}

impl JsonKeys for &'static str {
    fn keys(self) -> Vec<&'static str> {
        self.split('.').collect()
    }
}

impl<const N: usize> JsonKeys for [&'static str; N] {
    fn keys(self) -> Vec<&'static str> {
        const { assert!(N > 0, "a path names one key at least") }
        self.to_vec()
    }
}

/// A value a place in a document is compared with.
#[diagnostic::on_unimplemented(
    message = "a path is not compared with a `{Self}`",
    note = "it is compared with a text, a `bool`, or a number of the type the document holds"
)]
pub trait InDocument: Serialize {}

/// A number a place in a document is past or before.
#[diagnostic::on_unimplemented(
    message = "a path is past or before a number, and this is a `{Self}`",
    note = "a decimal and a date are texts in a document, which tell their order letter by letter: write `expression!(\"({{User::settings}} ->> 'price')::numeric\" as Option<Decimal>)`, and compare it"
)]
pub trait NumberInDocument: InDocument {}

macro_rules! in_document {
    ($trait:ident: $($rust:ty),+) => {$(impl $trait for $rust {})+};
}

in_document!(InDocument: bool, i8, i16, i32, i64, f32, f64, &str, &&str, String, &String);
in_document!(NumberInDocument: i8, i16, i32, i64, f32, f64);

/// The place `path` names in a document of `E`, a column or an expression `D`. Every condition
/// on it is true or false: one of a document where nothing stands there, or a value of another
/// type, is false, and a null document holds nothing.
///
/// An update sets it to whatever serde writes, the rest of the document kept, and makes the
/// objects leading to it where a null or nothing stands. The path is not checked against the document's
/// type, but the row the update leaves is: one that no longer reads is not kept.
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
/// }
///
/// #[entity]
/// struct Reader {
///     id: i64,
///     preferences: Json<Preferences>,
/// }
///
/// let dark = Repo::<Reader>::unscoped().update(7).set(Reader::preferences.path("theme"), "dark");
/// ```
pub struct JsonPath<E, D> {
    document: D,
    /// Whether it may be null.
    nullable: bool,
    keys: Vec<&'static str>,
    of: PhantomData<fn() -> E>,
}

impl<E, T, V: Serialize> Settable<E, E, V, V> for JsonPath<E, Column<E, T>> {
    fn set(self, value: V, changes: &mut Changeset) {
        changes.put_at(self.document.name, self.keys, json::kept(&value));
    }
}

/// `key` as a document writes it, between its quotes.
fn quoted(key: &str) -> String {
    serde_json::Value::from(key).to_string()
}

impl<E, D: Into<Expr>> JsonPath<E, D> {
    /// It is `value`. There is no `ne`: `!path.eq(value)` counts what holds nothing there, a
    /// null document among them.
    pub fn eq(self, value: impl InDocument) -> Condition<E> {
        self.holds(&value, |value| value)
    }

    #[doc(hidden)]
    pub fn ne<V>(self, _: V) -> Condition<E>
    where
        Self: Unequal<E>,
    {
        self.unequal()
    }

    /// It is an array, and `value` one of its items.
    pub fn contains(self, value: impl InDocument) -> Condition<E> {
        self.holds(&value, |value| format!("[{value}]"))
    }

    /// It is past `value`.
    pub fn gt(self, value: impl NumberInDocument) -> Condition<E> {
        self.ordered(">", &value)
    }

    /// It is `value` or past it.
    pub fn gte(self, value: impl NumberInDocument) -> Condition<E> {
        self.ordered(">=", &value)
    }

    /// It is before `value`.
    pub fn lt(self, value: impl NumberInDocument) -> Condition<E> {
        self.ordered("<", &value)
    }

    /// It is `value` or before it.
    pub fn lte(self, value: impl NumberInDocument) -> Condition<E> {
        self.ordered("<=", &value)
    }

    /// How many items the array there holds; null where none stands there.
    pub fn len(self) -> Expression<E, Option<i32>> {
        let path = Value::Text(format!("strict $.{}.size()", self.joined()));
        Expression::new(Expr::Written(
            &[
                "pg_catalog.jsonb_path_query_first(",
                ", ",
                "::pg_catalog.jsonpath, '{}', true)::pg_catalog.int4",
            ],
            vec![self.document.into(), Expr::Value(path)],
        ))
    }

    /// Its keys, as a path of the database's writes them.
    fn joined(&self) -> String {
        let keys: Vec<String> = self.keys.iter().map(|key| quoted(key)).collect();
        keys.join(".")
    }

    /// That the document holds there what `within` writes of `value`.
    fn holds(self, value: &impl InDocument, within: fn(String) -> String) -> Condition<E> {
        let keys = self.keys.iter().rev().map(|key| quoted(key));
        let held = json::document(value, |value| {
            keys.fold(within(value), |held, key| format!("{{{key}:{held}}}"))
        });
        let document: Expr = self.document.into();
        let slots = vec![document.clone(), Expr::Value(held)];
        let holds = Condition::new(Node::Sure(&["", operator!("@>"), ""], slots));
        holds.false_of_a_null(document, self.nullable)
    }

    /// Strict, or an array standing there would answer by any of its items.
    fn ordered(self, op: &str, value: &impl NumberInDocument) -> Condition<E> {
        let path = format!("strict $ ? (@.{} {op} $v)", self.joined());
        let vars = json::document(value, |value| format!(r#"{{"v":{value}}}"#));
        let document: Expr = self.document.into();
        let past = Condition::new(Node::Sure(
            &[
                "pg_catalog.jsonb_path_exists(",
                ", ",
                "::pg_catalog.jsonpath, ",
                ")",
            ],
            vec![
                document.clone(),
                Expr::Value(Value::Text(path)),
                Expr::Value(vars),
            ],
        ));
        past.false_of_a_null(document, self.nullable)
    }
}

macro_rules! documents {
    ($($of:ident),+) => {$(
        impl<E, T: ColumnType<Scalar: Document>> $of<E, T> {
            /// The place `keys` leads to: `path("notifications.email")`, or
            /// `path(["a.b", "c"])` where a key holds a dot.
            pub fn path(self, keys: impl JsonKeys) -> JsonPath<E, Self> {
                JsonPath {
                    document: self,
                    nullable: T::NULLABLE,
                    keys: keys.keys(),
                    of: PhantomData,
                }
            }

            /// It is an object holding `key`, whatever stands there: an array and a text hold
            /// none.
            pub fn has_key(self, key: impl Given<String>) -> Condition<E> {
                let key = Expr::Value(Scalar::into_value(key.given()));
                let document: Expr = self.into();
                // `?` is true too of an array holding the text, and of a document that is it.
                let texts = &[
                    "",
                    operator!("?"),
                    " AND pg_catalog.jsonb_typeof(",
                    concat!(")", operator!("="), "'object'"),
                ];
                let slots = vec![document.clone(), key, document.clone()];
                let has = Condition::new(Node::Sure(texts, slots));
                has.false_of_a_null(document, T::NULLABLE)
            }
        }
    )+};
}

documents!(Column, Expression);
