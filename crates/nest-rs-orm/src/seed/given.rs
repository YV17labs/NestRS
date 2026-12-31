//! [`Given`] — what the rows of a call point to by one relation.

use std::marker::PhantomData;

use futures_util::future::BoxFuture;
use nest_rs_database::__private::Entity;

use super::factory::Factory;
use super::graph::Graph;
use super::held::Held;
use super::tenants::Tenants;
use crate::error::RepoError;

/// What the rows of a call point to by one relation.
pub(super) enum Given {
    /// A row that is there.
    Row(Held),
    /// What this makes.
    Factory(Box<dyn MakesRows>),
}

/// A factory of whichever entity.
pub(super) trait MakesRows: Send {
    /// [`Told::agree`](super::told::Told::agree).
    fn agree(&self, tenants: &mut Tenants) -> Result<bool, RepoError>;

    /// `count` of its rows, inserted.
    fn made<'g>(
        self: Box<Self>,
        count: usize,
        graph: &'g mut Graph,
    ) -> BoxFuture<'g, Result<Held, RepoError>>;
}

/// The rows of a `T` that a factory makes.
struct Made<F, T>(F, PhantomData<fn() -> T>);

impl Given {
    /// What `factory` makes.
    pub(super) fn by<T: Entity>(factory: impl Factory<T>) -> Self {
        Self::Factory(Box::new(Made(factory, PhantomData)))
    }
}

impl<T: Entity, F: Factory<T>> MakesRows for Made<F, T> {
    fn agree(&self, tenants: &mut Tenants) -> Result<bool, RepoError> {
        self.0.told().agree(tenants)
    }

    fn made<'g>(
        self: Box<Self>,
        count: usize,
        graph: &'g mut Graph,
    ) -> BoxFuture<'g, Result<Held, RepoError>> {
        Box::pin(async move { Ok(Held::of(self.0.made(count, graph).await?)) })
    }
}
