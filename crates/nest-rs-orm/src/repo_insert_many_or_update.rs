//! [`RepoInsertManyOrUpdate`] — an insert of many rows, or the live ones they meet updated.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{Entity, Granted, Settable, Statement, UniqueKey};

use crate::error::RepoError;
use crate::repo_insert_many::{Meets, RepoInsertMany};
use crate::upsertion::Upsertion;

/// An insert of many rows, or the live one that each meets updated as [`RepoInsertOrUpdate`] says,
/// `.given()` being what its own row gives. It answers each in the order given.
///
/// Two rows giving one key are refused before anything is sent: which would be written last is
/// nobody's to say.
///
/// Rows are sent in the order of their keys, as those of
/// [`RepoInsertManyOrExisting`](crate::repo_insert_many_or_existing::RepoInsertManyOrExisting) are.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Tag {
///     id: i64,
///     #[column(unique)]
///     name: String,
///     uses: i64,
/// }
///
/// let tags = ["rust", "sql"].map(|name| NewTag {
///     name: name.into(),
///     uses: 1,
/// });
/// let counted = Repo::<Tag>::insert_many(tags)
///     .or_update(Tag::name)
///     .set(Tag::uses, Tag::uses + Tag::uses.given());
/// ```
///
/// [`RepoInsertOrUpdate`]: crate::repo_insert_or_update::RepoInsertOrUpdate
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsertManyOrUpdate<E, W = Granted> {
    insert: RepoInsertMany<E, W>,
    meets: Meets,
}

impl<E: Entity, W> RepoInsertManyOrUpdate<E, W> {
    pub(crate) fn new(insert: RepoInsertMany<E, W>, key: impl UniqueKey<E>) -> Self {
        let meets = Meets {
            key: key.columns(),
            once: true,
            action: Action::Update,
            said: None,
        };
        Self { insert, meets }
    }

    /// `what` becomes `value` in each row met, as [`RepoUpdate::set`] says.
    ///
    /// [`RepoUpdate::set`]: crate::repo_update::RepoUpdate::set
    pub fn set<V, S>(self, what: impl Settable<E, E, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, E, V, S>, value: Option<V>) -> Self {
        let said = self.meets.said.get_or_insert_default();
        said.set_if_some(what, value);
        self
    }

    /// The statements it sends where each row is written, for a test to read.
    #[doc(hidden)]
    pub fn statements(self) -> Result<Vec<Statement>, RepoError> {
        self.insert.sending(Some(self.meets))
    }

    async fn run(self) -> Result<Vec<Upsertion<E>>, RepoError> {
        let rows = self.insert.meeting(Some(self.meets)).await?;
        let answer = |(row, new)| match new {
            true => Upsertion::New(row),
            false => Upsertion::Updated(row),
        };
        Ok(rows.into_iter().map(answer).collect())
    }
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsertManyOrUpdate<E, W> {
    type Output = Result<Vec<Upsertion<E>>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
