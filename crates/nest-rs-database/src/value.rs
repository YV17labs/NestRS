//! What a column holds: the types a field may have, the database's word for each, and
//! the [`Value`] a statement binds or reads.

use std::cmp::Ordering;
use std::fmt;
use std::mem;
use std::net::IpAddr;

use nest_rs_core::__private::short_type_name;
use nest_rs_core::Secret;
use uuid::Uuid;

use crate::date::Date;
use crate::decimal::Decimal;
use crate::local_date_time::LocalDateTime;
use crate::order::{Nulls, Said, Unsaid};
use crate::sql::quoted;
use crate::time::Time;
use crate::timestamp::Timestamp;

/// A column's type in the database.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SqlType {
    /// `uuid`.
    Uuid,
    /// `text`.
    Text,
    /// `smallint`.
    SmallInt,
    /// `integer`.
    Int,
    /// `bigint`.
    BigInt,
    /// `boolean`.
    Bool,
    /// `timestamptz`.
    Timestamp,
    /// `real`.
    Real,
    /// `double precision`.
    Double,
    /// `inet`.
    Inet,
    /// `numeric`.
    Numeric,
    /// `date`.
    Date,
    /// `time`.
    Time,
    /// `timestamp`, without a zone.
    LocalDateTime,
    /// `bytea`.
    Bytes,
    /// `jsonb`.
    Json,
    /// The app's own type of labels: its name after its schema's, and each label the app
    /// writes.
    Enum(&'static str, &'static [&'static str]),
    /// An array of the type.
    Array(&'static SqlType),
}

impl SqlType {
    /// What a value of it, or a column, is cast to on its way: the driver would ask the
    /// catalog for a type that has no OID of its own.
    pub(crate) const fn cast(self) -> &'static str {
        match self {
            Self::Enum(..) => "::pg_catalog.text",
            Self::Array(Self::Enum(..)) => "::pg_catalog.text[]",
            _ => "",
        }
    }

    /// The app's own type of labels, its own or its items': its name, and its labels.
    pub const fn labelled(self) -> Option<(&'static str, &'static [&'static str])> {
        match self {
            Self::Enum(name, labels) | Self::Array(&Self::Enum(name, labels)) => {
                Some((name, labels))
            }
            _ => None,
        }
    }

    /// Those labels.
    pub(crate) fn labels(self) -> Vec<String> {
        let labels = self.labelled().map_or(&[][..], |(_, labels)| labels);
        labels.iter().map(ToString::to_string).collect()
    }
}

/// The database's word for it.
impl fmt::Display for SqlType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Uuid => "uuid",
            Self::Text => "text",
            Self::SmallInt => "smallint",
            Self::Int => "integer",
            Self::BigInt => "bigint",
            Self::Bool => "boolean",
            Self::Timestamp => "timestamptz",
            Self::Real => "real",
            Self::Double => "double precision",
            Self::Inet => "inet",
            Self::Numeric => "numeric",
            Self::Date => "date",
            Self::Time => "time",
            Self::LocalDateTime => "timestamp",
            Self::Bytes => "bytea",
            Self::Json => "jsonb",
            Self::Enum(name, _) => return f.write_str(&quoted(name)),
            Self::Array(item) => return write!(f, "{item}[]"),
        })
    }
}

/// A type as a statement names it, the server's own by its schema: another role may have left on
/// the app's search path a domain named `text`, whose check is a function (CVE-2018-1058).
pub(crate) struct Named(pub(crate) SqlType);

impl fmt::Display for Named {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            SqlType::Uuid => "pg_catalog.uuid",
            SqlType::Text => "pg_catalog.text",
            SqlType::SmallInt => "pg_catalog.int2",
            SqlType::Int => "pg_catalog.int4",
            SqlType::BigInt => "pg_catalog.int8",
            SqlType::Bool => "pg_catalog.bool",
            SqlType::Timestamp => "pg_catalog.timestamptz",
            SqlType::Real => "pg_catalog.float4",
            SqlType::Double => "pg_catalog.float8",
            SqlType::Inet => "pg_catalog.inet",
            SqlType::Numeric => "pg_catalog.numeric",
            SqlType::Date => "pg_catalog.date",
            SqlType::Time => "pg_catalog.time",
            SqlType::LocalDateTime => "pg_catalog.timestamp",
            SqlType::Bytes => "pg_catalog.bytea",
            SqlType::Json => "pg_catalog.jsonb",
            SqlType::Enum(name, _) => return f.write_str(&quoted(name)),
            SqlType::Array(item) => return write!(f, "{}[]", Self(*item)),
        })
    }
}

/// What a statement binds beside its text, or a row holds. Its `Debug` says its type
/// alone.
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub enum Value {
    /// A null of the type.
    Null(SqlType),
    /// A `uuid`.
    Uuid(Uuid),
    /// A `text`.
    Text(String),
    /// A `smallint`.
    SmallInt(i16),
    /// An `integer`.
    Int(i32),
    /// A `bigint`.
    BigInt(i64),
    /// A `boolean`.
    Bool(bool),
    /// A `timestamptz`.
    Timestamp(Timestamp),
    /// A `real`.
    Real(f32),
    /// A `double precision`.
    Double(f64),
    /// An `inet` of one address.
    Inet(IpAddr),
    /// A `numeric`.
    Numeric(Decimal),
    /// A `date`.
    Date(Date),
    /// A `time`.
    Time(Time),
    /// A `timestamp`, without a zone.
    LocalDateTime(LocalDateTime),
    /// A `bytea`.
    Bytes(Vec<u8>),
    /// A `jsonb`.
    Json(String),
    /// One of the labels of a column of the type.
    Label(SqlType, &'static str),
    /// One array of values of the type: a null among them is a row's, where it is a column of
    /// several.
    List(&'static SqlType, Vec<Value>),
    /// One no column of the type is to be given, and why: its statement is never sent.
    Refused(SqlType, &'static str),
}

impl Value {
    /// Its type.
    pub(crate) fn sql(&self) -> SqlType {
        match self {
            Self::Null(sql) | Self::Label(sql, _) | Self::Refused(sql, _) => *sql,
            Self::Uuid(_) => SqlType::Uuid,
            Self::Text(_) => SqlType::Text,
            Self::SmallInt(_) => SqlType::SmallInt,
            Self::Int(_) => SqlType::Int,
            Self::BigInt(_) => SqlType::BigInt,
            Self::Bool(_) => SqlType::Bool,
            Self::Timestamp(_) => SqlType::Timestamp,
            Self::Real(_) => SqlType::Real,
            Self::Double(_) => SqlType::Double,
            Self::Inet(_) => SqlType::Inet,
            Self::Numeric(_) => SqlType::Numeric,
            Self::Date(_) => SqlType::Date,
            Self::Time(_) => SqlType::Time,
            Self::LocalDateTime(_) => SqlType::LocalDateTime,
            Self::Bytes(_) => SqlType::Bytes,
            Self::Json(_) => SqlType::Json,
            Self::List(item, _) => SqlType::Array(item),
        }
    }

    /// Why no column is to be given it, where none is.
    pub(crate) fn unwritable(&self) -> Option<&'static str> {
        match self {
            Self::Refused(_, why) => Some(why),
            Self::Text(held) if held.contains('\0') => {
                Some("a text holds a NUL, which no column does: refuse it where it comes in")
            }
            Self::Json(held) if holds_a_nul(held) => {
                Some("a document holds a NUL, which no column does: refuse it where it comes in")
            }
            Self::Real(held) if held.is_nan() => Some(NAN),
            Self::Double(held) if held.is_nan() => Some(NAN),
            Self::List(_, held) => held.iter().find_map(Self::unwritable),
            _ => None,
        }
    }

    /// It as a statement writes it out, which one kept in a file does; `None` for a null, and for
    /// one that takes more than a number, a text, a label or a `uuid`.
    pub fn in_sql(&self) -> Option<String> {
        Some(match self {
            held if held.unwritable().is_some() => return None,
            Self::Text(held) => text_in_sql(held),
            Self::Label(_, held) => text_in_sql(held),
            Self::Uuid(held) => text_in_sql(&held.to_string()),
            Self::Bool(held) => held.to_string(),
            Self::SmallInt(held) => held.to_string(),
            Self::Int(held) => held.to_string(),
            Self::BigInt(held) => held.to_string(),
            Self::Numeric(held) => held.to_string(),
            Self::Real(held) if held.is_finite() => format!("{held:?}"),
            Self::Double(held) if held.is_finite() => format!("{held:?}"),
            _ => return None,
        })
    }

    /// Whether the database finds it equal to `other`, neither of them null, where Rust says what it
    /// does: never of a document.
    pub(crate) fn equals(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Label(_, one), Self::Label(_, other)) => Some(one == other),
            (Self::List(_, one), Self::List(_, other)) => {
                let mut items = one.iter().zip(other).map(|(one, other)| one.equals(other));
                let same = items.try_fold(true, |same, item| Some(same && item?))?;
                Some(same && one.len() == other.len())
            }
            (Self::Null(_) | Self::Json(_) | Self::Refused(..), _) => None,
            (Self::Real(_) | Self::Double(_), _) => self.ranks(other).map(Ordering::is_eq),
            _ => (mem::discriminant(self) == mem::discriminant(other)).then(|| self == other),
        }
    }

    /// Where the database orders it beside `other`, neither of them null, where Rust orders it alike:
    /// a number, a date, a time, a `uuid`.
    pub(crate) fn ranks(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Uuid(one), Self::Uuid(other)) => Some(one.cmp(other)),
            (Self::SmallInt(one), Self::SmallInt(other)) => Some(one.cmp(other)),
            (Self::Int(one), Self::Int(other)) => Some(one.cmp(other)),
            (Self::BigInt(one), Self::BigInt(other)) => Some(one.cmp(other)),
            (Self::Real(one), Self::Real(other)) => Some(above_all((*one).into(), (*other).into())),
            (Self::Double(one), Self::Double(other)) => Some(above_all(*one, *other)),
            (Self::Numeric(one), Self::Numeric(other)) => Some(one.cmp(other)),
            (Self::Timestamp(one), Self::Timestamp(other)) => Some(one.cmp(other)),
            (Self::Date(one), Self::Date(other)) => Some(one.cmp(other)),
            (Self::Time(one), Self::Time(other)) => Some(one.cmp(other)),
            (Self::LocalDateTime(one), Self::LocalDateTime(other)) => Some(one.cmp(other)),
            _ => None,
        }
    }

    /// What a column holding it holds, as the end of a sentence: never the value.
    pub(crate) fn kind(&self) -> String {
        match self {
            Self::Null(_) => "null".into(),
            held => held.sql().to_string(),
        }
    }
}

/// Where Postgres orders `one` beside `other`: a NaN above every number, and equal to another.
fn above_all(one: f64, other: f64) -> Ordering {
    let told = one.partial_cmp(&other);
    told.unwrap_or_else(|| one.is_nan().cmp(&other.is_nan()))
}

/// `held` as a statement writes it out, on one line and whatever the server takes a backslash for.
pub fn text_in_sql(held: &str) -> String {
    let quoted = held.replace('\'', "''");
    if !held.contains(|c: char| c == '\\' || c.is_control()) {
        return format!("'{quoted}'");
    }
    let mut escaped = String::new();
    for c in quoted.chars() {
        match c {
            '\\' => escaped.push_str(r"\\"),
            '\n' => escaped.push_str(r"\n"),
            c if c.is_control() => escaped.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => escaped.push(c),
        }
    }
    format!("E'{escaped}'")
}

const NAN: &str = "a number is a NaN, which Postgres finds equal to itself and Rust does not: \
                   refuse it where it comes in";

/// Whether a text of the document `json` holds a NUL, which it writes as an escape.
fn holds_a_nul(json: &str) -> bool {
    let mut left = json;
    while let Some((_, escaped)) = left.split_once('\\') {
        if escaped.starts_with("u0000") {
            return true;
        }
        let mut letters = escaped.chars();
        letters.next();
        left = letters.as_str();
    }
    false
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.sql())
    }
}

/// A value one column holds, never null.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no column type",
    label = "nothing says how it is stored",
    note = "a duration is its milliseconds, in an `i64` named for them, `timeout_ms`; Postgres has no unsigned integer: store an `i64`, or a `#[column_type(i64)] struct Votes(i64)` whose `TryFrom<i64>` refuses a negative"
)]
pub trait Scalar: Sized + Clone + Send + Sync + 'static {
    /// Its type in the database.
    const SQL: SqlType;

    /// The value a statement binds.
    fn into_value(self) -> Value;

    /// The value read, or what its column holds in its place, as the end of a sentence:
    /// never the value.
    fn from_value(value: Value) -> Result<Self, String>;
}

/// What is given as itself, and not item by item as a list is.
pub trait Whole: ColumnType {}

/// A value the database finds equal to another where Rust does: every one but a document.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is not compared whole",
    note = "two documents the database finds equal may be two values here: ask one of its paths, `.path(\"theme\").eq(...)`"
)]
pub trait Equal: Scalar {}

/// What an array holds, and a list of values to compare with.
#[diagnostic::on_unimplemented(
    message = "a list holds no `{Self}`",
    note = "it holds values of one column each: no `Option`, no other list, no document"
)]
pub trait Listed: Equal {}

/// An array of values.
pub trait Array: Scalar {
    /// What each of them is.
    type Item: Listed;
}

/// A text, which a part of is looked for.
pub trait Textual: Scalar {}

impl Textual for String {}

/// A value told by its place in a list or in a key: every one but a `Secret`.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is compared for equality alone",
    label = "an order of it would tell it letter by letter",
    note = "ask `.eq(...)`, `.is_in(...)` or `.is_null()`"
)]
pub trait Ordered: Listed {}

/// A value past another or before it, here as in the database.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` has no order to compare by",
    note = "an enum says its order where it is asked, `.in_order_of([Status::Open, Status::Closed])`",
    note = "a secret has none, since an order would tell it letter by letter: ask `.eq(...)` or `.is_in(...)`"
)]
pub trait Ranked: Ordered {}

/// A number, which the database adds to, takes from and multiplies.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is not computed with",
    note = "`+`, `-` and `*` take a number: write anything else with `expression!`"
)]
pub trait Numeric: Ranked {}

macro_rules! numbers {
    ($($rust:ty),+) => {$(impl Numeric for $rust {})+};
}

numbers!(i8, i16, i32, i64, f32, f64, Decimal);

/// What one column holds: a scalar, or an `Option` of one where it may be null.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not the type of one column",
    note = "a `#[column_group]` stands over several: name one of its members, `Customer::shipping.city`, and nest no group in a group",
    note = "a duration is its milliseconds, in an `i64` named for them, `timeout_ms`; Postgres has no unsigned integer: store an `i64`, or a `#[column_type(i64)] struct Votes(i64)` whose `TryFrom<i64>` refuses a negative"
)]
pub trait ColumnType: Sized + Clone + Send + Sync + 'static {
    /// The value, where it is not null.
    type Scalar: Scalar;
    /// Whether the column may be null.
    const NULLABLE: bool;
    /// Whether an order of it needs to say where its nulls go.
    type Nulls: Nulls;
    /// The same of one computed where there may be no row.
    type OfNoRow: Nulls;

    /// The value a statement binds.
    fn into_value(self) -> Value;

    /// The value read, or what its column holds in its place, as the end of a sentence:
    /// never the value.
    fn from_value(value: Value) -> Result<Self, String>;
}

macro_rules! scalars {
    ($($rust:ty => $sql:ident),* $(,)?) => {$(
        impl Scalar for $rust {
            const SQL: SqlType = SqlType::$sql;

            fn into_value(self) -> Value {
                Value::$sql(self.into())
            }

            fn from_value(value: Value) -> Result<Self, String> {
                match value {
                    Value::$sql(held) => Self::try_from(held).ok().ok_or_else(is_no::<Self>),
                    other => Err(other.kind()),
                }
            }
        }

        impl Whole for $rust {}
        impl Equal for $rust {}
        impl Listed for $rust {}
        impl Ordered for $rust {}
        impl Ranked for $rust {}
    )*};
}

scalars! {
    Uuid => Uuid,
    String => Text,
    i8 => SmallInt,
    i16 => SmallInt,
    i32 => Int,
    i64 => BigInt,
    bool => Bool,
    Timestamp => Timestamp,
    f32 => Real,
    f64 => Double,
    IpAddr => Inet,
    Vec<u8> => Bytes,
    Decimal => Numeric,
    Date => Date,
    Time => Time,
    LocalDateTime => LocalDateTime,
}

/// That a column holds a value of its type which is no `T`: never the value.
pub fn is_no<T>() -> String {
    format!("one that is no `{}`", short_type_name::<T>())
}

impl Scalar for Secret<String> {
    const SQL: SqlType = SqlType::Text;

    fn into_value(self) -> Value {
        Value::Text(self.expose_secret().clone())
    }

    fn from_value(value: Value) -> Result<Self, String> {
        <String as Scalar>::from_value(value).map(Self::new)
    }
}

impl Whole for Secret<String> {}
impl Equal for Secret<String> {}
impl Listed for Secret<String> {}

impl<T: Listed> Scalar for Vec<T> {
    const SQL: SqlType = SqlType::Array(&T::SQL);

    fn into_value(self) -> Value {
        let items = self.into_iter().map(Scalar::into_value);
        Value::List(&T::SQL, items.collect())
    }

    fn from_value(value: Value) -> Result<Self, String> {
        match value {
            Value::List(_, items) => items.into_iter().map(Scalar::from_value).collect(),
            other => Err(other.kind()),
        }
    }
}

impl<T: Listed> Equal for Vec<T> {}

impl<T: Listed> Array for Vec<T> {
    type Item = T;
}

#[diagnostic::do_not_recommend]
impl<T: Scalar> Whole for Option<T> {}

#[diagnostic::do_not_recommend]
impl<T: Scalar> ColumnType for T {
    type Scalar = T;
    const NULLABLE: bool = false;
    type Nulls = Said;
    type OfNoRow = Said;

    fn into_value(self) -> Value {
        Scalar::into_value(self)
    }

    fn from_value(value: Value) -> Result<Self, String> {
        Scalar::from_value(value)
    }
}

#[diagnostic::do_not_recommend]
impl<T: Scalar> ColumnType for Option<T> {
    type Scalar = T;
    const NULLABLE: bool = true;
    type Nulls = Unsaid;
    type OfNoRow = Unsaid;

    fn into_value(self) -> Value {
        self.map_or(Value::Null(T::SQL), Scalar::into_value)
    }

    fn from_value(value: Value) -> Result<Self, String> {
        match value {
            Value::Null(_) => Ok(None),
            held => <T as Scalar>::from_value(held).map(Some),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_no_column_gives_back_is_unwritable_alone_or_in_a_list() {
        let document = |text: &str| Value::Json(text.into());
        for value in [
            Value::Text("a\0".into()),
            Value::Real(f32::NAN),
            Value::Double(f64::NAN),
            Value::List(&SqlType::Double, vec![Value::Double(f64::NAN)]),
            Value::Refused(SqlType::Json, "no JSON form"),
            document(r#"{"a":"\u0000"}"#),
            document(r#"["\\\u0000"]"#),
        ] {
            assert!(value.unwritable().is_some(), "{value:?}");
        }
        assert_eq!(document(r#"["\\u0000"]"#).unwritable(), None);
    }
}
