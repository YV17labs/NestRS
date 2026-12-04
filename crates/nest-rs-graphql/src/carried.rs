//! async-graphql's own carriers of an argument, held to the rules of the value
//! they hold: a [`MaybeUndefined`] when it holds one, a [`Json`] always. No
//! crate can implement `validator::Validate` for either, and the orphan rule
//! lets this one answer for them only under a reach of its own, [`Carried`]:
//! one is reached as the argument and inside an `Option`, a `Result` or a map,
//! never inside a list, whose items answer through `nest_rs_pipes`' reach alone.

use std::marker::PhantomData;

use async_graphql::{Json, MaybeUndefined};
use nest_rs_pipes::__private::Rules;
use validator::ValidationErrors;

/// The reach of a value one of async-graphql's carriers holds, itself reached by `Reach`.
pub struct Carried<Reach>(PhantomData<Reach>);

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

impl<T, Reach> Rules<Carried<Reach>> for Json<T>
where
    T: Rules<Reach>,
{
    fn check(&self) -> Result<(), ValidationErrors> {
        <T as Rules<Reach>>::check(&self.0)
    }
}
