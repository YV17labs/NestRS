//! [`RepoLoad`] — a relation read into rows already held.

use std::pin::Pin;

use nest_rs_database::__private::{
    AskedColumns, Entity, Loadable, Loading, Relation, RelationKind, Statement, UnitTurn,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;

/// The rows given, one or a list of them, and beside each what a relation of theirs adds to it.
/// Awaited, it answers them in the order they were given, each as often: what
/// [`with`](crate::repo_select::RepoSelect::with) would have, by the relation's statement alone.
///
/// ```
/// use nest_rs_database::__private::{BelongsTo, HasMany};
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     comments: HasMany<Comment>,
/// }
///
/// #[entity]
/// struct Comment {
///     id: i64,
///     post_id: i64,
///     post: BelongsTo<Post>,
///     body: String,
/// }
///
/// # async fn read(post: Post) -> Result<(), RepoError> {
/// let (post, comments) = Repo::<Post>::load(post, Post::comments).await?;
/// println!("{}: {}", post.title, comments.len());
/// # Ok(())
/// # }
/// ```
#[must_use = "nothing is read until it is awaited"]
pub struct RepoLoad<E, L, K: RelationKind, R> {
    scope: RepoScope,
    rows: L,
    relation: Relation<E, K, R>,
}

impl<E, L, K, R> RepoLoad<E, L, K, R>
where
    E: Entity,
    L: Loadable<K::Added<R>, Of = E>,
    K: RelationKind,
    R: Send + 'static,
{
    pub(crate) fn new(scope: RepoScope, rows: L, relation: Relation<E, K, R>) -> Self {
        Self {
            scope,
            rows,
            relation,
        }
    }

    fn loading(self) -> Result<Loading<L, K::Added<R>>, RepoError> {
        let asked = AskedColumns::through(&self.relation);
        let filter = self.scope.reaching(<K::To as Entity>::info(), &asked)?;
        Ok(Loading::new(self.rows, self.relation, filter))
    }

    /// The statement it sends from the unit running here, for a test to read: none where no row
    /// holds a key, or no rule of its caller's opens what the relation reaches.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Option<Statement>, RepoError> {
        Ok(self.loading()?.statement().cloned())
    }

    async fn run(self) -> Result<L::Loaded, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let loading = self.loading()?;
        if loading.statement().is_none() {
            return Ok(loading.unsent()?);
        }
        Ok(turn.lease().await?.load(loading).await?)
    }
}

impl<E, L, K, R> IntoFuture for RepoLoad<E, L, K, R>
where
    E: Entity,
    L: Loadable<K::Added<R>, Of = E>,
    K: RelationKind,
    R: Send + 'static,
{
    type Output = Result<L::Loaded, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
