//! [`Settable`] — what a write sets, and to what.

use crate::changeset::Changeset;
use crate::column::Column;
use crate::comparison::Compared;
use crate::expression::{Expr, Expression};
use crate::order::{Said, Unsaid};
use crate::value::{ColumnType, Scalar, Value};

/// What a write of `E` sets to a `V`: a column, a group whole, or a place in a document. `R` is
/// the entity of the row it finds, or `()` for an insert, which finds none, and [`Granted`] for one
/// held to its caller's grants; `S` is the compiler's to find.
#[diagnostic::on_unimplemented(
    message = "a write of `{E}` does not set a `{Self}` to a `{V}`",
    label = "no such write",
    note = "a column takes a value of its own type, or one computed as it; `None`, or a column that may be null, goes only where a null may stand",
    note = "the key, but a column of it marked `tenant` or `granted`, and `created_at`, `updated_at` and `deleted_at` are set by an insert of `Repo::<Post>::unscoped()` alone; an insert computes nothing from a row, and gives a document whole; no write sets what the database computes",
    note = "a row takes the key of a relation; a factory is given the relation itself, by `.set(Post::author, &ada)` or `.among(&users)`"
)]
pub trait Settable<E, R, V, S> {
    /// Say so in `changes`.
    fn set(self, value: V, changes: &mut Changeset);
}

macro_rules! settable {
    ($($found:ty, $of:ty, $marker:ty: [$($generic:tt)+];)+) => {$(
        #[diagnostic::do_not_recommend]
        impl<E, $($generic)+> Settable<E, $found, V, $marker> for Column<E, $of> {
            fn set(self, value: V, changes: &mut Changeset) {
                changes.put(self.name, value.compared());
            }
        }
    )+};
}

settable! {
    R, T, Said: [R, T, V: Compared<R, T, Held: ColumnType<Nulls = Said>>];
    R, Option<T>, T: [R, T: Scalar, V: Compared<R, T>];
    R, Option<T>, Option<T>: [R, T: Scalar, V: Compared<R, Option<T>>];
}

#[diagnostic::do_not_recommend]
impl<E, R, T, V, S> Settable<E, R, V, InGroup<S>> for Column<E, InGroup<T>>
where
    Column<E, T>: Settable<E, R, V, S>,
{
    fn set(self, value: V, changes: &mut Changeset) {
        Column::<E, T>::of(self.name).set(value, changes);
    }
}

/// Why a member is not computed from another optional group's.
const ELSEWHERE: &str = "a member of an optional group is computed from its own group, or it would \
                         be null where the one it is computed from is missing: write \
                         `expression!` with a `coalesce`";

/// Computed from its own group, a member is null where that group is missing, and there alone.
#[diagnostic::do_not_recommend]
impl<E, T: Scalar> Settable<E, E, Expression<E, InGroup<T>>, Unsaid> for Column<E, InGroup<T>> {
    fn set(self, value: Expression<E, InGroup<T>>, changes: &mut Changeset) {
        let mut to = Expr::from(value);
        if !to.reads(self.name.column) {
            to = Expr::Value(Value::Refused(T::SQL, ELSEWHERE));
        }
        changes.put(self.name, to);
    }
}

#[diagnostic::do_not_recommend]
impl<E, T, V, S> Settable<E, (), V, Kept<S>> for Column<E, Kept<T>>
where
    Column<E, T>: Settable<E, (), V, S>,
{
    fn set(self, value: V, changes: &mut Changeset) {
        Column::<E, T>::of(self.name).set(value, changes);
    }
}

/// That an insert is held to its caller's grants, who then says neither its dates nor its key, but
/// for what of it says whose the row is.
pub struct Granted;

/// An insert, whoever's.
#[diagnostic::on_unimplemented(
    message = "an insert computes nothing from a row of `{Self}`",
    label = "computed from a row, and an insert finds none",
    note = "give a value, `.set(Post::position, 1)`; an upsert computes from the row it meets: `.or_update(Post::slug).set(Post::views, Post::views + 1)`"
)]
pub trait Inserting {}

impl Inserting for () {}

impl Inserting for Granted {}

#[diagnostic::do_not_recommend]
impl<E, R: Inserting, T, V, S> Settable<E, R, V, Whose<S>> for Column<E, Whose<T>>
where
    Column<E, T>: Settable<E, R, V, S>,
{
    fn set(self, value: V, changes: &mut Changeset) {
        Column::<E, T>::of(self.name).set(value, changes);
    }
}

macro_rules! told_apart {
    ($($(#[$doc:meta])* $name:ident: $nullable:expr, $nulls:ty, $of_no_row:ty;)+) => {$(
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name<T>(T);

        impl<T: ColumnType> ColumnType for $name<T> {
            type Scalar = T::Scalar;
            const NULLABLE: bool = $nullable;
            type Nulls = $nulls;
            type OfNoRow = $of_no_row;

            fn into_value(self) -> Value {
                self.0.into_value()
            }

            fn from_value(value: Value) -> Result<Self, String> {
                T::from_value(value).map(Self)
            }
        }
    )+};
}

told_apart! {
    /// The type of a column an insert alone sets: the key, and the three dates.
    Kept: T::NULLABLE, T::Nulls, T::OfNoRow;
    /// The type of a column of the key that says whose a row is, `tenant` or `granted`: an insert
    /// alone sets it, its caller's own among them, whose grants may leave it open.
    Whose: T::NULLABLE, T::Nulls, T::OfNoRow;
    /// The type of a member of a group under an `Option`: its column is null where the group is
    /// missing, and it is set to what a `T` is, since no read answers a group in part.
    InGroup: true, Unsaid, Unsaid;
    /// The type of what rows add up to, a `T` where there is one of them, and null where there is
    /// none.
    OfRows: T::NULLABLE, T::Nulls, Unsaid;
}
