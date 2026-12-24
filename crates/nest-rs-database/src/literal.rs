//! [`Literal`] — a text of SQL the source writes, and what stands in its slots.

use std::marker::PhantomData;

use crate::comparison::{Compared, Given, list};
use crate::condition::{Condition, Node};
use crate::expression::{Expr, Expression};
use crate::value::{ColumnType, Scalar};

/// What `condition!` and `expression!` expand to: they alone write one, having checked
/// that its texts read no table and leave no parenthesis.
pub struct Literal<E> {
    texts: &'static [&'static str],
    slots: Vec<Expr>,
    of: PhantomData<fn() -> E>,
}

impl<E> Literal<E> {
    /// `texts`, one slot standing between each and the next.
    pub const fn new(texts: &'static [&'static str]) -> Self {
        Self {
            texts,
            slots: Vec::new(),
            of: PhantomData,
        }
    }

    /// The same, `slot` standing in the next slot.
    pub fn slot<T>(mut self, slot: impl Slot<E, T>) -> Self {
        self.slots.push(slot.slot());
        self
    }

    /// The condition it writes.
    pub fn condition(self) -> Condition<E> {
        Condition::new(Node::Holds(Expr::Written(self.texts, self.slots)))
    }

    /// The value it writes, which a field of type `T` would read.
    pub fn expression<T: ColumnType>(self) -> Expression<E, T> {
        Expression::new(Expr::Written(self.texts, self.slots))
    }
}

/// What a slot of a literal on `E` holds, for a `T`: whatever a comparison takes, or a list
/// of what `is_in` takes, bound as one array.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is neither a column of `{E}` nor a value a statement binds",
    note = "a slot holds a column, a value of a column's type, or a `Vec` or a slice of them"
)]
pub trait Slot<E, T> {
    /// What stands in the slot.
    fn slot(self) -> Expr;
}

// `Vec<T>` is no column's type, so the bound on `T` keeps this one apart from the lists'.
#[diagnostic::do_not_recommend]
impl<E, T: ColumnType, S: Compared<E, T>> Slot<E, T> for S {
    fn slot(self) -> Expr {
        self.compared()
    }
}

/// One array, whatever its length: `{Post::id} = ANY({ids})`.
impl<E, T: Scalar, I: Given<T>> Slot<E, Vec<T>> for Vec<I> {
    fn slot(self) -> Expr {
        list::<T>(self)
    }
}

impl<'l, E, T: Scalar, I> Slot<E, Vec<T>> for &'l Vec<I>
where
    &'l I: Given<T>,
{
    fn slot(self) -> Expr {
        list::<T>(self)
    }
}

impl<'l, E, T: Scalar, I> Slot<E, Vec<T>> for &'l [I]
where
    &'l I: Given<T>,
{
    fn slot(self) -> Expr {
        list::<T>(self)
    }
}
