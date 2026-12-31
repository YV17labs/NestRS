//! [`Field`] — what a field of an entity holds: one column's value, or a group's of
//! several.

use crate::changeset::Changeset;
use crate::column::Column;
use crate::column_name::ColumnName;
use crate::column_size::ColumnSize;
use crate::condition::{Condition, Node, Op};
use crate::engine_error::EngineError;
use crate::entity::ColumnInfo;
use crate::expression::Expr;
use crate::order::{Nulls, Said, Unsaid};
use crate::row_reader::RowReader;
use crate::value::{ColumnType, Equal, Scalar, SqlType, Value};

/// A value kept in one column or in several, never null.
///
/// ```
/// use nest_rs_database::__private::Entity;
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::{column_group, entity};
///
/// #[column_group]
/// struct Address {
///     street: String,
///     city: String,
/// }
///
/// #[entity]
/// struct Customer {
///     id: i64,
///     shipping: Address,
///     billing: Option<Address>,
/// }
///
/// assert_eq!(Customer::info().columns[2].name.to_string(), "shipping_city");
///
/// let near = Customer::shipping.city.eq("Lyon") & Customer::billing.is_null();
/// let near = Repo::<Customer>::unscoped().filter(near).statement().unwrap();
/// assert!(near.text().contains(r#"t1."shipping_city" OPERATOR(pg_catalog.=) $1::pg_catalog.text"#));
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no column type",
    label = "nothing says how it is stored"
)]
pub trait Members: Sized {
    /// Its columns, in their order.
    const MEMBERS: &'static [MemberInfo];
    /// What stands for them on the entity `E`, each null where `N` says so.
    type Columns<E, N: Nulls>;

    /// The next one in `row`.
    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError>;

    /// Set the columns `column` names to it in `changes`.
    fn write(self, column: &'static str, changes: &mut Changeset);
}

/// What a field of an entity holds: a [`Members`], or an `Option` of one.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no column type",
    label = "nothing says how it is stored",
    note = "a column is a `Uuid`, `String`, `Secret<String>`, `bool`, `i8`, `i16`, `i32`, `i64`, `f32`, `f64`, `Decimal`, `Timestamp`, `Date`, `Time`, `LocalDateTime`, `IpAddr`, `Vec<u8>`, a `#[column_type]`, a `#[column_enum]`, a `Vec` of one, a `Json<T>` whose `T` is `Clone`, `Debug`, `Serialize` and `Deserialize`, or an `Option` of either, and a `#[column_group]` is several",
    note = "a duration is its milliseconds, in an `i64` named for them, `timeout_ms`; Postgres has no unsigned integer: store an `i64`, or a `#[column_type(i64)] struct Votes(i64)` whose `TryFrom<i64>` refuses a negative"
)]
pub trait Field: Sized {
    /// What stands under the field's name on the entity `E`.
    type Constant<E>;
    /// Its columns, in their order.
    const MEMBERS: &'static [MemberInfo];
    /// Whether each of them may be null.
    const NULLABLE: bool;

    /// The next one in `row`.
    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError>;

    /// Set the columns `column` names to it in `changes`.
    fn write(self, column: &'static str, changes: &mut Changeset);
}

/// What stands under the name of a field of type `T` on `E`.
pub type Constant<E, T> = <T as Field>::Constant<E>;

#[diagnostic::do_not_recommend]
impl<T: Scalar> Members for T {
    const MEMBERS: &'static [MemberInfo] = &[MemberInfo::of::<T>(None)];
    type Columns<E, N: Nulls> = Column<E, N::Of<T>>;

    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError> {
        row.read()
    }

    fn write(self, column: &'static str, changes: &mut Changeset) {
        let to = Expr::Value(Scalar::into_value(self));
        changes.put(ColumnName::new(column), to);
    }
}

#[diagnostic::do_not_recommend]
impl<T: Members> Field for T {
    type Constant<E> = T::Columns<E, Said>;
    const MEMBERS: &'static [MemberInfo] = T::MEMBERS;
    const NULLABLE: bool = false;

    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError> {
        T::read(row)
    }

    fn write(self, column: &'static str, changes: &mut Changeset) {
        Members::write(self, column, changes);
    }
}

#[diagnostic::do_not_recommend]
impl<T: Members> Field for Option<T> {
    type Constant<E> = T::Columns<E, Unsaid>;
    const MEMBERS: &'static [MemberInfo] = T::MEMBERS;
    const NULLABLE: bool = true;

    fn read(row: &mut RowReader<'_>) -> Result<Self, EngineError> {
        if row.passes_nulls(T::MEMBERS.len()) {
            return Ok(None);
        }
        T::read(row).map(Some)
    }

    fn write(self, column: &'static str, changes: &mut Changeset) {
        let Some(held) = self else {
            for MemberInfo { name, sql, .. } in T::MEMBERS {
                let member = *name;
                changes.put(
                    ColumnName { column, member },
                    Expr::Value(Value::Null(*sql)),
                );
            }
            return;
        };
        held.write(column, changes);
    }
}

/// One column of what a field holds.
#[derive(Clone, Copy)]
pub struct MemberInfo {
    name: Option<&'static str>,
    pub(crate) sql: SqlType,
    size: Option<ColumnSize>,
    nullable: bool,
}

impl MemberInfo {
    /// The column of a member of type `T`, which a group names.
    pub const fn of<T: ColumnType>(name: Option<&'static str>) -> Self {
        Self {
            name,
            sql: <T::Scalar as Scalar>::SQL,
            size: None,
            nullable: T::NULLABLE,
        }
    }

    /// The same, holding `size` at most.
    pub const fn sized(self, size: ColumnSize) -> Self {
        Self {
            size: Some(size),
            ..self
        }
    }
}

/// What an entity says of one field.
#[derive(Clone, Copy)]
pub struct FieldInfo {
    /// Its name.
    pub field: &'static str,
    /// Its column's, which opens the name of each of a group's.
    pub column: &'static str,
    /// Its columns, in their order.
    pub members: &'static [MemberInfo],
    /// How much it holds at most, where it says so: a member of a group says it itself.
    pub size: Option<ColumnSize>,
    /// Whether each of them may be null.
    pub nullable: bool,
    /// Whether the database computes it.
    pub generated: bool,
    /// Whether its table keeps it, rather than computes it as it is read.
    pub stored: bool,
    /// Whether what its caller is granted fills it.
    pub granted: bool,
    /// Whether an insert leaves it to the database.
    pub filled: bool,
    /// Whether an insert is given it, in its `New…`.
    pub given: bool,
}

/// The place of the first column of the field at `field`, or how many `fields` have in all.
pub const fn place(fields: &[FieldInfo], field: usize) -> usize {
    let (mut place, mut before) = (0, 0);
    while before < field {
        place += fields[before].members.len();
        before += 1;
    }
    place
}

/// The place of the one column of the field at `field`, once `T` is known to be one's type.
pub const fn indexed<T: ColumnType>(fields: &[FieldInfo], field: usize) -> usize {
    place(fields, field)
}

/// The `N` columns of `fields`.
#[track_caller]
pub const fn columns<const N: usize>(fields: &[FieldInfo]) -> [ColumnInfo; N] {
    let none = ColumnInfo {
        field: "",
        name: ColumnName::new(""),
        sql: SqlType::Bool,
        size: None,
        nullable: false,
        generated: false,
        stored: true,
        granted: false,
        filled: false,
        given: false,
    };
    let (mut columns, mut place, mut at) = ([none; N], 0, 0);
    while at < fields.len() {
        let field = fields[at];
        let (mut member, mut required) = (0, 0);
        while member < field.members.len() {
            let MemberInfo {
                name,
                sql,
                size,
                nullable,
            } = field.members[member];
            let name = ColumnName {
                column: field.column,
                member: name,
            };
            assert!(
                name.byte(63).is_none(),
                "a column's name is 63 bytes at most, and a group's opens with its field's: shorten it with `#[column(name = ...)]`"
            );
            let mut before = 0;
            while before < place {
                assert!(
                    !name.is(columns[before].name),
                    "two fields of this entity are one column, a group's being named after its field: name one otherwise with `#[column(name = ...)]`"
                );
                before += 1;
            }
            columns[place] = ColumnInfo {
                field: field.field,
                name,
                sql,
                size: if field.size.is_some() {
                    field.size
                } else {
                    size
                },
                nullable: field.nullable || nullable,
                generated: field.generated,
                stored: field.stored,
                granted: field.granted,
                filled: field.filled,
                given: field.given,
            };
            required += !nullable as usize;
            place += 1;
            member += 1;
        }
        assert!(
            !field.nullable || required > 0,
            "an `Option` of a group whose every field is an `Option` cannot tell none from empty: drop the outer `Option`"
        );
        at += 1;
    }
    columns
}

/// Whether the column of these `members` is its table's to give, as the field marked `default` says.
pub const fn left_to_its_table(members: &[MemberInfo]) -> bool {
    assert!(
        members[0].name.is_none(),
        "a group is one value, and no default of its table's speaks for it: write it, `#[column(default = ...)]`, or take `default` off"
    );
    true
}

/// The column of the member `member` of the field whose column is `group`, which
/// `#[column_group]` alone writes.
pub const fn member<E, T>(group: &'static str, member: &'static str) -> Column<E, T> {
    Column::of(ColumnName {
        column: group,
        member: Some(member),
    })
}

/// That `column` holds `value`, a null being one: true or false, and never null, so that
/// its opposite keeps every other row.
pub fn holds<E, C, T>(column: Column<E, C>, value: T) -> Condition<E>
where
    C: ColumnType<Scalar: Equal>,
    T: ColumnType<Scalar = C::Scalar>,
{
    let held = Expr::from(column);
    match value.into_value() {
        Value::Null(_) => Condition::new(Node::Null(held, true)),
        value => {
            let is = Node::compare(held.clone(), Op::Eq, Expr::Value(value));
            Condition::new(is).false_of_a_null(held, C::NULLABLE)
        }
    }
}
