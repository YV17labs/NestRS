//! [`FactorySettable`] — what a factory is told of its rows.

use std::marker::PhantomData;

use nest_rs_database::__private::Settable;

use super::told::Told;

/// What a factory of `E` sets to a `V`: a column, a group whole. `S` is the compiler's to find.
#[diagnostic::on_unimplemented(
    message = "a factory of `{E}` does not set a `{Self}` to a `{V}`",
    label = "no such value",
    note = "a column takes a value of its own type"
)]
pub trait FactorySettable<E, V, S> {
    /// Say so in `told`.
    fn tell(self, value: V, told: &mut Told<E>);
}

/// That a column is set.
pub struct AsColumn<S>(PhantomData<S>);

#[diagnostic::do_not_recommend]
impl<E, V, S, C: Settable<E, (), V, S>> FactorySettable<E, V, AsColumn<S>> for C {
    fn tell(self, value: V, told: &mut Told<E>) {
        told.said.set(self, value);
    }
}
