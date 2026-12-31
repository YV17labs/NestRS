//! [`Definition`] — what a row of a factory is, unless it is told otherwise.

use std::marker::PhantomData;

use nest_rs_database::__private::{Changeset, IntoNewRow};

use super::fake::Fake;

/// What makes a row of `E` up, beside the rows `P` it points to. `M` is the compiler's to find.
#[diagnostic::on_unimplemented(
    message = "a factory's `definition` answers a new row of its entity",
    label = "takes something else, or answers it",
    note = "write `fn definition(fake: &mut Fake) -> NewPost`, or, to read the parents the factory names, each after `fake` and in their order, `fn definition(fake: &mut Fake, author: &User) -> NewPost`"
)]
pub trait Definition<E, P, M> {
    /// It, `fake` making up its values.
    fn define(&self, fake: &mut Fake, parents: P) -> Changeset;
}

/// That it takes `fake` alone.
pub struct Alone<N>(PhantomData<N>);

/// That it takes each parent too.
pub struct Beside<N>(PhantomData<N>);

#[diagnostic::do_not_recommend]
impl<E, P, N: IntoNewRow<E, ()>, F: Fn(&mut Fake) -> N> Definition<E, P, Alone<N>> for F {
    fn define(&self, fake: &mut Fake, _: P) -> Changeset {
        self(fake).given()
    }
}

macro_rules! beside {
    ($(($($parent:ident $place:tt),+)),+) => {$(
        #[diagnostic::do_not_recommend]
        impl<E, $($parent,)+ N: IntoNewRow<E, ()>, F: Fn(&mut Fake, $(&$parent),+) -> N>
            Definition<E, ($(&$parent,)+), Beside<N>> for F
        {
            fn define(&self, fake: &mut Fake, parents: ($(&$parent,)+)) -> Changeset {
                self(fake, $(parents.$place),+).given()
            }
        }
    )+};
}

beside!(
    (A 0),
    (A 0, B 1),
    (A 0, B 1, C 2),
    (A 0, B 1, C 2, D 3),
    (A 0, B 1, C 2, D 3, G 4),
    (A 0, B 1, C 2, D 3, G 4, H 5)
);

/// The row `definition` makes up beside `parents`.
pub fn define<E, P, M>(
    definition: impl Definition<E, P, M>,
    fake: &mut Fake,
    parents: P,
) -> Changeset {
    definition.define(fake, parents)
}
