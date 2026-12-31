//! async-graphql's own carriers of an argument, held to the rules of the value
//! they hold: a [`MaybeUndefined`] when it holds one, a [`Json`] always. No
//! crate can implement `validator::Validate` for either, and the orphan rule
//! lets this one answer for them only under a reach of its own, [`Carried`].
//! `nest_rs_pipes`' lists answer for an item reached through one of its own
//! shapes, which a carrier is not, so a list of carriers answers here.

use std::collections::{BTreeSet, HashSet, LinkedList, VecDeque};
use std::marker::PhantomData;

use async_graphql::{Json, MaybeUndefined};
use nest_rs_core::__private::Normalized;
use nest_rs_pipes::__private::rules::{Rules, check_each};
use validator::ValidationErrors;

/// The reach of a value one of async-graphql's carriers holds, itself reached by `Reach`.
pub struct Carried<Reach>(PhantomData<Reach>);

#[diagnostic::do_not_recommend]
impl<T, Reach> Rules<Carried<Reach>> for MaybeUndefined<T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        match self {
            Self::Value(value) => <T as Rules<Reach>>::check(value),
            Self::Undefined | Self::Null => Ok(()),
        }
    }
}

#[diagnostic::do_not_recommend]
impl<T, Reach> Rules<Carried<Reach>> for Json<T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(&self.0)
    }
}

#[diagnostic::do_not_recommend]
impl<T: Normalized<Reach, P>, Reach, P> Normalized<Carried<Reach>, P> for MaybeUndefined<T> {
    fn normalized(&mut self) {
        if let Self::Value(value) = self {
            value.normalized();
        }
    }
}

/// The lists async-graphql decodes an argument into (its `types/external/list`),
/// a slice for the two it decodes behind a pointer.
macro_rules! lists {
    ($($list:ty),* $(,)?) => {
        $(
            #[diagnostic::do_not_recommend]
            impl<T, Reach> Rules<Carried<Carried<Reach>>> for $list
            where
                T: Rules<Carried<Reach>>,
            {
                fn check(&self) -> Result<(), ValidationErrors> {
                    check_each::<T, Carried<Reach>>(self.iter())
                }
            }
        )*
    };
}

lists!(
    Vec<T>,
    VecDeque<T>,
    LinkedList<T>,
    HashSet<T>,
    BTreeSet<T>,
    [T]
);

#[diagnostic::do_not_recommend]
impl<T, Reach, const N: usize> Rules<Carried<Carried<Reach>>> for [T; N]
where
    T: Rules<Carried<Reach>>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        check_each::<T, Carried<Reach>>(self.iter())
    }
}
