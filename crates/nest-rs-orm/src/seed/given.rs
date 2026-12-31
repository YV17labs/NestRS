//! [`Given`] — what the rows of a call point to by one relation.

use std::marker::PhantomData;

use futures_util::future::BoxFuture;
use nest_rs_database::__private::{Entity, Value};

use super::factory::Factory;
use super::graph::Graph;
use super::held::Held;
use crate::error::RepoError;

/// What the rows of a call point to by one relation.
pub(super) enum Given {
    /// A row that is there.
    Row(Held),
    /// What this makes.
    Factory(Box<dyn MakesRows>),
}

/// A factory of whichever entity, and how many rows it makes.
pub(super) trait MakesRows: Send {
    /// [`Told::agree`](super::told::Told::agree).
    fn agree(&self, agreed: &mut Option<Value>) -> Result<bool, RepoError>;

    /// Its rows, inserted.
    fn made<'g>(self: Box<Self>, graph: &'g mut Graph) -> BoxFuture<'g, Result<Held, RepoError>>;
}

/// `count` rows of a `T`, which `factory` makes.
struct Made<F, T> {
    factory: F,
    count: usize,
    of: PhantomData<fn() -> T>,
}

impl Given {
    /// `count` rows that `factory` makes.
    pub(super) fn by<T: Entity>(factory: impl Factory<T>, count: usize) -> Self {
        Self::Factory(Box::new(Made {
            factory,
            count,
            of: PhantomData,
        }))
    }
}

impl<T: Entity, F: Factory<T>> MakesRows for Made<F, T> {
    fn agree(&self, agreed: &mut Option<Value>) -> Result<bool, RepoError> {
        self.factory.told().agree(agreed)
    }

    fn made<'g>(self: Box<Self>, graph: &'g mut Graph) -> BoxFuture<'g, Result<Held, RepoError>> {
        Box::pin(async move { Ok(Held::of(self.factory.made(self.count, graph).await?)) })
    }
}
