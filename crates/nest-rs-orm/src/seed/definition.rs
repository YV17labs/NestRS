//! [`Definition`] — what a row of a factory is, unless it is told otherwise.

use std::marker::PhantomData;

use nest_rs_database::__private::{Changeset, IntoNewRow};

use super::fake::Fake;

/// What makes a row of `E` up.
#[diagnostic::on_unimplemented(
    message = "a factory's `definition` answers a new row of its entity",
    label = "takes something else, or answers it",
    note = "write `fn definition(fake: &mut Fake) -> NewPost`"
)]
pub trait Definition<E, M> {
    /// It, `fake` making up its values.
    fn define(&self, fake: &mut Fake) -> Changeset;
}

/// That it takes `fake` alone.
pub struct Alone<N>(PhantomData<N>);

#[diagnostic::do_not_recommend]
impl<E, N: IntoNewRow<E, ()>, F: Fn(&mut Fake) -> N> Definition<E, Alone<N>> for F {
    fn define(&self, fake: &mut Fake) -> Changeset {
        self(fake).given()
    }
}

/// The row `definition` makes up.
pub fn define<E, M>(definition: impl Definition<E, M>, fake: &mut Fake) -> Changeset {
    definition.define(fake)
}
