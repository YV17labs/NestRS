//! [`Loadable`] — the rows at hand a relation is loaded into.

use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::row_with::RowWith;
use crate::value::Value;

/// A row of an entity, alone or before what was added to it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row a relation is loaded into",
    label = "no row",
    note = "a row, a row and what was added to it, or a `Vec` of them"
)]
pub trait RowOf: Send + 'static {
    /// Its entity.
    type Of: Entity;

    /// The row alone.
    fn row(&self) -> &Self::Of;
}

macro_rules! begun_by_a_row {
    ($(($($member:ident)+)),+) => {$(
        impl<Row: Entity, $($member: Send + 'static),+> RowOf for (Row, $($member),+) {
            type Of = Row;

            fn row(&self) -> &Row {
                &self.0
            }
        }
    )+};
}

begun_by_a_row!(
    (A), (A B), (A B C), (A B C D), (A B C D E), (A B C D E F), (A B C D E F G), (A B C D E F G H)
);

/// What an `N` is added to each row of: one, or a list.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row a relation is loaded into",
    label = "no row",
    note = "a row, a row and what was added to it, or a `Vec` of them"
)]
pub trait Loadable<N>: Send + 'static {
    /// The entity of its rows.
    type Of: Entity;
    /// The same rows, each one member longer.
    type Loaded: Send + 'static;

    /// What each of its rows holds, as `held` reads it.
    fn held(&self, held: fn(&Self::Of) -> Value) -> Vec<Value>;

    /// Its rows and what `next` answers for each, in their order.
    fn loaded(
        self,
        next: impl FnMut() -> Result<N, EngineError>,
    ) -> Result<Self::Loaded, EngineError>;
}

#[diagnostic::do_not_recommend]
impl<N, R: RowOf + RowWith<N>> Loadable<N> for R {
    type Of = <R as RowOf>::Of;
    type Loaded = R::Row;

    fn held(&self, held: fn(&Self::Of) -> Value) -> Vec<Value> {
        vec![held(self.row())]
    }

    fn loaded(
        self,
        mut next: impl FnMut() -> Result<N, EngineError>,
    ) -> Result<R::Row, EngineError> {
        Ok(self.with(next()?))
    }
}

#[diagnostic::do_not_recommend]
impl<N, R: RowOf + RowWith<N>> Loadable<N> for Vec<R> {
    type Of = <R as RowOf>::Of;
    type Loaded = Vec<R::Row>;

    fn held(&self, held: fn(&Self::Of) -> Value) -> Vec<Value> {
        self.iter().map(|row| held(row.row())).collect()
    }

    fn loaded(
        self,
        mut next: impl FnMut() -> Result<N, EngineError>,
    ) -> Result<Vec<R::Row>, EngineError> {
        self.into_iter().map(|row| Ok(row.with(next()?))).collect()
    }
}
