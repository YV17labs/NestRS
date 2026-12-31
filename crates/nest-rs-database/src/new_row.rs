//! [`NewRow`] — a row to insert, and what is said beside its `New…`.

use std::marker::PhantomData;

use crate::changeset::Changeset;
use crate::insertable::Insertable;
use crate::settable::{Granted, Settable};

/// A row of `E` to insert, and what is said of it alone beside its `New…`: what `.set` on one
/// makes, for a list of rows. `W` says whose insert takes it, as `RepoInsert`'s does.
///
/// ```
/// use nest_rs_database::__private::{Granted, NewRow};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Line {
///     id: i64,
///     name: String,
///     #[column(default)]
///     position: i32,
/// }
///
/// let new = |name: &str| NewLine { name: name.into() };
/// let lines: [NewRow<Line, Granted>; 2] = [new("a").set(Line::position, 1), new("b").into()];
/// ```
#[must_use = "it is no row until an insert takes it"]
pub struct NewRow<E, W = Granted> {
    given: Changeset,
    of: PhantomData<fn() -> (E, W)>,
}

impl<E, W> NewRow<E, W> {
    /// One whose columns are what `given` sets: a factory filled it.
    #[doc(hidden)]
    pub fn of(given: Changeset) -> Self {
        Self {
            given,
            of: PhantomData,
        }
    }

    /// `what`, a column or a group whole, becomes `value`, whatever was said of it before.
    pub fn set<V, S>(self, what: impl Settable<E, W, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, W, V, S>, value: Option<V>) -> Self {
        self.given.set_if_some(what, value);
        self
    }
}

impl<E, W, N: Insertable<Entity = E>> From<N> for NewRow<E, W> {
    fn from(new: N) -> Self {
        Self::of(Changeset::of(new))
    }
}

/// A row an insert of many takes: a `New…`, or one and what is said beside it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row of `{E}` to insert here",
    label = "no such row",
    note = "write `NewPost {{ title, body }}`, the struct `#[entity]` makes beside `Post`, and `.set(Post::position, 1)` on it for what one row alone says; `NewPost::from(post)` copies a row",
    note = "a row that says its key or a date is inserted by `Repo::<Post>::unscoped()` alone"
)]
pub trait IntoNewRow<E, W> {
    /// What its caller gives.
    fn given(self) -> Changeset;
}

#[diagnostic::do_not_recommend]
impl<E, W, N: Insertable<Entity = E>> IntoNewRow<E, W> for N {
    fn given(self) -> Changeset {
        Changeset::of(self)
    }
}

impl<E, W> IntoNewRow<E, W> for NewRow<E, W> {
    fn given(self) -> Changeset {
        self.given
    }
}
