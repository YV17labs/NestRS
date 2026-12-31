//! [`Factory`] — what makes rows of an entity.

use futures_util::future::BoxFuture;
use nest_rs_database::__private::Entity;
use nest_rs_database::atomic;

use super::graph::Graph;
use super::told::Told;
use crate::error::RepoError;

/// A factory of the rows of `E`, which `#[factory]` declares.
#[diagnostic::on_unimplemented(
    message = "`{Self}` makes no row of `{E}`",
    label = "no factory of `{E}`",
    note = "a parent is named with the factory of the entity its relation points to: `#[factory(Post, author = UserFactory)]`"
)]
pub trait Factory<E: Entity>: Send + Sized + 'static {
    /// What it was told of them.
    fn told(&self) -> &Told<E>;

    /// `count` rows, inserted, in their order, those they point to made or found first.
    fn made<'g>(
        self,
        count: usize,
        graph: &'g mut Graph,
    ) -> BoxFuture<'g, Result<Vec<E>, RepoError>>;
}

/// `count` rows of `factory`, which no other call asks for. Refused, it keeps none of their parents.
pub async fn make<E: Entity>(factory: impl Factory<E>, count: usize) -> Result<Vec<E>, RepoError> {
    atomic(async move { factory.made(count, &mut Graph::default()).await }).await
}

/// One row of `factory`, which no other call asks for.
pub async fn make_one<E: Entity>(factory: impl Factory<E>) -> Result<E, RepoError> {
    let made = make(factory, 1).await?.pop();
    made.ok_or_else(|| RepoError::other("an insert of one row answered none"))
}
