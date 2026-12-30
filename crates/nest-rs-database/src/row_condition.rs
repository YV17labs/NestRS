//! [`RowCondition`] — what a select keeps its rows by, where there is anything to keep them by.

use crate::condition::Condition;

/// A condition on the rows of `E`, or none.
#[diagnostic::on_unimplemented(
    message = "a filter of `{E}` is a condition on it or an `Option` of one, and this is a `{Self}`",
    label = "no condition on a `{E}`"
)]
pub trait RowCondition<E> {
    /// The condition, where there is one.
    fn condition(self) -> Option<Condition<E>>;
}

#[diagnostic::do_not_recommend]
impl<E> RowCondition<E> for Condition<E> {
    fn condition(self) -> Option<Self> {
        Some(self)
    }
}

#[diagnostic::do_not_recommend]
impl<E> RowCondition<E> for Option<Condition<E>> {
    fn condition(self) -> Self {
        self
    }
}
