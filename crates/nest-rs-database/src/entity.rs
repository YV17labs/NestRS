//! [`Entity`] — a struct whose fields are a table's columns, and all it says of them.

use std::any::TypeId;
use std::fmt;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::engine_error::{EngineError, ErrorClass};
use crate::expression::Expr;
use crate::field::{FieldInfo, place};
use crate::relation::RelationInfo;
use crate::row_reader::RowReader;
use crate::table::Table;
use crate::timestamp::Timestamp;
use crate::value::{Ordered, Scalar, SqlType, Value};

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
/// assert_eq!(invoice.columns[1].name.to_string(), "ref");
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

    /// Set in `row` what an insert is not asked for: the key `id`, and each default the entity
    /// says.
    fn fill(row: &mut Changeset);
}

/// That a row of `E` is the one whose key is `id`.
pub fn keyed<E: Entity>(id: E::Key) -> Condition<E> {
    let entity = E::info();
    let held = |(place, value): (&usize, Value)| {
        let column = Expr::Column(entity.columns[*place].name);
        Node::compare(column, Op::Eq, Expr::Value(value))
    };
    let mut held: Vec<Node> = entity.key.iter().zip(id.into_values()).map(held).collect();
    Condition::new(match held.len() {
        1 => held.remove(0),
        _ => Node::All(held),
    })
}

/// All an entity says of its table.
#[derive(Debug)]
pub struct EntityInfo {
    /// The struct itself, which a rule on its rows is kept by.
    pub id: TypeId,
    /// The struct's name.
    pub name: &'static str,
    /// `module_path!()` where it is declared, which says the module it belongs to.
    pub origin: &'static str,
    /// The table its rows stand in.
    pub table: Table,
    /// Its columns, in the order of its fields.
    pub columns: &'static [ColumnInfo],
    /// The places of the key's columns among `columns`.
    pub key: &'static [usize],
    /// The place of `created_at`, where a row says when it was inserted.
    pub created_at: Option<usize>,
    /// The place of `updated_at`, where a row says when it was last written.
    pub updated_at: Option<usize>,
    /// The place of `deleted_at`, where a deleted row stays and is no longer read.
    pub deleted_at: Option<usize>,
    /// The place of the column that says whose tenant a row is, where one does.
    pub tenant: Option<usize>,
    /// Its indexes but its key's and its relations' keys': its columns' in their order,
    /// then its lists' as written.
    pub indexes: &'static [IndexInfo],
    /// Its relations, in the order of its fields.
    pub relations: &'static [RelationInfo],
}

impl EntityInfo {
    /// That the column at `place` holds what its field does not read: never the value.
    pub(crate) fn unreadable(&self, place: usize, holds: impl fmt::Display) -> EngineError {
        let (field, sql) = (self.field(place), self.columns[place].sql);
        EngineError::met(
            ErrorClass::Unreadable,
            format!("`{field}` reads {sql}, and its column holds {holds}"),
        )
    }

    /// That a row was not inserted, and that none holds the key it was to meet one by: another run
    /// may be answered.
    pub fn unmet(&self) -> EngineError {
        let name = self.name;
        let said = format!(
            "the row of `{name}` was kept out, and no live one holds its key: one let go of it in \
             between, or a trigger or another index of its table refuses the row"
        );
        EngineError::met(ErrorClass::Conflict, said)
    }

    /// The field the column at `place` is read into, alone or with the rest of its group:
    /// `Customer.shipping.city`.
    pub(crate) fn field(&self, place: usize) -> String {
        let ColumnInfo { field, name, .. } = &self.columns[place];
        let member = name.member.map(|member| format!(".{member}"));
        format!("{}.{field}{}", self.name, member.unwrap_or_default())
    }

    /// Its relations to entities whose deleted rows stay.
    pub fn over(&self) -> impl Iterator<Item = Over> + use<> {
        self.relations.iter().filter_map(|relation| {
            let target = (relation.target)();
            let deleted = target.columns[target.deleted_at?].name;
            Some((relation, deleted))
        })
    }

    /// Whether no two live rows hold the columns `names` alike, as the key or an index says.
    pub(crate) fn is_unique(&self, names: &[ColumnName]) -> bool {
        let unique = self.indexes.iter().filter(|index| index.unique);
        let mut keys = unique.map(|index| index.columns).chain([self.key]);
        keys.any(|key| {
            let named = |place: &usize| names.contains(&self.columns[*place].name);
            key.len() == names.len() && key.iter().all(named)
        })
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

/// A relation to an entity whose deleted rows stay, and the column of its table that says since when
/// one is.
pub type Over = (&'static RelationInfo, ColumnName);

/// What an entity says of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    /// The field it is read into, alone or with the rest of its group.
    pub field: &'static str,
    /// Its name in the table.
    pub name: ColumnName,
    /// Its type.
    pub sql: SqlType,
    /// Whether it may be null.
    pub nullable: bool,
    /// Whether the database computes it, so that it is read and never written.
    pub generated: bool,
    /// Whether what its caller is granted fills it, so that no upsert overwrites it unasked.
    pub granted: bool,
    /// Whether an insert leaves it to the database.
    pub filled: bool,
}

/// The place of the column of the field at `field`, once it is known to hold when its row
/// was deleted.
pub const fn stamp<T: Stamp>(fields: &[FieldInfo], field: usize) -> usize {
    place(fields, field)
}

/// What `deleted_at` holds.
#[diagnostic::on_unimplemented(
    message = "`deleted_at` is a `{Self}`, and it says since when a row is deleted, in an `Option<Timestamp>`",
    label = "no instant that may be null",
    note = "a column that says something else keeps its name under another field: `#[column(name = \"deleted_at\")]`"
)]
pub trait Stamp {}

impl Stamp for Option<Timestamp> {}

/// The place of the column of the field at `field`, once it is known to hold when its row
/// was written.
pub const fn written_at<T: WrittenAt>(fields: &[FieldInfo], field: usize) -> usize {
    place(fields, field)
}

/// What `created_at` and `updated_at` hold.
#[diagnostic::on_unimplemented(
    message = "`created_at` and `updated_at` say when a row is written, in a `Timestamp`, and this is a `{Self}`",
    label = "no instant",
    note = "a column that says something else keeps its name under another field: `#[column(name = \"updated_at\")]`"
)]
pub trait WrittenAt {}

impl WrittenAt for Timestamp {}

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
