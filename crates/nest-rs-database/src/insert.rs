//! [`Insert`] — one row written, by a struct holding what no one else gives.

use std::marker::PhantomData;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Node, Op};
use crate::criteria::Criteria;
use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::expression::Expr;
use crate::insert_or_existing::InsertOrExisting;
use crate::insert_or_update::InsertOrUpdate;
use crate::insertion::Insertion;
use crate::lease::Lease;
use crate::row_filter::RowFilter;
use crate::settable::Settable;
use crate::statement::Statement;
use crate::table;
use crate::unique_key::UniqueKey;

/// The row an insert takes, which `#[entity]` makes beside the entity: `NewPost` of `Post`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row to insert",
    label = "a struct of the columns nobody else gives",
    note = "write `NewPost {{ title, body }}`, the struct `#[entity]` makes beside `Post`; `NewPost::from(post)` copies a row"
)]
pub trait Insertable {
    /// What it becomes a row of.
    type Entity: Entity;

    /// Set each of its columns in `changes`.
    fn write(self, changes: &mut Changeset);
}

/// One row of `E` to insert: what its caller gives, its key, its dates and its defaults beside
/// it. It answers the row as the database keeps it.
///
/// ```
/// use nest_rs_database::__private::{Insert, Timestamp};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     #[column(default = 1)]
///     version: i32,
///     created_at: Timestamp,
/// }
///
/// let post = Insert::unscoped(NewPost { title: "Rust".into() });
/// assert_eq!(
///     post.statement().text(),
///     concat!(
///         r#"INSERT INTO "post" AS t1 ("id", "title", "version", "created_at") "#,
///         "VALUES (DEFAULT, $1::text, $2::integer, $3::timestamptz) ",
///         r#"RETURNING t1."id", t1."title", t1."version", t1."created_at""#,
///     )
/// );
/// ```
#[must_use = "nothing is written until it runs"]
pub struct Insert<E> {
    /// What its caller gives.
    pub(crate) changes: Changeset,
    of: PhantomData<fn() -> E>,
}

impl<E: Entity> Insert<E> {
    /// `new`, whoever asks: what a caller may insert comes with `Repo`.
    pub fn unscoped(new: impl Insertable<Entity = E>) -> Self {
        let mut changes = Changeset::default();
        new.write(&mut changes);
        Self {
            changes,
            of: PhantomData,
        }
    }

    /// `what`, a column or a group whole, becomes `value`, whatever was said of it before: the
    /// key and the dates among them.
    pub fn set<V, S>(self, what: impl Settable<E, (), V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, (), V, S>, value: Option<V>) -> Self {
        self.changes.set_if_some(what, value);
        self
    }

    /// It, or the live row already holding what it gives `key`, left as it stands: a unique
    /// column, or a tuple of the columns one `unique(…)` names.
    pub fn or_existing(self, key: impl UniqueKey<E>) -> InsertOrExisting<E> {
        InsertOrExisting::new(self, key)
    }

    /// It, or the live row already holding what it gives `key`, updated.
    pub fn or_update(self, key: impl UniqueKey<E>) -> InsertOrUpdate<E> {
        InsertOrUpdate::new(self, key)
    }

    /// The whole row: what fills a column by itself, then what the caller gives.
    pub(crate) fn row(&self) -> Changeset {
        let (entity, mut row) = (E::info(), Changeset::default());
        row.stamp(
            entity,
            entity.created_at.into_iter().chain(entity.updated_at),
        );
        E::fill(&mut row);
        row.put_all(self.changes.clone());
        row
    }

    /// The statement that inserts it.
    pub fn statement(self) -> Statement {
        table::insert(E::info(), self.row())
    }

    /// Insert it.
    pub async fn run(self, lease: &mut Lease) -> Result<E, EngineError> {
        lease.inserted(self.statement(), E::info(), E::read).await
    }

    /// Insert it, unless a live row holds what it gives `key`: that one is then answered as it
    /// stands.
    pub(crate) async fn run_or_read(
        self,
        key: &[ColumnName],
        lease: &mut Lease,
    ) -> Result<Insertion<E>, EngineError> {
        let (entity, row) = (E::info(), self.row());
        // A null equals nothing, so an insert holding one in its key meets no row.
        let held = |(column, to)| Node::compare(Expr::Column(column), Op::Eq, to);
        let mut met = Criteria::default();
        met.conditions.extend(row.given(key).map(held));
        let met = Statement::rows(entity, RowFilter::unscoped(), met);
        let insert = table::insert_unless_met(entity, row.clone(), key);
        lease
            .in_transaction(async |lease: &mut Lease| {
                if let Some(new) = lease.one(insert, entity, E::read).await? {
                    return Ok(Insertion::New(new));
                }
                if let Some(met) = lease.one(met, entity, E::read).await? {
                    return Ok(Insertion::Existing(met));
                }
                // No row holds the key, or none does since: the plain insert says what kept it out.
                let plain = lease.inserted(table::insert(entity, row), entity, E::read);
                plain.await.map(Insertion::New)
            })
            .await
    }
}
