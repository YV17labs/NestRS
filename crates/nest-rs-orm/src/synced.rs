//! [`Synced`] — what a sync changed.

/// What [`Repo::sync`](crate::repo::Repo::sync) changed of a row's links: one it leaves as it stood is in none
/// of the three.
///
/// ```
/// use nest_rs_database::__private::{BelongsTo, BelongsToMany};
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct User {
///     id: i64,
///     #[relation(key = (follower_id, followed_id))]
///     follows: BelongsToMany<User, Follow>,
/// }
///
/// #[entity]
/// struct Follow {
///     #[column(key)]
///     follower_id: i64,
///     follower: BelongsTo<User>,
///     #[column(key)]
///     followed_id: i64,
///     followed: BelongsTo<User>,
/// }
///
/// # async fn read(ada: i64, chosen: Vec<i64>) -> Result<(), RepoError> {
/// let synced = Repo::sync(User::follows, ada, chosen).await?;
/// let new: Vec<i64> = synced.attached.iter().map(|follow| follow.followed_id).collect();
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Synced<L> {
    /// Those it made.
    pub attached: Vec<L>,
    /// Those that stood and say something else since, as it left them, and any whose `Link` says a column its
    /// caller may not read.
    pub updated: Vec<L>,
    /// Those it erased, as they stood.
    pub detached: Vec<L>,
}
