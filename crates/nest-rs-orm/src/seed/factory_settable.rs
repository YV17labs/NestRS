//! [`FactorySettable`] — what a factory is told of its rows.

use std::marker::PhantomData;

use nest_rs_database::__private::{BelongsTo, Entity, Relation, Settable};

use super::factory::Factory;
use super::given::Given;
use super::held::Held;
use super::told::Told;

/// What a factory of `E` sets to a `V`: a column, a group whole, a relation to the row it points to.
/// `S` is the compiler's to find.
#[diagnostic::on_unimplemented(
    message = "a factory of `{E}` does not set a `{Self}` to a `{V}`",
    label = "no such value",
    note = "a column takes a value of its own type; a relation, the row it points to, `&author`, or the factory that makes it"
)]
pub trait FactorySettable<E, V, S> {
    /// Say so in `told`.
    fn tell(self, value: V, told: &mut Told<E>);
}

/// That a column is set.
pub struct AsColumn<S>(PhantomData<S>);

/// That a relation points to a row that is there.
pub struct AsRow;

/// That a relation points to a row to make.
pub struct AsFactory;

#[diagnostic::do_not_recommend]
impl<E, V, S, C: Settable<E, (), V, S>> FactorySettable<E, V, AsColumn<S>> for C {
    fn tell(self, value: V, told: &mut Told<E>) {
        told.said.set(self, value);
    }
}

#[diagnostic::do_not_recommend]
impl<E: Entity, T: Entity + Clone> FactorySettable<E, &T, AsRow> for Relation<E, BelongsTo<T>> {
    fn tell(self, value: &T, told: &mut Told<E>) {
        let row = Held::of(vec![value.clone()]);
        told.give(self.info(), Given::Row(row));
    }
}

#[diagnostic::do_not_recommend]
impl<E: Entity, T: Entity, F: Factory<T>> FactorySettable<E, F, AsFactory>
    for Relation<E, BelongsTo<T>>
{
    fn tell(self, value: F, told: &mut Told<E>) {
        told.give(self.info(), Given::by(value, 1));
    }
}
