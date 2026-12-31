//! [`Entity`] — a struct whose fields are a table's columns, and all it says of them.

use std::any::TypeId;
use std::fmt;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::column_size::ColumnSize;
use crate::condition::{Condition, Node, Op};
use crate::engine_error::{EngineError, ErrorClass, Names};
use crate::expression::Expr;
use crate::field::{FieldInfo, place};
use crate::relation_info::{InverseInfo, RelationInfo};
use crate::row_reader::RowReader;
use crate::sql::quoted;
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

    /// What the next columns of `row` hold, in the order of the fields.
    fn columns(row: &mut RowReader<'_>) -> Result<Self, EngineError>;

    /// The next row of `row`: every one an entity is read into comes from here.
    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError> {
        row.entity()
    }

    /// Set in `row` each default the entity says as a constant: a literal, or a path to one. It
    /// runs no code of the app's.
    fn constants(row: &mut Changeset);

    /// Set in `row` what an insert is not asked for: the key `id`, and each default the entity
    /// says.
    fn fill(row: &mut Changeset);

    /// Set in `row` the columns of the field whose column is `column`, as this row holds them.
    fn hold(&self, column: &str, row: &mut Changeset);

    /// Set in `row` each column to what this one holds in it.
    fn write(&self, row: &mut Changeset) {
        for column in Self::info().columns {
            if !row.gives(column.name) {
                self.hold(column.name.field(), row);
            }
        }
    }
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
    /// Its relations to a row it points to, in the order of its fields.
    pub relations: &'static [RelationInfo],
    /// Those to the rows that point to it, in the same order.
    pub inverses: &'static [InverseInfo],
    /// [`Entity::constants`].
    pub constants: fn(&mut Changeset),
}

impl EntityInfo {
    /// The constant that fills the column at `place`, in SQL, where one does and SQL has a word for
    /// it. A group is one value, which no column of it has a part of as its default.
    pub fn constant(&self, place: usize) -> Option<String> {
        if self.columns[place].name.is_of_a_group() {
            return None;
        }
        let mut row = Changeset::default();
        (self.constants)(&mut row);
        match row.given(&[self.columns[place].name]).next()? {
            (_, Expr::Value(value)) => value.in_sql(),
            _ => None,
        }
    }

    /// Each column of its key, as an order goes by it.
    pub(crate) fn by_key(&self) -> impl Iterator<Item = Expr> {
        let key = self.key.iter();
        key.map(|place| Expr::Column(self.columns[*place].name))
    }

    /// That the column at `place` holds what its field does not read: never the value.
    pub(crate) fn unreadable(&self, place: usize, holds: impl fmt::Display) -> EngineError {
        let (field, sql) = (self.field(place), self.columns[place].sql);
        EngineError::met(
            ErrorClass::Unreadable,
            format!("`{field}` reads {sql}, and its column holds {holds}"),
        )
    }

    /// That a write gives the column at `place` more than its `size` holds: never what it gives.
    pub(crate) fn unfit(&self, place: usize, size: ColumnSize) -> EngineError {
        let said = format!(
            "`{}` is {size}, and what it is given does not fit",
            self.field(place)
        );
        EngineError::met(ErrorClass::Rejected, said).naming(Names {
            constraint: None,
            table: Some(self.table.to_string().into()),
            column: Some(self.columns[place].name.to_string().into()),
        })
    }

    /// That a write of the column at `place` met `met`.
    pub(crate) fn unwritten(&self, place: usize, met: &EngineError) -> EngineError {
        let said = format!("`{}` is not written: {met}", self.field(place));
        EngineError::met(met.class(), said)
    }

    /// That several of its rows hold what one alone is found by: never what they hold.
    pub(crate) fn several(&self) -> EngineError {
        let said = format!(
            "several rows of `{}` hold the key it is found by",
            self.name
        );
        EngineError::met(ErrorClass::Refused, said)
    }

    /// The fields of `key`, as a sentence says them.
    pub fn fields(&self, key: &[ColumnName]) -> String {
        let field = |name: &ColumnName| format!("`{}`", self.field(self.place(*name)));
        key.iter().map(field).collect::<Vec<_>>().join(" and ")
    }

    /// That the rows of a call at `one` and at `other` give one `key`, which each would update: never
    /// what they give it.
    pub fn given_twice(&self, key: &[ColumnName], (one, other): (usize, usize)) -> EngineError {
        let said = format!(
            "rows[{one}] and rows[{other}] of the call hold one {}: give each key once",
            self.fields(key)
        );
        EngineError::met(ErrorClass::UniqueViolation, said)
    }

    /// That a deleted row holds what one just written gives `key`.
    pub fn held_deleted(&self, key: &[ColumnName]) -> EngineError {
        let said = format!("a deleted row holds the same {}", self.fields(key));
        EngineError::met(ErrorClass::UniqueViolation, said).naming(Names {
            table: Some(self.table.to_string().into()),
            ..Names::default()
        })
    }

    /// `met`, or, where it is that a call updates one row twice, that two of its rows give a `key` the
    /// table makes one of.
    pub fn stored_twice(&self, key: &[ColumnName], met: EngineError) -> EngineError {
        // The one violation no other row is met by.
        if met.class() != ErrorClass::UniqueViolation || met.code() != Some("21000") {
            return met;
        }
        let said = format!(
            "two rows of the call hold one {} once stored: give each key once",
            self.fields(key)
        );
        EngineError::met(ErrorClass::UniqueViolation, said).under(met)
    }

    /// That the table holds another `key` than each row of a call gives it.
    pub fn kept_otherwise(&self, key: &[ColumnName]) -> EngineError {
        let said = format!(
            "the table keeps {} otherwise than the call gives it, so nothing says which row became \
             which: give it as its column keeps it",
            self.fields(key)
        );
        EngineError::met(ErrorClass::Refused, said)
    }

    /// That a relation is not written through where the two columns of a link, its `key`, are not
    /// unique together.
    pub(crate) fn unique_by_one(&self, key: &[ColumnName]) -> EngineError {
        let said = format!(
            "a relation is written through where the two columns of its links are unique together, \
             and here one of them is unique alone: make {} unique together",
            self.fields(key)
        );
        EngineError::met(ErrorClass::Unwritable, said)
    }

    /// The field the column at `place` is read into, alone or with the rest of its group:
    /// `Customer.shipping.city`.
    pub fn field(&self, place: usize) -> String {
        let ColumnInfo { field, name, .. } = &self.columns[place];
        let member = name.member.map(|member| format!(".{member}"));
        format!("{}.{field}{}", self.name, member.unwrap_or_default())
    }

    /// The column `name`, after its table, as a statement writes it.
    pub(crate) fn column(&self, name: ColumnName) -> String {
        format!("{}.\"{name}\"", quoted(&self.table.to_string()))
    }

    /// The place of the column `name`, one of its own.
    pub fn place(&self, name: ColumnName) -> usize {
        let before = self.columns.iter().take_while(|column| column.name != name);
        before.count()
    }

    /// Whether the column `name` is one of its key's.
    pub fn is_of_key(&self, name: ColumnName) -> bool {
        self.key.contains(&self.place(name))
    }

    /// Whether its key is the column `name` alone.
    pub(crate) fn is_key(&self, name: ColumnName) -> bool {
        matches!(self.key, [place] if self.columns[*place].name == name)
    }

    /// Whether no two live rows hold the columns `names` alike, as the key or an index says.
    pub(crate) fn is_unique(&self, names: &[ColumnName]) -> bool {
        self.unique_among(names).any(|key| key.len() == names.len())
    }

    /// The same, as a key or an index of some of them may say too.
    pub(crate) fn tells_apart(&self, names: &[ColumnName]) -> bool {
        self.unique_among(names).next().is_some()
    }

    /// The columns of each of its keys and unique indexes, where they all are among `names`.
    fn unique_among(&self, names: &[ColumnName]) -> impl Iterator<Item = &'static [usize]> {
        let unique = self.indexes.iter().filter(|index| index.unique);
        let keys = unique.map(|index| index.columns).chain([self.key]);
        let named = |place: &usize| names.contains(&self.columns[*place].name);
        keys.filter(move |key| key.iter().all(named))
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
    /// The field it is read into, alone or with the rest of its group.
    pub field: &'static str,
    /// Its name in the table.
    pub name: ColumnName,
    /// Its type.
    pub sql: SqlType,
    /// How much it holds at most, where its field says so.
    pub size: Option<ColumnSize>,
    /// Whether it may be null.
    pub nullable: bool,
    /// Whether the database computes it, so that it is read and never written.
    pub generated: bool,
    /// Whether its table keeps it, rather than computes it as it is read, which may fail.
    pub stored: bool,
    /// Whether what its caller is granted fills it, so that no upsert overwrites it unasked.
    pub granted: bool,
    /// Whether an insert leaves it to the database.
    pub filled: bool,
    /// Whether an insert is given it, in its `New…`.
    pub given: bool,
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
