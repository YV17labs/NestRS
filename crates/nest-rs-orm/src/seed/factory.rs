//! [`Factory`] — what makes rows of an entity.

use futures_util::future::BoxFuture;
use nest_rs_database::__private::Entity;

use crate::error::RepoError;

/// A factory of the rows of `E`, which `#[factory]` declares.
pub trait Factory<E: Entity>: Send + Sized + 'static {
    /// `count` rows, inserted, in their order.
    fn made(self, count: usize) -> BoxFuture<'static, Result<Vec<E>, RepoError>>;

    /// One row, inserted.
    fn made_one(self) -> impl Future<Output = Result<E, RepoError>> + Send {
        async {
            let made = self.made(1).await?.pop();
            made.ok_or_else(|| RepoError::other("an insert of one row answered none"))
        }
    }
}
