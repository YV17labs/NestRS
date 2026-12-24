//! [`Update`] — one row changed, found by its key.

use std::marker::PhantomData;

use crate::changeset::Changeset;
use crate::condition::Node;
use crate::engine_error::EngineError;
use crate::entity::{Entity, keyed};
use crate::lease::Lease;
use crate::settable::Settable;
use crate::statement::Statement;
use crate::table;

/// The live row of `E` a key finds, and what it becomes. It runs once something is said of it:
/// `S` is then [`Set`].
///
/// ```
/// use nest_rs_database::__private::Update;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     views: i64,
/// }
///
/// let seen = Update::<Post>::unscoped(7).set(Post::views, Post::views + 1);
/// assert_eq!(
///     seen.statement().text(),
///     concat!(
///         r#"UPDATE "post" AS t1 SET "views" = (t1."views" + ($1::bigint)) "#,
///         r#"WHERE t1."id" = $2::bigint RETURNING t1."id", t1."title", t1."views""#,
///     )
/// );
/// ```
#[must_use = "nothing is written until something is set, and it runs"]
pub struct Update<E, S = Unset> {
    found: Vec<Node>,
    changes: Changeset,
    /// What the insert it stands for gives, which `.given()` reads.
    given: Changeset,
    of: PhantomData<fn() -> (E, S)>,
}

/// Nothing is said yet of what the row becomes.
pub struct Unset;

/// What the row becomes is said.
pub struct Set;

impl<E: Entity> Update<E> {
    /// The live row whose key is `id`, whoever asks: which rows a caller may update comes with
    /// `Repo`.
    pub fn unscoped(id: E::Key) -> Self {
        Self::of(keyed::<E>(id), Changeset::default(), Changeset::default())
    }
}

impl<E: Entity, S> Update<E, S> {
    pub(crate) fn of(found: Vec<Node>, changes: Changeset, given: Changeset) -> Self {
        Self {
            found,
            changes,
            given,
            of: PhantomData,
        }
    }

    /// `what`, a column, a group whole or a place in a document, becomes `value`, whatever was
    /// said of it before.
    pub fn set<V, M>(self, what: impl Settable<E, E, V, M>, value: V) -> Update<E, Set> {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, M>(
        mut self,
        what: impl Settable<E, E, V, M>,
        value: Option<V>,
    ) -> Update<E, Set> {
        self.changes.set_if_some(what, value);
        Update::of(self.found, self.changes, self.given)
    }
}

impl<E: Entity> Update<E, Set> {
    /// The statement that updates it, or reads it where nothing is set: `updated_at` is then
    /// left as it stands too.
    pub fn statement(mut self) -> Statement {
        let entity = E::info();
        if self.changes.is_empty() {
            return Statement::select(table::rows(entity, self.found));
        }
        self.changes.stamp(entity, entity.updated_at);
        table::update(entity, self.changes, self.given, self.found)
    }

    /// Update it, and answer it as it then stands, or `None` where no live row is found.
    pub async fn run(self, lease: &mut Lease) -> Result<Option<E>, EngineError> {
        lease.one(&self.statement()).await
    }
}
