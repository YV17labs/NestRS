//! [`Entity`] — a struct whose fields are a table's columns, and all it says of them.

use std::fmt;

use crate::engine_error::{EngineError, ErrorClass};
use crate::relation::RelationInfo;
use crate::row_reader::RowReader;
use crate::table::Table;
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, Ordered, Scalar, SqlType, Value};

/// A row of a table, declared by `#[entity]`.
///
/// ```
/// use nest_rs_database::__private::Entity;
/// use nest_rs_orm_macros::entity;
///
/// #[entity(table = "billing.invoice")]
/// pub struct Invoice {
///     pub id: i64,
///     #[column(name = "ref")]
///     pub reference: String,
///     pub note: Option<String>,
/// }
///
/// let invoice = Invoice::info();
/// assert_eq!(invoice.table.to_string(), "billing.invoice");
/// assert_eq!(invoice.columns[1].name, "ref");
/// assert!(invoice.columns[2].nullable);
/// assert_eq!(invoice.key, [0]);
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no entity",
    note = "write `#[entity]` on the struct: each field is a column"
)]
pub trait Entity: Sized + Send + Sync + 'static {
    /// The value a row is found by: its key's column, or a tuple of them.
    type Key: KeyValue;

    /// All the entity says of its table.
    fn info() -> &'static EntityInfo;

    /// The next row of `row`, its columns in the order of the fields.
    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError>;
}

/// All an entity says of its table.
#[derive(Debug)]
pub struct EntityInfo {
    /// The struct's name.
    pub name: &'static str,
    /// The table its rows stand in.
    pub table: Table,
    /// Its columns, in the order of its fields.
    pub columns: &'static [ColumnInfo],
    /// The places of the key's columns among `columns`.
    pub key: &'static [usize],
    /// The place of `deleted_at`, where a deleted row stays and is no longer read.
    pub deleted_at: Option<usize>,
    /// Its indexes but its key's and its relations' keys': its columns' in their order,
    /// then its lists' as written.
    pub indexes: &'static [IndexInfo],
    /// Its relations, in the order of its fields.
    pub relations: &'static [RelationInfo],
}

impl EntityInfo {
    /// That the column at `place` holds what its field does not read: never the value.
    pub(crate) fn unreadable(&self, place: usize, holds: impl fmt::Display) -> EngineError {
        let (entity, ColumnInfo { field, sql, .. }) = (self.name, &self.columns[place]);
        EngineError::met(
            ErrorClass::Unreadable,
            format!("`{entity}.{field}` reads {sql}, and its column holds {holds}"),
        )
    }
}

/// What an entity says of one index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexInfo {
    /// The places of its columns, in its order.
    pub columns: &'static [usize],
    /// Whether no two live rows hold the same values.
    pub unique: bool,
}

/// What an entity says of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    /// The field it is read into.
    pub field: &'static str,
    /// Its name in the table.
    pub name: &'static str,
    /// Its type.
    pub sql: SqlType,
    /// Whether it may be null.
    pub nullable: bool,
    /// Whether the database computes it, so that it is read and never written.
    pub generated: bool,
}

impl ColumnInfo {
    /// The column `name`, read into `field`, which holds what `held` says.
    pub const fn of<T>(field: &'static str, name: &'static str, held: &Held<T>) -> Self {
        Self {
            field,
            name,
            sql: held.sql,
            nullable: held.nullable,
            generated: false,
        }
    }

    /// The same column, computed by the database.
    pub const fn generated(self) -> Self {
        Self {
            generated: true,
            ..self
        }
    }
}

/// What a field of type `T` holds.
pub struct Held<T> {
    sql: SqlType,
    nullable: bool,
    pub(crate) read: fn(Value) -> Result<T, String>,
}

/// What a field of type `T` holds, once `T` is known to be a column's type. It is asked here
/// alone, so that a field of another type is told so once.
pub const fn held<T: ColumnType>() -> Held<T> {
    Held {
        sql: <T::Scalar as Scalar>::SQL,
        nullable: T::NULLABLE,
        read: T::from_value,
    }
}

/// `place`, once the column there is known to hold when its row was deleted.
pub const fn stamp<T: Stamp>(place: usize) -> usize {
    place
}

/// What `deleted_at` holds.
#[diagnostic::on_unimplemented(
    message = "`deleted_at` is a `{Self}`, and it says since when a row is deleted, in an `Option<Timestamp>`",
    label = "no instant that may be null",
    note = "a column that says something else keeps its name under another field: `#[column(name = \"deleted_at\")]`"
)]
pub trait Stamp {}

impl Stamp for Option<Timestamp> {}

/// A key's value: never a `Secret`, since the key closes every order.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no key",
    note = "a key is one column's value, or a tuple of two to four, and none is an `Option`: a row with no key is found by nothing",
    note = "none is a `Secret` either: the key closes every order, which would tell it letter by letter — mark the secret `#[column(unique)]`, and key the row by another column"
)]
pub trait KeyValue: Send + Sync + 'static {
    /// The value of each of the key's columns, in their order.
    fn into_values(self) -> Vec<Value>;
}

#[diagnostic::do_not_recommend]
impl<T: Ordered> KeyValue for T {
    fn into_values(self) -> Vec<Value> {
        vec![Scalar::into_value(self)]
    }
}

macro_rules! composite_keys {
    ($(($($part:ident $place:tt),+)),+) => {$(
        #[diagnostic::do_not_recommend]
        impl<$($part: Ordered),+> KeyValue for ($($part,)+) {
            fn into_values(self) -> Vec<Value> {
                vec![$(Scalar::into_value(self.$place)),+]
            }
        }
    )+};
}

composite_keys!((A 0, B 1), (A 0, B 1, C 2), (A 0, B 1, C 2, D 3));
