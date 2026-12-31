use std::any::TypeId;
use std::marker::PhantomData;
use std::slice;

use nest_rs_authz::__private::{
    WrittenRow, found_row, is_outside, visitors_read_unnamed, written_row,
};
use nest_rs_authz::{Action, Predicate, current_ability};
use nest_rs_database::{ExecutorScope, atomic, current_executor_scope};
use sea_orm::sea_query::{
    Alias, Asterisk, CommonTableExpression, Condition, Expr, ExprTrait, FromValueTuple, Func,
    InsertStatement, OnConflict, Query, ReturningClause, UpdateStatement, WithQuery,
};
use sea_orm::{
    ActiveModelBehavior, ActiveModelTrait, ActiveValue, ColumnTrait, ConnectionTrait, DbBackend,
    DbErr, Delete, DeleteResult, EntityName, EntityTrait, FromQueryResult, IdenStatic, Insert,
    IntoActiveModel, Iterable, ModelTrait, PrimaryKeyToColumn, PrimaryKeyTrait, QueryFilter,
    QueryTrait, Select, Update, UpdateMany, ValidatedUpdateOne, Value,
};

use crate::column_default::fill_column_defaults;
use crate::contained::contained_values;
use crate::error::{RepoError, write_refused};
use crate::executor::{SeaOrmExecutor, current_executor};
use crate::insertion::Insertion;
use crate::readable::{Reached, kept_for_replies};
use crate::select::RepoSelect;
use crate::soft_delete::{SoftDeletable, live_condition_of, tombstone_column};
use crate::upsertion::Upsertion;

/// Row-level filter for `action` on `E`: the ambient ability's condition, and,
/// for every action but [`Create`](Action::Create) and
/// [`Delete`](Action::Delete), the one hiding the tombstones of an entity
/// declared `#[expose(..., soft_delete)]`. A worker/system (`Job`) executor is
/// the sole path without an ability that the ability leaves unscoped; every
/// other one — request-scoped or untagged — denies all rows (fail-closed).
///
/// `Create` checks a fresh row against the ability alone, so a row inserted
/// already deleted (an archive import) is no denial. `Delete` reaches a
/// tombstoned row: [`Repo::delete`] is the hard purge, and
/// [`Repo::soft_delete`] stays idempotent.
pub fn scope_for<E: EntityTrait>(action: Action) -> Condition {
    live_within::<E>(action, ability_scope::<E>(action))
}

/// `scope`, hiding the tombstones of a soft-deletable `E` from every action but
/// `Create` and `Delete` ([`scope_for`]).
fn live_within<E: EntityTrait>(action: Action, scope: Condition) -> Condition {
    if matches!(action, Action::Create | Action::Delete) {
        return scope;
    }
    match live_condition_of::<E>() {
        Some(live) => Condition::all().add(scope).add(live),
        None => scope,
    }
}

/// The ambient ability's condition for `action` on `E`, alone.
pub(crate) fn ability_scope<E: EntityTrait>(action: Action) -> Condition {
    match current_ability() {
        Some(ability) => ability.condition_for::<E>(action),
        None if current_executor_scope() == Some(ExecutorScope::Job) => Condition::all(),
        None => {
            denying_for_want_of_an_ability::<E>(action);
            Predicate::<E>::Deny.to_condition()
        }
    }
}

/// What a write holds a row it finds, or created, to: [`scope_for`], or, under a grant
/// whose `.fields` narrows what its action writes, the rows on which the grants
/// permit each column of `chosen`
/// ([`condition_for_columns`](nest_rs_authz::Ability::condition_for_columns)),
/// refused by name when none does, which sends nothing. `chosen` is read before a hook,
/// a pin or a default fills the row: what they set is the server's. A delete chooses none.
/// A job holds no ability and no column is withheld from it.
pub(crate) fn write_scope<E: EntityTrait>(
    action: Action,
    chosen: &[E::Column],
) -> Result<Condition, DbErr> {
    let Some(ability) = current_ability() else {
        return Ok(scope_for::<E>(action));
    };
    let chosen = if ability.grants_every_column(action, TypeId::of::<E>()) {
        &[]
    } else {
        chosen
    };
    match found_row::<E>(&ability, action, chosen) {
        Ok(scope) => Ok(live_within::<E>(action, scope)),
        Err(refused) => {
            let table = E::default().table_name();
            tracing::warn!(
                target: crate::target::ORM,
                entity = table,
                action = action.as_str(),
                columns = refused.columns.join(","),
                "access denied — a column the caller's grants withhold",
            );
            let statement = match action {
                Action::Create => "insert",
                _ => "update",
            };
            Err(write_refused(statement, table, &refused.columns))
        }
    }
}

/// The columns a write chooses. Never the key, which addresses the row on an update
/// and which a `Uuid` input seeds on a create: a grant's `when` holds it. A null on a
/// create is no choice either, an input lowering a member it did not carry to one.
pub(crate) fn chosen_columns<A: ActiveModelTrait>(
    action: Action,
    active: &A,
) -> Vec<<A::Entity as EntityTrait>::Column> {
    <A::Entity as EntityTrait>::Column::iter()
        .filter(|&column| {
            <A::Entity as EntityTrait>::PrimaryKey::from_column(column).is_none()
                && match active.get(column) {
                    ActiveValue::Set(value) => action != Action::Create || value != value.as_null(),
                    ActiveValue::Unchanged(_) | ActiveValue::NotSet => false,
                }
        })
        .collect()
}

/// Whether what `active` writes puts its row out of its caller's grants on its own, `chosen` being
/// the columns its caller set. Sent, it would meet the table's unique keys before its scope, and
/// tell of a key held out of its caller's reach. A null on a create is no value of its caller's,
/// as [`chosen_columns`] says, and a primary key is one on a create alone: any other write
/// addresses its row by it.
pub(crate) fn sends_out_of_scope<A: ActiveModelTrait>(
    action: Action,
    chosen: &[<A::Entity as EntityTrait>::Column],
    active: &A,
) -> bool {
    let creates = action == Action::Create;
    let is_key = |column| <A::Entity as EntityTrait>::PrimaryKey::from_column(column).is_some();
    current_ability().is_some_and(|ability| {
        is_outside::<A::Entity>(&ability, action, chosen, &|column| {
            if !creates && is_key(column) {
                return None;
            }
            let sent = match active.get(column) {
                ActiveValue::Set(value) => value,
                ActiveValue::Unchanged(value) if creates => value,
                ActiveValue::Unchanged(_) | ActiveValue::NotSet => return None,
            };
            (!creates || sent.is_some()).then_some(sent)
        })
    })
}

/// Whether no row of `E` can pass `action`'s scope, known without a statement:
/// the ability bars the class — no grant, or a denial nothing narrows — or
/// none is ambient outside a job.
pub(crate) fn barred_from_class<E: EntityTrait>(action: Action) -> bool {
    match current_ability() {
        Some(ability) => !ability.can_class(action, TypeId::of::<E>()),
        None if current_executor_scope() == Some(ExecutorScope::Job) => false,
        None => {
            denying_for_want_of_an_ability::<E>(action);
            true
        }
    }
}

/// The route answers `200 []`, or the write `RecordNotUpdated`, which reads as a
/// business bug: this event is the only place the cause shows.
fn denying_for_want_of_an_ability<E: EntityTrait>(action: Action) {
    if visitors_read_unnamed() {
        tracing::warn!(
            target: crate::target::ORM,
            entity = E::default().table_name(),
            action = action.as_str(),
            scope = current_executor_scope().map(ExecutorScope::as_str),
            hint = "a visitor reads only inside the unit naming its read, #[public(Read, Entity)]: \
                    a nested GraphQL field or a relation's batch names none and takes no posture, \
                    so read it in that unit, or answer it to a caller a token backs",
            "a visitor's read outside the unit naming it — denying all rows",
        );
        return;
    }
    tracing::warn!(
        target: crate::target::ORM,
        entity = E::default().table_name(),
        action = action.as_str(),
        scope = current_executor_scope().map(ExecutorScope::as_str),
        hint = "bind #[use_guards(AuthnGuard, AuthzGuard)], and declare what this unit reads: \
                #[authorize(Read, Entity)], or #[public(Read, Entity)] where a caller with no \
                credential is admitted; a websocket connection hook declares none, so read it \
                in a message",
        "no ambient Ability outside a worker job — denying all rows",
    );
}

/// The key a host whose generated code runs `Repo` requires — a `#[crud]`
/// host, a route or a field loading a bound row, the service an exposed
/// entity names for its loaders — with its label: the unit of work its
/// executor comes from, so a host reached with no binding fails the boot
/// instead of every call.
pub fn unit_of_work_required() -> (std::any::TypeId, &'static str) {
    (
        std::any::TypeId::of::<std::sync::Arc<dyn nest_rs_database::UnitOfWork>>(),
        "dyn UnitOfWork",
    )
}

/// Repository over entity `E`, bound to the ambient request executor and ability.
///
/// It hands out no connection and no statement: every statement it runs carries
/// the ambient ability's filter ([`RepoSelect`]), or goes through an escape named
/// for its bar. A query of a service's own on the unit's executor does not compile:
///
/// ```compile_fail,E0624
/// # mod widget {
/// #     use sea_orm::entity::prelude::*;
/// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
/// #     #[sea_orm(table_name = "widgets")]
/// #     pub struct Model {
/// #         #[sea_orm(primary_key)]
/// #         pub id: i32,
/// #     }
/// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
/// #     pub enum Relation {}
/// #     impl ActiveModelBehavior for ActiveModel {}
/// # }
/// # use nest_rs_seaorm::Repo;
/// # use sea_orm::EntityTrait;
/// # async fn every_row() -> Result<(), sea_orm::DbErr> {
/// let unfiltered = widget::Entity::find()
///     .all(&Repo::<widget::Entity>::conn()?)
///     .await?;
/// # Ok(())
/// # }
/// ```
pub struct Repo<E: EntityTrait>(PhantomData<fn() -> E>);

impl<E: EntityTrait> Repo<E> {
    /// The ambient executor (transaction when open, else the pool) every `Repo`
    /// statement runs on, or the error naming the bindings that install one.
    pub(crate) fn conn() -> Result<SeaOrmExecutor, DbErr> {
        current_executor().ok_or_else(|| {
            // Logged: on the wire it is the opaque `INTERNAL` answer.
            const HINT: &str = "a Repo query runs against the executor of the unit of work its \
                 edge runs it in — an HTTP request, a WS message or hook, an MCP operation, a \
                 queue attempt, a scheduled tick, a listener call, a lifecycle hook — which each \
                 opens through the bound `dyn UnitOfWork`, SeaOrmDatabaseModule's; a dataloader \
                 batch, a streaming body and after-commit work run on the pool of the unit they \
                 continue, a task spawned off a unit carries none, so it opens its own, and a \
                 binary of the app runs its services in `App::system_unit` — no unit of work runs \
                 on this path";
            tracing::error!(
                target: crate::target::ORM,
                entity = E::default().table_name(),
                hint = HINT,
                "no ambient database executor",
            );
            DbErr::Custom(format!("no ambient database executor — {HINT}"))
        })
    }

    /// Every row of `E` the caller may [`Read`](Action::Read), soft-deleted rows
    /// left out.
    pub async fn all() -> Result<Vec<E::Model>, RepoError> {
        Self::scoped(Action::Read).all().await
    }

    /// A row by primary key, returned only if the caller may
    /// [`Read`](Action::Read) it. A row outside the caller's scope reads as
    /// `None` — never leaking its existence.
    pub async fn find_by_id(
        id: <E::PrimaryKey as PrimaryKeyTrait>::ValueType,
    ) -> Result<Option<E::Model>, RepoError> {
        RepoSelect::new(E::find_by_id(id))
            .held_to(Action::Read, scope_for::<E>(Action::Read))
            .one()
            .await
    }

    /// The rows the caller may `action` ([`scope_for`]), for a custom query:
    /// chain the select's filters, orders and limits, then run it on the ambient
    /// executor.
    ///
    /// A reply shows a row found for another action only where the caller may
    /// [`Read`](Action::Read) it: where its columns do not say, one statement more asks,
    /// for each 500 rows, by their keys. Those rules are the ones this was called under: run
    /// inside [`with_ability`](nest_rs_authz::with_ability), it asks.
    pub fn scoped(action: Action) -> RepoSelect<E> {
        RepoSelect::new(E::find()).held_to(action, scope_for::<E>(action))
    }

    /// The rows the caller may `action` **with their soft-deleted rows**, which
    /// every other read hides but one [`scoped`](Self::scoped) to a delete or a
    /// create ([`scope_for`]). In a job it reads every row, as `scoped` does.
    ///
    /// Bar: the deleted row is what the caller is after — an administrator's
    /// view of deleted records, a retention job — never a read that means to
    /// show live rows. It reads a tombstone only: no `Repo` write un-deletes
    /// one, since [`update`](Self::update) hides it too; a restore write is
    /// planned.
    pub fn with_tombstones(action: Action) -> RepoSelect<E> {
        RepoSelect::new(E::find()).held_to(action, ability_scope::<E>(action))
    }

    /// Whether the caller may `action` this row, decided in SQL: one query on
    /// its primary key under the action's own condition, which decides a
    /// relational rule [`Ability::can`](nest_rs_authz::Ability::can) cannot
    /// see on the model alone.
    ///
    /// The instance check for a model read for another action — `Update` on a
    /// row read for `Read`. A row gone since it was read answers `false`, and
    /// so does every row when the scope denies all of them
    /// ([`scope_for`]).
    pub async fn can(action: Action, model: &E::Model) -> Result<bool, RepoError> {
        let allowed = Self::scoped(action)
            .within(pk_condition::<E>(model))
            .exists()
            .await?;
        tracing::trace!(
            target: crate::target::ORM,
            entity = E::default().table_name(),
            action = action.as_str(),
            allowed,
            "instance check",
        );
        Ok(allowed)
    }

    /// The rows of `E` **with no ambient ability filter**, for the three
    /// sanctioned ability-less reads only; every other read uses
    /// [`scoped`](Self::scoped):
    ///
    /// 1. **Pre-authentication** credential lookup, before any principal exists.
    /// 2. **Access binding** (`CrudService::access`), which must tell `Denied`
    ///    from `Missing` and applies the ability check itself.
    /// 3. **Global uniqueness probes**
    ///    ([`resolve_unique_slug`](crate::resolve_unique_slug)), over rows the
    ///    caller cannot see too.
    ///
    /// **Not** a signature-authenticated webhook: none exists, and one first
    /// needs raw-body HMAC-SHA256 verification in a `Guard`, a constant-time
    /// compare, a replay window, fail-closed secret handling and a denial `warn`.
    ///
    /// Soft-deleted rows stay hidden: hiding them is no authorization filter,
    /// and a deleted account must not sign in. It runs on the ambient executor
    /// like every other read.
    pub fn unscoped() -> RepoSelect<E> {
        RepoSelect::new(live_rows(E::find()))
    }

    /// The by-primary-key analog of [`unscoped`](Self::unscoped), under the same
    /// bar.
    pub fn unscoped_by_id(id: <E::PrimaryKey as PrimaryKeyTrait>::ValueType) -> RepoSelect<E> {
        RepoSelect::new(live_rows(E::find_by_id(id)))
    }

    /// System **write** — the write pendant of [`unscoped`](Self::unscoped): an
    /// insert with no ability filter, on the ambient executor.
    ///
    /// Bar: **pre-principal provisioning** (a social-login user) and
    /// principal-less system work. Every authorized create goes through
    /// [`Creatable::create_from_active`](crate::Creatable).
    ///
    /// A column the row leaves unset takes the default its `#[expose]` entity
    /// declares: a v7 UUID for a `Uuid` key, its `#[expose(default = …)]` for
    /// any other.
    pub async fn insert_unscoped(mut active: E::ActiveModel) -> Result<E::Model, RepoError>
    where
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        let conn = Self::conn()?;
        fill_column_defaults::<E>(&mut active);
        tracing::trace!(
            target: crate::target::ORM,
            entity = E::default().table_name(),
            "insert unscoped",
        );
        insert_contained::<E>(active, &conn, |_| Ok(())).await
    }

    /// [`insert_unscoped`](Self::insert_unscoped), unless a live row already
    /// holds the row's values of the unique `key`: then nothing is written and
    /// that row is returned, [`Insertion::Existing`]. The conflict is absorbed
    /// by the statement itself — `INSERT … ON CONFLICT (key) DO NOTHING
    /// RETURNING`, then a read of the row holding the key — so it never aborts
    /// the unit's transaction, and no savepoint wraps it.
    ///
    /// Bar: [`insert_unscoped`](Self::insert_unscoped)'s — pre-principal
    /// provisioning and principal-less system work — where a concurrent
    /// caller may have inserted the same key first (a social login's user and
    /// its identity link). The key needs a unique index over exactly its
    /// columns; on an entity declared `soft_delete`, one over its live rows
    /// alone (`WHERE deleted_at IS NULL`) is inferred too, and a tombstone is
    /// never returned.
    ///
    /// Refused as [`RepoError::Other`] before anything is sent: a key column the
    /// row leaves unset, or its `before_save` unsets, and, on an entity declared
    /// `soft_delete`, a non-null stamp before the hook or after it — the key is
    /// met among live rows alone, so a tombstone written beside the live row
    /// holding it would never be met. The row holding the key is read by what
    /// that hook returned, the values the insert sends. When
    /// no live row holds the key after all — a
    /// tombstone a unique index counts holds it, or the row was deleted since
    /// — the insert is sent again inside a savepoint, so its own outcome
    /// stands: the row, or the violation it meets
    /// ([`RepoError::UniqueViolation`]).
    ///
    /// ```
    /// # mod identity {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "user_identity")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key, auto_increment = false)]
    /// #         pub id: Uuid,
    /// #         pub provider: String,
    /// #         pub subject: String,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// use nest_rs_seaorm::{Insertion, Repo, RepoError};
    /// use sea_orm::Set;
    ///
    /// async fn link(provider: &str, subject: &str) -> Result<bool, RepoError> {
    ///     let link = identity::ActiveModel {
    ///         provider: Set(provider.to_owned()),
    ///         subject: Set(subject.to_owned()),
    ///         ..Default::default()
    ///     };
    ///     let key = [identity::Column::Provider, identity::Column::Subject];
    ///     match Repo::<identity::Entity>::insert_unscoped_or_existing(link, key).await? {
    ///         Insertion::New(_) => Ok(true),
    ///         Insertion::Existing(_) => Ok(false),
    ///     }
    /// }
    /// ```
    pub async fn insert_unscoped_or_existing<const N: usize>(
        active: E::ActiveModel,
        key: [E::Column; N],
    ) -> Result<Insertion<E::Model>, RepoError>
    where
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        const {
            assert!(
                N > 0,
                "an on-conflict insert names the unique key it may meet"
            )
        };
        let conn = Self::conn()?;
        let (active, held) = on_conflict_row_of::<E, N>(active, key, &conn).await?;
        let entity = E::default().table_name();
        // sea-orm 2.0's single-row `exec_with_returning`, `TryInsert`'s included,
        // answers `RecordNotFound` to an empty `RETURNING`: only the list form
        // tells the met key from a failure.
        let inserted = absorbing_conflicts_on::<E>(active.clone(), key)
            .exec_with_returning_many(&conn)
            .await?;
        let model = match inserted.into_iter().next() {
            Some(model) => model,
            None => {
                if let Some(existing) = Self::unscoped().within(held).one().await? {
                    tracing::trace!(target: crate::target::ORM, entity, "insert unscoped met its key");
                    return Ok(Insertion::Existing(existing));
                }
                atomic(async move {
                    let conn = Self::conn()?;
                    Ok::<_, RepoError>(E::insert(active).exec_with_returning(&conn).await?)
                })
                .await?
            }
        };
        tracing::trace!(target: crate::target::ORM, entity, "insert unscoped");
        Ok(Insertion::New(
            E::ActiveModel::after_save(model, &conn, true).await?,
        ))
    }

    /// [`insert_unscoped`](Self::insert_unscoped), or — when a live row already
    /// holds the row's values of the unique `key` — that row updated, in one
    /// statement: `INSERT … ON CONFLICT (key) DO UPDATE SET … RETURNING`. The row
    /// as it stands after the statement is returned: [`Upsertion::New`] when it was
    /// inserted, [`Upsertion::Updated`] when it held the key, and `after_save` is
    /// handed `true` or `false` to match.
    ///
    /// Bar: [`insert_unscoped`](Self::insert_unscoped)'s — principal-less system
    /// work — where the row is a projection keyed by a natural key that a
    /// redelivered message or a re-imported file writes again (an event
    /// normalized twice, a ledger line imported twice), so the second write
    /// must land on the first row instead of failing or duplicating it.
    ///
    /// The `SET` list is read off `active` as its caller hands it, before a column
    /// default or `before_save` fills it: every column it sets but the `key`
    /// columns, the primary key, the soft-delete stamp and a `timestamps` entity's
    /// `created_at`, which an insert alone writes; then a `timestamps` entity's
    /// `updated_at`, always, at the instant its hook stamped. A listed column the
    /// hook leaves unset is dropped, so no default or `NULL` overwrites a stored
    /// value; with nothing else to set, a met row is returned as it stands.
    /// `before_save(.., true)` runs once.
    ///
    /// The key needs a unique index over exactly its columns (on an entity
    /// declared `soft_delete`, one over its live rows is inferred too), and the row
    /// is refused before anything is sent as
    /// [`insert_unscoped_or_existing`](Self::insert_unscoped_or_existing) refuses
    /// it. The update never lands on a tombstone: where one holds the key, the
    /// insert is sent again inside a savepoint and its own outcome stands, the row
    /// or [`RepoError::UniqueViolation`].
    pub async fn upsert_unscoped<const N: usize>(
        active: E::ActiveModel,
        key: [E::Column; N],
    ) -> Result<Upsertion<E::Model>, RepoError>
    where
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        const { assert!(N > 0, "an upsert names the unique key it may meet") };
        let conn = Self::conn()?;
        let (active, insert) = upsert_of::<E, N>(active, key, &conn).await?;
        let statement = telling_new_from_updated::<E>(insert, conn.get_database_backend());
        let (model, inserted) = match conn.query_one(&statement).await? {
            Some(row) => (
                E::Model::from_query_result(&row, "")?,
                row.try_get_by_index::<bool>(E::Column::iter().count())?,
            ),
            None => {
                let model = atomic(async move {
                    let conn = Self::conn()?;
                    Ok::<_, RepoError>(E::insert(active).exec_with_returning(&conn).await?)
                })
                .await?;
                (model, true)
            }
        };
        tracing::trace!(target: crate::target::ORM, entity = E::default().table_name(), inserted, "upsert unscoped");
        let model = E::ActiveModel::after_save(model, &conn, inserted).await?;
        Ok(if inserted {
            Upsertion::New(model)
        } else {
            Upsertion::Updated(model)
        })
    }

    /// Set `patch`'s columns on every row matching `condition` that the caller
    /// may [`Update`](Action::Update), in one `UPDATE`; answers how many rows
    /// it touched. The scope is ANDed exactly as [`update`](Self::update) ANDs
    /// it, and `condition` is held to [`RepoSelect::filter`]'s containment.
    ///
    /// Every row it writes is held as [`update`](Self::update) holds its one: a single row
    /// outside the caller's grants refuses the whole call, and a patch that leaves them on its
    /// own is refused whether or not a row matches.
    ///
    /// No row is loaded, so no [`ActiveModelBehavior`] hook runs, and a
    /// `timestamps` entity's `updated_at` is stamped in the statement.
    /// A caller no row could pass for touches nothing and answers `0`. A patch
    /// setting a primary key, the soft-delete stamp or no column is refused
    /// before any statement.
    pub async fn update_many(
        patch: E::ActiveModel,
        condition: impl sea_orm::sea_query::IntoCondition,
    ) -> Result<u64, RepoError>
    where
        E::ActiveModel: ActiveModelTrait<Entity = E> + Send,
    {
        let conn = Self::conn()?;
        let chosen = chosen_columns(Action::Update, &patch);
        let outside = sends_out_of_scope(Action::Update, &chosen, &patch);
        let Some(update) = Self::patching(patch, condition.into_condition())? else {
            return Ok(0);
        };
        let touched = match held_as_written::<E>(&chosen) {
            Some(written) if outside => return Err(refused_unsent::<E>(&conn, &written)),
            Some(written) => patch_within::<E>(&conn, update.into_query(), written).await?,
            None => update.exec(&conn).await?.rows_affected,
        };
        tracing::trace!(target: crate::target::ORM, entity = E::default().table_name(), touched, "update many");
        Ok(touched)
    }

    /// `patch`'s statement over the rows `condition` matches within the caller's
    /// scope, `timestamps`' `updated_at` stamped past the grants, or `None` when no
    /// row can pass it. Refused before any statement: a
    /// primary key, which addresses a row; the soft-delete stamp, since `Repo` has
    /// no scoped bulk delete and no write un-deletes a row; a patch setting nothing.
    fn patching(
        mut patch: E::ActiveModel,
        condition: Condition,
    ) -> Result<Option<UpdateMany<E>>, DbErr>
    where
        E::ActiveModel: ActiveModelTrait<Entity = E>,
    {
        let table = E::default().table_name();
        let is_set = |column| matches!(patch.get(column), ActiveValue::Set(_));
        if let Some(key) = E::PrimaryKey::iter()
            .map(PrimaryKeyToColumn::into_column)
            .find(|&column| is_set(column))
        {
            return Err(DbErr::Custom(format!(
                "a bulk patch sets {table}.{}, a primary key: a key addresses a row and is \
                 never rewritten — refused before any statement",
                key.as_str()
            )));
        }
        if let Some(stamp) = tombstone_column::<E>().filter(|&column| is_set(column)) {
            return Err(DbErr::Custom(format!(
                "a bulk patch sets {table}.{}, the soft-delete stamp: Repo has no scoped bulk \
                 delete and no write un-deletes a row — refused before any statement",
                stamp.as_str()
            )));
        }
        if !E::Column::iter().any(is_set) {
            return Err(DbErr::Custom(format!(
                "a bulk patch of {table} sets no column — refused before any statement"
            )));
        }
        if barred_from_class::<E>(Action::Update) {
            return Ok(None);
        }
        let scope = write_scope::<E>(Action::Update, &chosen_columns(Action::Update, &patch))?;
        if let Some(column) = crate::timestamps::updated_at_column::<E>() {
            patch.try_set(column, Value::from(crate::now()))?;
        }
        contained_values(&patch)?;
        let asked = Condition::all().add(crate::contained::asked_anew(condition.into()));
        let operand = crate::contained::contained(asked).map_err(crate::contained::refused::<E>)?;
        let mut update = E::update_many().set(patch).filter(scope);
        if let Some(operand) = operand {
            update = update.filter(operand);
        }
        Ok(Some(update))
    }

    /// Update a row, gated by `condition_for(Update)` ANDed with the primary
    /// key: a row outside the caller's scope, or soft-deleted, is never touched
    /// and surfaces as [`RepoError::NotFound`], so a caller cannot mutate by
    /// id past its scope. An `active` setting nothing sends no `UPDATE` and hands
    /// back the row under that same scope, or the same error.
    ///
    /// Runs [`ActiveModelBehavior`], but for a caller no
    /// row could pass for (no grant, a denial nothing narrows, or a request
    /// holding no ability, as on a route whose posture names nothing), who
    /// gets the same error before any hook runs.
    ///
    /// A grant's `.fields` limits what `active` sets, its hook's stamps aside: a
    /// column no grant permits is [`RepoError::Forbidden`] naming it, before any hook
    /// runs or anything is sent, and a row whose grants do not permit each column is
    /// outside the scope.
    ///
    /// The caller's `Update` grants hold the row as the statement stored it too, its hook's,
    /// its triggers' and its generated columns included: one they do not admit answers
    /// [`RepoError::Forbidden`]. A state it may leave is said in a rule's
    /// [`from`](nest_rs_authz::RuleSpec::from). One whose values alone leave an equality or a
    /// list those grants ask is refused before it is sent, or a unique key would tell of a row
    /// held there: an absent row, or another's, answers that `Forbidden` too, in place of
    /// `NotFound`.
    ///
    /// That refusal leaves the transaction it ran in unable to commit, and so does an update
    /// dropped before it answers. Its unit goes on past an [`atomic`] block that answers for it,
    /// undone alone: `atomic(update)` for a refusal, `atomic(timeout(d, update))` for a deadline,
    /// where `timeout(d, atomic(update))` drops the block itself and fails the unit.
    ///
    /// An `active` setting a `soft_delete` entity's stamp to a value is refused as
    /// [`RepoError::Other`], naming its table and column, before the caller is
    /// barred or narrowed, any hook runs or anything is sent: a delete is
    /// [`soft_delete`](Self::soft_delete)'s, held to the `Delete` scope. A null stamp
    /// passes, as a replacement carrying back what it read sets it.
    pub async fn update<A>(active: A) -> Result<E::Model, RepoError>
    where
        A: ActiveModelTrait<Entity = E> + ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<A>,
    {
        let conn = Self::conn()?;
        no_tombstone_set_by(&active)?;
        if barred_from_class::<E>(Action::Update) {
            return Err(RepoError::NotFound);
        }
        // Read before the hook, as the scope is: what it sets is no choice of the caller's.
        let chosen = chosen_columns(Action::Update, &active);
        let scope = write_scope::<E>(Action::Update, &chosen)?;
        // The scope filter forces sea-orm's `Update::one`, which runs no hook of its own.
        let active = A::before_save(active, &conn, false).await?;
        contained_values(&active)?;
        let outside = sends_out_of_scope(Action::Update, &chosen, &active);
        let key = active.get_primary_key_value();
        let update = Update::one(active).validate()?;
        // Setting nothing, sea-orm sends no `UPDATE` and reads the row back by its key
        // alone, so the scope, on a `WHERE` never sent, would hold nothing.
        let model = if update.as_query().get_values().is_empty() {
            let key = key.ok_or(DbErr::UpdateGetPrimaryKey)?;
            E::find_by_id(<E::PrimaryKey as PrimaryKeyTrait>::ValueType::from_value_tuple(key))
                .filter(scope)
                .one(&conn)
                .await?
                .ok_or(DbErr::RecordNotUpdated)?
        } else if let Some(written) = held_as_written::<E>(&chosen) {
            if outside {
                return Err(refused_unsent::<E>(&conn, &written));
            }
            update_within::<E>(&conn, update.filter(scope).into_query(), written).await?
        } else {
            update.filter(scope).exec(&conn).await?
        };
        let row = A::after_save(model, &conn, false).await?;
        kept_for_replies::<E>(Reached::Otherwise, slice::from_ref(&row)).await?;
        Ok(row)
    }

    /// Delete a row, gated by `condition_for(Delete)` ANDed with the primary
    /// key. A row outside the caller's scope is not deleted; the returned
    /// [`DeleteResult::rows_affected`] is `0` when the scope (or the row's
    /// absence) excluded it — the caller decides whether that is a denial.
    pub async fn delete<A, M>(model: M) -> Result<DeleteResult, RepoError>
    where
        A: ActiveModelTrait<Entity = E> + Send,
        M: IntoActiveModel<A> + Send,
    {
        let conn = Self::conn()?;
        Ok(Delete::one(model)
            .validate()?
            .filter(write_scope::<E>(Action::Delete, &[])?)
            .exec(&conn)
            .await?)
    }

    /// Soft-delete a loaded row: stamp its `deleted_at` with `now()` in the request
    /// transaction, gated by `condition_for(Delete)` ANDed with the primary key.
    /// Hard purge stays on [`Self::delete`]. A caller no row could pass for gets
    /// [`RepoError::NotFound`] before any hook runs, as [`update`](Self::update), and
    /// a row outside the scope, or gone, gets it after.
    ///
    /// `E` is declared `#[expose(..., soft_delete)]`, whose `deleted_at` is the
    /// column stamped. `before_save(.., false)` runs on the row as loaded, before the
    /// stamp and without it; the statement sets what the hook set and the stamp,
    /// nothing else of the row as loaded, so no column is written under the `Delete`
    /// scope that an update would hold to `Update`'s. On an entity declared
    /// `timestamps`, `updated_at` takes the stamp's instant, over the hook's.
    /// `after_save(.., false)` then runs on the row stamped, which is
    /// hidden from every read but [`with_tombstones`](Self::with_tombstones) and
    /// one scoped to a delete or a create ([`scope_for`]).
    ///
    /// On a row already a tombstone the call answers `Ok` and writes nothing — no
    /// new stamp, no column the hook set — and `after_save` does not run;
    /// `before_save` has run by then, as the statement is what tells a tombstone.
    ///
    /// ```
    /// # use nest_rs_seaorm::{Repo, RepoError};
    /// # mod post {
    /// #     use nest_rs_seaorm::expose;
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[expose(name = "Post", soft_delete)]
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         #[expose]
    /// #         pub id: i32,
    /// #         pub title: String,
    /// #         pub deleted_at: Option<DateTimeWithTimeZone>,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// async fn retire(post: post::Model) -> Result<(), RepoError> {
    ///     Repo::<post::Entity>::soft_delete(post).await
    /// }
    /// ```
    ///
    /// A row rewritten before its delete does not compile:
    ///
    /// ```compile_fail,E0308
    /// # use nest_rs_seaorm::{Repo, RepoError};
    /// # mod post {
    /// #     use nest_rs_seaorm::expose;
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[expose(name = "Post", soft_delete)]
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "posts")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         #[expose]
    /// #         pub id: i32,
    /// #         pub title: String,
    /// #         pub deleted_at: Option<DateTimeWithTimeZone>,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # use sea_orm::Set;
    /// async fn retire(post: post::Model) -> Result<(), RepoError> {
    ///     let mut rewritten: post::ActiveModel = post.into();
    ///     rewritten.title = Set("rewritten".to_owned());
    ///     Repo::<post::Entity>::soft_delete(rewritten).await
    /// }
    /// ```
    pub async fn soft_delete(model: E::Model) -> Result<(), RepoError>
    where
        E: SoftDeletable,
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        Self::stamp_tombstone(model, E::deleted_at_column())
            .await
            .map(drop)
    }

    /// [`soft_delete`](Self::soft_delete) on the column `Deletable::delete` reads off
    /// the registry, where no bound names the entity's declaration. Answers whether it
    /// stamped: `false` for a row already tombstoned, which it leaves as it stands.
    pub(crate) async fn stamp_tombstone(
        model: E::Model,
        stamp: E::Column,
    ) -> Result<bool, RepoError>
    where
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        let conn = Self::conn()?;
        if barred_from_class::<E>(Action::Delete) {
            return Err(RepoError::NotFound);
        }
        // A soft delete's stamp is the framework's, whatever a grant's `.fields` say.
        let scope = write_scope::<E>(Action::Delete, &[])?;
        let row = pk_condition::<E>(&model);
        let active = E::ActiveModel::before_save(model.into_active_model(), &conn, false).await?;
        match tombstoning::<E>(active, stamp, scope.clone())?
            .exec(&conn)
            .await
        {
            Ok(model) => {
                E::ActiveModel::after_save(model, &conn, false).await?;
                Ok(true)
            }
            Err(DbErr::RecordNotUpdated) => {
                let tombstone = E::find()
                    .filter(row)
                    .filter(scope)
                    .filter(stamp.is_not_null())
                    .one(&conn)
                    .await?;
                match tombstone {
                    Some(_) => Ok(false),
                    None => Err(RepoError::NotFound),
                }
            }
            Err(err) => Err(err.into()),
        }
    }
}

/// The rows holding `active`'s values of `key`, or the column it leaves unset.
fn holding_key_of<E: EntityTrait>(
    active: &E::ActiveModel,
    key: impl IntoIterator<Item = E::Column>,
) -> Result<Condition, DbErr> {
    key.into_iter().try_fold(Condition::all(), |held, column| {
        let value = active
            .get(column)
            .into_value()
            .ok_or_else(|| DbErr::AttrNotSet(column.as_str().to_owned()))?;
        Ok(held.add(column.eq(value)))
    })
}

/// `active`'s insert, doing nothing on a conflict over `key` — over the live
/// rows of a soft-deletable `E`, so a partial index over them is inferred.
fn absorbing_conflicts_on<E: EntityTrait>(
    active: E::ActiveModel,
    key: impl IntoIterator<Item = E::Column>,
) -> Insert<E::ActiveModel> {
    let mut on_conflict = OnConflict::columns(key);
    on_conflict.do_nothing();
    if let Some(tombstone) = tombstone_column::<E>() {
        on_conflict.target_and_where(Expr::col(tombstone).is_null());
    }
    E::insert(active).on_conflict(on_conflict)
}

/// The columns [`Repo::upsert_unscoped`] overwrites on a met key because its caller
/// set them, `updated_at` aside.
fn overwritten_by<E: EntityTrait>(active: &E::ActiveModel, key: &[E::Column]) -> Vec<E::Column> {
    let kept: Vec<E::Column> = key
        .iter()
        .copied()
        .chain(E::PrimaryKey::iter().map(PrimaryKeyToColumn::into_column))
        .chain(tombstone_column::<E>())
        .chain(crate::timestamps::created_at_column::<E>())
        .collect();
    E::Column::iter()
        .filter(|column| matches!(active.get(*column), ActiveValue::Set(_)))
        .filter(|column| !kept.iter().any(|k| k.as_str() == column.as_str()))
        .collect()
}

/// `active` made ready as an on-conflict insert over `key`, and the rows holding its
/// key: the column defaults, then `before_save`, an unset key column or a non-null
/// soft-delete stamp refused before and after the hook, so nothing is sent.
async fn on_conflict_row_of<E, const N: usize>(
    mut active: E::ActiveModel,
    key: [E::Column; N],
    conn: &SeaOrmExecutor,
) -> Result<(E::ActiveModel, Condition), DbErr>
where
    E: EntityTrait,
    E::ActiveModel: ActiveModelBehavior + Send,
    E::Model: IntoActiveModel<E::ActiveModel>,
{
    fill_column_defaults::<E>(&mut active);
    holding_key_of::<E>(&active, key)?;
    live_row_of::<E>(&active)?;
    let active = E::ActiveModel::before_save(active, conn, true).await?;
    contained_values(&active)?;
    let held = holding_key_of::<E>(&active, key)?;
    live_row_of::<E>(&active)?;
    Ok((active, held))
}

/// `active` made ready as an insert, and the upsert sending it: the overwritten
/// columns read off what the caller set, before [`on_conflict_row_of`] fills the row.
async fn upsert_of<E, const N: usize>(
    active: E::ActiveModel,
    key: [E::Column; N],
    conn: &SeaOrmExecutor,
) -> Result<(E::ActiveModel, Insert<E::ActiveModel>), DbErr>
where
    E: EntityTrait,
    E::ActiveModel: ActiveModelBehavior + Send,
    E::Model: IntoActiveModel<E::ActiveModel>,
{
    let chosen = overwritten_by::<E>(&active, &key);
    let (active, _) = on_conflict_row_of::<E, N>(active, key, conn).await?;
    let insert = overwriting_conflicts_on::<E>(active.clone(), key, chosen);
    Ok((active, insert))
}

/// Refused when `active` carries a non-null soft-delete stamp: an on-conflict insert
/// meets its key among live rows alone, so a tombstone it wrote would never be met.
fn live_row_of<E: EntityTrait>(active: &E::ActiveModel) -> Result<(), DbErr> {
    let Some(column) = tombstone_column::<E>() else {
        return Ok(());
    };
    if active
        .get(column)
        .into_value()
        .is_some_and(|value| value != value.as_null())
    {
        return Err(DbErr::Custom(format!(
            "an on-conflict insert carries {}.{}, the soft-delete stamp: it writes a live \
             row, the only one its key meets — refused before any statement",
            E::default().table_name(),
            column.as_str(),
        )));
    }
    Ok(())
}

/// A soft delete's statement: `stamp` set to now over whatever `active` held there, and
/// a `timestamps` entity's `updated_at` to that same instant, on the row `active`
/// addresses, within `scope`, while it is live. A tombstone matches nothing and keeps
/// its stamp.
fn tombstoning<E>(
    mut active: E::ActiveModel,
    stamp: E::Column,
    scope: Condition,
) -> Result<ValidatedUpdateOne<E::ActiveModel>, DbErr>
where
    E: EntityTrait,
    E::ActiveModel: ActiveModelTrait<Entity = E>,
{
    // One instant per save: `timestamps`' `updated_at` takes the stamp's, over the hook's.
    let now = Value::from(crate::now());
    if let Some(updated_at) = crate::timestamps::updated_at_column::<E>() {
        active.try_set(updated_at, now.clone())?;
    }
    active.try_set(stamp, now)?;
    contained_values(&active)?;
    Ok(Update::one(active)
        .validate()?
        .filter(scope)
        .filter(stamp.is_null()))
}

/// [`Repo::update`]'s refusal of a non-null soft-delete stamp.
fn no_tombstone_set_by<A: ActiveModelTrait>(active: &A) -> Result<(), DbErr> {
    let Some(column) = tombstone_column::<A::Entity>() else {
        return Ok(());
    };
    if let ActiveValue::Set(value) = active.get(column)
        && value != value.as_null()
    {
        return Err(DbErr::Custom(format!(
            "an update sets {}.{}, the soft-delete stamp: a delete is Repo::soft_delete's, \
             held to the Delete scope — refused before any statement",
            A::Entity::default().table_name(),
            column.as_str(),
        )));
    }
    Ok(())
}

/// `active`'s insert, overwriting on a conflict over `key` each `chosen` column, and
/// a `timestamps` entity's `updated_at`, that it sends — `key` itself when that
/// leaves none, so `RETURNING` still answers the row — in the entity's column order.
fn overwriting_conflicts_on<E: EntityTrait>(
    active: E::ActiveModel,
    key: impl IntoIterator<Item = E::Column> + Clone,
    chosen: Vec<E::Column>,
) -> Insert<E::ActiveModel> {
    let stamped = crate::timestamps::updated_at_column::<E>();
    let mut overwritten: Vec<E::Column> = E::Column::iter()
        .filter(|column| {
            chosen
                .iter()
                .chain(stamped.as_ref())
                .any(|c| c.as_str() == column.as_str())
        })
        .filter(|column| active.get(*column).into_value().is_some())
        .collect();
    if overwritten.is_empty() {
        let key: Vec<E::Column> = key.clone().into_iter().collect();
        overwritten = E::Column::iter()
            .filter(|column| key.iter().any(|k| k.as_str() == column.as_str()))
            .collect();
    }
    let mut on_conflict = OnConflict::columns(key);
    on_conflict.update_columns(overwritten);
    if let Some(tombstone) = tombstone_column::<E>() {
        on_conflict.target_and_where(Expr::col(tombstone).is_null());
        // Table-qualified: unqualified, the action's column is ambiguous with `excluded`.
        on_conflict.action_and_where(tombstone.is_null());
    }
    E::insert(active).on_conflict(on_conflict)
}

/// `insert` returning every column of `E`, then whether it inserted.
fn telling_new_from_updated<E: EntityTrait>(
    insert: Insert<E::ActiveModel>,
    backend: DbBackend,
) -> InsertStatement {
    // PostgreSQL 18's `RETURNING old` is null for an inserted row.
    let inserted = E::PrimaryKey::iter().fold(Condition::all(), |all, pk| {
        all.add(Expr::col((Alias::new("old"), pk.into_column())).is_null())
    });
    let mut statement = insert.into_query();
    statement.returning(returning_row_and::<E>(Expr::from(inserted), backend));
    statement
}

/// Every column of `E`, then `flag`, read by its position after them: sea-query's
/// `RETURNING` takes no alias.
fn returning_row_and<E: EntityTrait>(flag: Expr, backend: DbBackend) -> ReturningClause {
    Query::returning().exprs(
        E::Column::iter()
            .map(|c| c.select_as(c.into_returning_expr(backend)))
            .chain(std::iter::once(flag)),
    )
}

/// What `judged` answers, an update whose own statement says whether the caller's grants keep
/// what it wrote. Nothing refused, nor left unjudged by a drop, is ever committed: on the pool it
/// runs in a transaction of its own, and in a transaction it leaves that one unable to commit.
async fn unless_refused<T: Send>(
    conn: &SeaOrmExecutor,
    judged: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, RepoError> {
    if let SeaOrmExecutor::Pool(_) = conn {
        return atomic(judged).await;
    }
    let mut unjudged = Unjudged(Some(conn));
    let answer = judged.await;
    unjudged.0 = None;
    if let Err(RepoError::Forbidden { .. }) = &answer {
        conn.poison();
    }
    answer
}

/// An update under way: dropped before it answers, it poisons the transaction it runs in.
struct Unjudged<'a>(Option<&'a SeaOrmExecutor>);

impl Drop for Unjudged<'_> {
    fn drop(&mut self) {
        let Some(conn) = self.0 else { return };
        conn.poison();
        // An atomic block's own settling says it.
        if let SeaOrmExecutor::Lazy(unit) = conn {
            tracing::warn!(
                target: crate::target::ORM,
                transport = unit.transport(),
                outcome = "abandoned",
                "update abandoned before it answered; its unit cannot commit",
            );
        }
    }
}

/// What the ambient ability holds the rows an update writes to, `chosen` being the columns its
/// caller set; `None` where no rule narrows an update, and for a job, which holds no ability.
fn held_as_written<E: EntityTrait>(chosen: &[E::Column]) -> Option<WrittenRow> {
    written_row::<E>(&*current_ability()?, chosen)
}

/// Sends `update` and answers the row it stored, refused where that row does not meet `written`.
async fn update_within<E: EntityTrait>(
    conn: &SeaOrmExecutor,
    mut update: UpdateStatement,
    written: WrittenRow,
) -> Result<E::Model, RepoError> {
    unless_refused(conn, async move {
        // Read again: on the pool it is the block's.
        let conn = Repo::<E>::conn()?;
        // `= TRUE`: Postgres names a bare `EXISTS` column `exists`, which the row's own could be.
        let kept = Expr::from(written.condition).eq(true);
        update.returning(returning_row_and::<E>(kept, conn.get_database_backend()));
        let row = conn.query_one(&update).await?.ok_or(RepoError::NotFound)?;
        if row.try_get_by_index::<Option<bool>>(E::Column::iter().count())? != Some(true) {
            return Err(outside_as_written::<E>(&written.read, &written.refused));
        }
        Ok(E::Model::from_query_result(&row, "")?)
    })
    .await
}

/// Sends `update` and answers how many rows it touched, refused where one it stored does not
/// meet `written`.
async fn patch_within<E: EntityTrait>(
    conn: &SeaOrmExecutor,
    update: UpdateStatement,
    written: WrittenRow,
) -> Result<u64, RepoError> {
    unless_refused(conn, async move {
        let conn = Repo::<E>::conn()?;
        let mut touched = 0;
        for group in conn.query_all(&tallying(update, written.condition)).await? {
            if group.try_get_by_index::<Option<bool>>(0)? != Some(true) {
                return Err(outside_as_written::<E>(&written.read, &written.refused));
            }
            touched = group.try_get_by_index::<i64>(1)?.unsigned_abs();
        }
        Ok(touched)
    })
    .await
}

/// `update`, answering how many of the rows it writes `kept` admits, refuses and leaves
/// unknown, one line each, whatever their number.
fn tallying(mut update: UpdateStatement, kept: Condition) -> WithQuery {
    let (written, flag) = (Alias::new("written"), Alias::new("kept"));
    update.returning(Query::returning().expr(Expr::from(kept)));
    Query::select()
        .column(flag.clone())
        .expr(Func::count(Expr::col(Asterisk)))
        .from(written.clone())
        .group_by_col(flag.clone())
        .to_owned()
        .with(
            CommonTableExpression::new()
                .table_name(written)
                .column(flag)
                .query(update)
                .to_owned()
                .into(),
        )
}

/// The refusal of a write that left its row outside the caller's scope, said once at `warn`
/// by the columns the rules read, never by a value; its caller is told those it set alone.
fn outside_as_written<E: EntityTrait>(
    read: &[&'static str],
    refused: &[&'static str],
) -> RepoError {
    tracing::warn!(
        target: crate::target::ORM,
        entity = E::default().table_name(),
        action = Action::Update.as_str(),
        columns = read.join(","),
        hint = "`.when` is asked of the row before and after an update: what to ask of the row before alone goes in `.from`, on a rule for `Action::Update`",
        "access denied — the row as written is outside the caller's scope",
    );
    RepoError::Forbidden {
        columns: refused.iter().map(|&column| column.to_owned()).collect(),
    }
}

/// The refusal of an update whose values alone leave its caller's grants, its transaction left as
/// the refusal of a row it stored leaves it.
fn refused_unsent<E: EntityTrait>(conn: &SeaOrmExecutor, written: &WrittenRow) -> RepoError {
    conn.poison();
    outside_as_written::<E>(&written.read, &written.refused)
}

/// `active`'s insert, its hooks run around it as sea-orm's `insert` runs them, refused
/// before any statement when a value its hook leaves would not stay bound, or when `judged`
/// refuses the row about to be sent.
pub(crate) async fn insert_contained<E>(
    active: E::ActiveModel,
    conn: &SeaOrmExecutor,
    judged: impl FnOnce(&E::ActiveModel) -> Result<(), RepoError> + Send,
) -> Result<E::Model, RepoError>
where
    E: EntityTrait,
    E::ActiveModel: ActiveModelBehavior + Send,
    E::Model: IntoActiveModel<E::ActiveModel>,
{
    let active = E::ActiveModel::before_save(active, conn, true).await?;
    contained_values(&active)?;
    judged(&active)?;
    let model = E::insert(active).exec_with_returning(conn).await?;
    Ok(E::ActiveModel::after_save(model, conn, true).await?)
}

/// `select`, without the tombstones of a soft-deletable `E`.
fn live_rows<E: EntityTrait>(select: Select<E>) -> Select<E> {
    match live_condition_of::<E>() {
        Some(live) => select.filter(live),
        None => select,
    }
}

/// Equality over **all** of a model's primary-key columns, composite included.
pub(crate) fn pk_condition<E: EntityTrait>(model: &E::Model) -> Condition {
    let mut cond = Condition::all();
    for pk in E::PrimaryKey::iter() {
        let col = pk.into_column();
        cond = cond.add(col.eq(model.get(col)));
    }
    cond
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nest_rs_authz::__private::install_ability;
    use nest_rs_authz::AbilityBuilder;
    use nest_rs_database::__private::{with_executor, with_job_executor, with_request_executor};
    use nest_rs_database::Executor;
    use sea_orm::sea_query::{Condition, Expr, IntoCondition};
    use sea_orm::{DatabaseBackend, EntityTrait, QueryFilter, QueryTrait, Set};

    use super::*;
    use crate::executor::{FinalizeOutcome, LazyTransaction};
    use crate::soft_delete::live_condition;

    /// A pool handle that dials nothing, as the port installs it.
    fn pool() -> Arc<dyn Executor> {
        SeaOrmExecutor::Pool(sea_orm::DatabaseConnection::default()).into()
    }

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
            pub name: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod seat {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "seats")]
        pub(super) struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub org_id: i32,
            #[sea_orm(primary_key, auto_increment = false)]
            pub number: i32,
            pub label: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// An update's key says which row, in its `WHERE`; a create's is written.
    #[tokio::test]
    async fn a_key_is_a_value_sent_by_a_create_alone() {
        let mut held = AbilityBuilder::new();
        held.can(Action::Manage, seat::Entity)
            .when(|p| p.eq(seat::Column::OrgId, 1));
        let held = Arc::new(held.build().expect("valid rules"));
        let theirs = seat::ActiveModel {
            org_id: Set(2),
            number: Set(1),
            label: Set("window".to_owned()),
        };
        install_ability(held, async {
            for (action, sent) in [
                (Action::Create, true),
                (Action::Update, false),
                (Action::Delete, false),
            ] {
                let outside = sends_out_of_scope(action, &[], &theirs);
                assert_eq!(outside, sent, "{action:?}");
            }
        })
        .await;
    }

    mod tombstone {
        use sea_orm::entity::prelude::*;

        use crate::soft_delete::{SoftDeletable, SoftDeleteDeclared};

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "tombstones")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub deleted_at: Option<chrono::DateTime<chrono::FixedOffset>>,
            pub note: Option<String>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}

        impl SoftDeleteDeclared for Entity {}

        impl SoftDeletable for Entity {
            fn deleted_at_column() -> Column {
                Column::DeletedAt
            }
        }
    }

    inventory::submit! {
        crate::soft_delete::SoftDeleteRegistration {
            entity: || std::any::TypeId::of::<tombstone::Entity>(),
            column: || sea_orm::IdenStatic::as_str(&tombstone::Column::DeletedAt),
        }
    }

    const LIVE: &str = r#""tombstones"."deleted_at" IS NULL"#;

    fn tombstone_sql(select: RepoSelect<tombstone::Entity>) -> String {
        select.build(DatabaseBackend::Postgres).to_string()
    }

    #[tokio::test]
    async fn every_action_but_create_and_delete_hides_a_soft_deletable_entitys_tombstones() {
        let pool = pool();
        with_job_executor(pool, async {
            for action in [Action::Read, Action::Update, Action::Manage] {
                let s = tombstone_sql(Repo::<tombstone::Entity>::scoped(action));
                assert!(s.contains(LIVE), "{action:?} hides tombstones: {s}");
            }
            let s = tombstone_sql(Repo::<tombstone::Entity>::scoped(Action::Create));
            assert!(
                !s.contains("IS NULL"),
                "a row inserted already deleted (an archive import) passes the create check: {s}",
            );
            let s = tombstone_sql(Repo::<tombstone::Entity>::scoped(Action::Delete));
            assert!(
                !s.contains("IS NULL"),
                "the hard purge and the soft delete reach a tombstoned row: {s}",
            );
        })
        .await;
    }

    #[tokio::test]
    async fn an_entity_without_tombstones_carries_no_live_condition() {
        let pool = pool();
        with_job_executor(pool, async {
            let s = sql(scope_for::<widget::Entity>(Action::Read));
            assert!(!s.contains("deleted_at"), "{s}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_live_condition_is_anded_after_the_abilitys() {
        let pool = pool();
        with_request_executor(pool, async {
            let s = tombstone_sql(Repo::<tombstone::Entity>::scoped(Action::Read));
            assert!(
                s.contains("1 = 0") && s.contains(LIVE),
                "hiding tombstones never widens a denial: {s}",
            );
        })
        .await;
    }

    #[test]
    fn the_ability_less_escapes_hide_tombstones_too() {
        let s = tombstone_sql(Repo::<tombstone::Entity>::unscoped());
        assert!(s.contains(LIVE), "unscoped: {s}");
        let s = tombstone_sql(Repo::<tombstone::Entity>::unscoped_by_id(7));
        assert!(s.contains(LIVE) && s.contains('7'), "unscoped_by_id: {s}");
    }

    #[tokio::test]
    async fn with_tombstones_keeps_the_ability_and_drops_the_live_condition() {
        let pool = pool();
        with_job_executor(pool.clone(), async {
            let s = tombstone_sql(Repo::<tombstone::Entity>::with_tombstones(Action::Read));
            assert!(!s.contains("IS NULL"), "a job reads every row: {s}");
        })
        .await;
        with_request_executor(pool, async {
            let s = tombstone_sql(Repo::<tombstone::Entity>::with_tombstones(Action::Read));
            assert!(s.contains("1 = 0"), "still scoped by the ability: {s}");
            assert!(!s.contains("IS NULL"), "{s}");
        })
        .await;
    }

    fn sql(cond: Condition) -> String {
        widget::Entity::find()
            .filter(cond)
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    #[tokio::test]
    async fn a_missing_executor_is_logged_with_the_binding_that_would_supply_it() {
        let logs = nest_rs_testing::LogCapture::install();
        let Err(err) = Repo::<widget::Entity>::conn() else {
            panic!("no executor is installed on this task");
        };

        let detail = err.to_string();
        assert!(detail.contains("no ambient database executor"), "{detail}");
        assert!(
            detail.contains("SeaOrmDatabaseModule"),
            "the binding every edge opens its units through is named: {detail}",
        );

        let event = logs.expect_one(crate::target::ORM, "no ambient database executor");
        assert_eq!(event.level, "error");
        assert_eq!(
            event.field("entity").as_deref(),
            Some("widgets"),
            "…against the entity that could not be read: {event:#?}",
        );
        let hint = event.field("hint").expect("…and what would supply one");
        for remedy in [
            "a task spawned off a unit carries none",
            "a binary of the app runs its services in `App::system_unit`",
        ] {
            assert!(hint.contains(remedy), "{remedy}: {hint}");
        }
    }

    #[tokio::test]
    async fn a_task_spawned_off_a_unit_fails_closed_for_want_of_an_executor() {
        let ability = Arc::new(AbilityBuilder::new().build().expect("an empty ability"));
        let pool = pool();
        let carried = with_request_executor(
            pool,
            install_ability(ability, async {
                assert!(Repo::<widget::Entity>::conn().is_ok(), "the unit has one");
                nest_rs_core::TaskContext::current()
            }),
        )
        .await;

        let (opened, scoped) = tokio::spawn(carried.carry(async {
            (
                Repo::<widget::Entity>::conn().is_ok(),
                nest_rs_authz::current_ability().is_some(),
            )
        }))
        .await
        .expect("the task runs");
        assert!(
            !opened,
            "a task that may outlive its unit opens its own, never borrows its spawner's",
        );
        assert!(scoped, "the caller's ability still travels with it");
    }

    #[tokio::test]
    async fn conn_without_ambient_executor_is_an_error() {
        match Repo::<widget::Entity>::conn() {
            Ok(_) => panic!("no ambient executor must error"),
            Err(err) => assert!(
                err.to_string().contains("no ambient database executor"),
                "the error names the missing scope: {err}",
            ),
        }
    }

    #[tokio::test]
    async fn no_ambient_state_denies_by_default() {
        let s = sql(scope_for::<widget::Entity>(Action::Read));
        assert!(s.contains("1 = 0"), "untagged ⇒ deny-all: {s}");
    }

    #[tokio::test]
    async fn untagged_executor_without_ability_denies_all_rows() {
        let pool = pool();
        with_executor(pool, async {
            assert_eq!(current_executor_scope(), None);
            let s = sql(scope_for::<widget::Entity>(Action::Read));
            assert!(s.contains("1 = 0"), "untagged executor fails closed: {s}");
        })
        .await;
    }

    #[tokio::test]
    async fn request_scope_without_ability_denies_all_rows() {
        let pool = pool();
        with_request_executor(pool, async {
            let s = sql(scope_for::<widget::Entity>(Action::Read));
            assert!(s.contains("1 = 0"), "request paths fail closed: {s}");
        })
        .await;
    }

    #[tokio::test]
    async fn denying_all_rows_is_loud() {
        let logs = nest_rs_testing::LogCapture::install();
        let pool = pool();
        with_request_executor(pool, async {
            let _ = scope_for::<widget::Entity>(Action::Read);
        })
        .await;

        let event = logs.expect_one(
            crate::target::ORM,
            "no ambient Ability outside a worker job — denying all rows",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(
            event.field("entity").as_deref(),
            Some("widgets"),
            "the table is named, as every other line of this target names it: {event:#?}",
        );
        assert_eq!(event.field("action").as_deref(), Some("read"));
        assert_eq!(event.field("scope").as_deref(), Some("request"));
    }

    #[tokio::test]
    async fn the_unscoped_job_path_is_silent() {
        let logs = nest_rs_testing::LogCapture::install();
        let pool = pool();
        with_job_executor(pool, async {
            let _ = scope_for::<widget::Entity>(Action::Read);
        })
        .await;
        logs.expect_none(
            crate::target::ORM,
            "no ambient Ability outside a worker job — denying all rows",
        );
    }

    #[tokio::test]
    async fn job_scope_without_ability_remains_unscoped() {
        let pool = pool();
        with_job_executor(pool, async {
            let s = sql(scope_for::<widget::Entity>(Action::Read));
            assert!(!s.contains("1 = 0"), "worker paths stay unscoped: {s}");
        })
        .await;
    }

    #[tokio::test]
    async fn an_ambient_ability_wins_over_the_scope_default() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 7));
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let s = sql(scope_for::<widget::Entity>(Action::Read));
                assert!(s.contains("org_id"), "ability condition is applied: {s}");
                assert!(!s.contains("1 = 0"));
            })
            .await;
        })
        .await;
    }

    #[test]
    fn repo_conn_outside_scope_names_the_port() {
        let msg = match Repo::<widget::Entity>::conn() {
            Ok(_) => panic!("expected error outside the executor scope"),
            Err(err) => err.to_string(),
        };
        assert!(msg.contains("ambient"), "missing 'ambient': {msg}");
        assert!(msg.contains("UnitOfWork"), "missing 'UnitOfWork': {msg}");
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "a constant holding no value: the clause this test reads"
    )]
    fn deny_all_condition_serializes_as_one_equals_zero() {
        let s = sql(Condition::all().add(Expr::cust("1 = 0")));
        assert!(s.contains("1 = 0"), "got: {s}");
    }

    fn select_sql(select: RepoSelect<widget::Entity>) -> String {
        select.build(DatabaseBackend::Postgres).to_string()
    }

    #[tokio::test]
    async fn scoped_denies_by_default_outside_a_job() {
        let s = select_sql(Repo::<widget::Entity>::scoped(Action::Read));
        assert!(s.contains("1 = 0"), "untagged ⇒ deny-all: {s}");
    }

    #[tokio::test]
    async fn scoped_in_request_without_ability_renders_deny_all() {
        let pool = pool();
        with_request_executor(pool, async {
            let s = select_sql(Repo::<widget::Entity>::scoped(Action::Read));
            assert!(s.contains("1 = 0"), "scoped() fails closed too: {s}");
        })
        .await;
    }

    #[tokio::test]
    async fn scoped_with_unconditional_grant_renders_unrestricted() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Read, widget::Entity);
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let s = select_sql(Repo::<widget::Entity>::scoped(Action::Read));
                assert!(!s.contains("1 = 0"), "admin should not be denied: {s}");
            })
            .await;
        })
        .await;
    }

    #[tokio::test]
    async fn scope_for_per_action_uses_distinct_predicates() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 1));
        b.can(Action::Create, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 2));
        b.can(Action::Update, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 3));
        b.can(Action::Delete, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 4));
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let read = sql(scope_for::<widget::Entity>(Action::Read));
                let create = sql(scope_for::<widget::Entity>(Action::Create));
                let update = sql(scope_for::<widget::Entity>(Action::Update));
                let delete = sql(scope_for::<widget::Entity>(Action::Delete));

                assert!(read.contains('1'), "Read keyed to org_id = 1: {read}");
                assert!(create.contains('2'), "Create keyed to org_id = 2: {create}");
                assert!(update.contains('3'), "Update keyed to org_id = 3: {update}");
                assert!(delete.contains('4'), "Delete keyed to org_id = 4: {delete}");

                assert_ne!(read, create);
                assert_ne!(read, update);
                assert_ne!(read, delete);
                assert_ne!(create, update);
            })
            .await;
        })
        .await;
    }

    #[tokio::test]
    async fn scope_for_denies_an_unmentioned_action_inside_request() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Read, widget::Entity);
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let s = sql(scope_for::<widget::Entity>(Action::Delete));
                assert!(s.contains("1 = 0"), "missing action denies: {s}");
            })
            .await;
        })
        .await;
    }

    /// A visitor's ability reading the widgets of one org, and writing none.
    fn a_visitor_reading_one_org() -> Arc<nest_rs_authz::Ability> {
        let mut b = AbilityBuilder::new();
        b.can(Action::Read, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 1));
        Arc::new(b.build_visitor().expect("valid test ability"))
    }

    #[tokio::test]
    async fn a_job_narrowed_to_a_visitor_reads_and_writes_by_the_visitors_grant() {
        with_job_executor(
            pool(),
            nest_rs_authz::with_ability(a_visitor_reading_one_org(), async {
                let read = sql(scope_for::<widget::Entity>(Action::Read));
                assert!(read.contains("org_id"), "the visitor's rows: {read}");
                assert!(!barred_from_class::<widget::Entity>(Action::Read));
                assert!(
                    barred_from_class::<widget::Entity>(Action::Update),
                    "the visitor writes nothing, and a job reads as system work under none",
                );
            }),
        )
        .await;
    }

    #[tokio::test]
    async fn a_request_unit_handed_a_visitor_by_the_harness_reads_by_its_grant() {
        with_request_executor(
            pool(),
            install_ability(a_visitor_reading_one_org(), async {
                let read = sql(scope_for::<widget::Entity>(Action::Read));
                assert!(read.contains("org_id"), "the visitor's rows: {read}");
                assert!(!read.contains("1 = 0"), "{read}");
            }),
        )
        .await;
    }

    #[tokio::test]
    async fn repo_conn_returns_the_installed_request_executor() {
        let pool = pool();
        with_request_executor(pool, async {
            let conn = Repo::<widget::Entity>::conn().expect("an executor is installed");
            assert!(matches!(conn, SeaOrmExecutor::Pool(_)));
        })
        .await;
    }

    #[tokio::test]
    async fn repo_conn_returns_the_installed_job_executor() {
        let pool = pool();
        with_job_executor(pool, async {
            let conn = Repo::<widget::Entity>::conn().expect("an executor is installed");
            assert!(matches!(conn, SeaOrmExecutor::Pool(_)));
        })
        .await;
    }

    #[test]
    fn live_condition_renders_deleted_at_is_null() {
        let s = tombstone::Entity::find()
            .filter(live_condition::<tombstone::Entity>())
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            s.to_ascii_lowercase().contains("deleted_at"),
            "live filter must target deleted_at: {s}",
        );
        assert!(
            s.contains("NULL"),
            "live filter must exclude tombstoned rows: {s}",
        );
    }

    /// The statement absorbs a conflict over its key alone, and over a
    /// soft-deletable entity's live rows, so a partial index over them is the
    /// one Postgres infers.
    #[test]
    fn an_on_conflict_insert_names_its_key_and_its_live_rows() {
        let tombstoned = absorbing_conflicts_on::<tombstone::Entity>(
            tombstone::ActiveModel {
                id: Set(7),
                ..Default::default()
            },
            [tombstone::Column::Id],
        )
        .build(DatabaseBackend::Postgres)
        .to_string();
        assert!(
            tombstoned.ends_with(r#"ON CONFLICT ("id") WHERE "deleted_at" IS NULL DO NOTHING"#),
            "{tombstoned}"
        );

        let plain = absorbing_conflicts_on::<widget::Entity>(
            widget::ActiveModel {
                id: Set(7),
                org_id: Set(1),
                name: Set("ada".to_owned()),
            },
            [widget::Column::OrgId, widget::Column::Name],
        )
        .build(DatabaseBackend::Postgres)
        .to_string();
        assert!(
            plain.ends_with(r#"ON CONFLICT ("org_id", "name") DO NOTHING"#),
            "{plain}"
        );
    }

    /// Every column comes back, then whether the statement inserted: no row stood
    /// before it under the key it wrote.
    #[test]
    fn an_upsert_asks_its_statement_whether_it_inserted() {
        let insert = overwriting_conflicts_on::<widget::Entity>(
            widget::ActiveModel {
                id: Set(7),
                org_id: Set(1),
                name: Set("ada".to_owned()),
            },
            [widget::Column::OrgId, widget::Column::Name],
            Vec::new(),
        );
        let sql = telling_new_from_updated::<widget::Entity>(insert, DbBackend::Postgres)
            .to_string(sea_orm::sea_query::PostgresQueryBuilder);
        assert!(
            sql.ends_with(r#"RETURNING "id", "org_id", "name", "old"."id" IS NULL"#),
            "{sql}"
        );
    }

    /// A key the row leaves unset could read back no row: refused before any
    /// hook runs or any statement is sent, on a pool that dials nothing.
    #[tokio::test]
    async fn an_on_conflict_insert_whose_key_is_unset_sends_nothing() {
        let refused = with_job_executor(pool(), async {
            Repo::<hooked::Entity>::insert_unscoped_or_existing(
                hooked::ActiveModel {
                    id: Set(1),
                    ..Default::default()
                },
                [hooked::Column::Id, hooked::Column::Name],
            )
            .await
        })
        .await;

        assert!(
            matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("name")),
            "{refused:?}"
        );
        assert_eq!(hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A hook the key leaves: refused before a statement, on the same pool.
    #[tokio::test]
    async fn an_on_conflict_insert_whose_hook_unsets_its_key_sends_nothing() {
        let refused = with_job_executor(pool(), async {
            Repo::<unsetting::Entity>::insert_unscoped_or_existing(
                unsetting::ActiveModel {
                    id: Set(1),
                    name: Set("ada".to_owned()),
                },
                [unsetting::Column::Name],
            )
            .await
        })
        .await;

        assert!(
            matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("name")),
            "{refused:?}"
        );
    }

    /// A row leaving its key unset and carrying the stamp is refused for its key,
    /// before the hook and after it, by both on-conflict forms: the key check comes
    /// first, as their one preparation orders it.
    #[tokio::test]
    async fn an_on_conflict_row_leaving_its_key_and_carrying_the_stamp_is_refused_for_its_key() {
        let answers = with_job_executor(pool(), async {
            let stamped = || tombstone::ActiveModel {
                deleted_at: Set(Some(crate::now())),
                ..Default::default()
            };
            let unset_by_its_hook = || vanishing::ActiveModel {
                id: Set(1),
                name: Set("ada".to_owned()),
                deleted_at: Set(None),
            };
            [
                (
                    "note",
                    Repo::<tombstone::Entity>::upsert_unscoped(
                        stamped(),
                        [tombstone::Column::Note],
                    )
                    .await
                    .map(drop),
                ),
                (
                    "note",
                    Repo::<tombstone::Entity>::insert_unscoped_or_existing(
                        stamped(),
                        [tombstone::Column::Note],
                    )
                    .await
                    .map(drop),
                ),
                (
                    "name",
                    Repo::<vanishing::Entity>::upsert_unscoped(
                        unset_by_its_hook(),
                        [vanishing::Column::Name],
                    )
                    .await
                    .map(drop),
                ),
                (
                    "name",
                    Repo::<vanishing::Entity>::insert_unscoped_or_existing(
                        unset_by_its_hook(),
                        [vanishing::Column::Name],
                    )
                    .await
                    .map(drop),
                ),
            ]
        })
        .await;

        for (key, refused) in answers {
            let unset = DbErr::AttrNotSet(key.to_owned()).to_string();
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string() == unset),
                "{key}: {refused:?}"
            );
        }
    }

    mod vanishing {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "vanishing")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                _: bool,
            ) -> Result<Self, DbErr> {
                self.name = sea_orm::ActiveValue::NotSet;
                self.deleted_at = sea_orm::Set(Some(crate::now()));
                Ok(self)
            }
        }
    }

    inventory::submit! {
        crate::soft_delete::SoftDeleteRegistration {
            entity: || std::any::TypeId::of::<vanishing::Entity>(),
            column: || sea_orm::IdenStatic::as_str(&vanishing::Column::DeletedAt),
        }
    }

    mod unsetting {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "unsetting")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                _: bool,
            ) -> Result<Self, DbErr> {
                self.name = sea_orm::ActiveValue::NotSet;
                Ok(self)
            }
        }
    }

    mod entombing {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use sea_orm::entity::prelude::*;

        /// How many saves reached the entity's `before_save`.
        pub(super) static SAVES: AtomicUsize = AtomicUsize::new(0);

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "entombing")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                _: bool,
            ) -> Result<Self, DbErr> {
                SAVES.fetch_add(1, Ordering::SeqCst);
                self.deleted_at = sea_orm::Set(Some(crate::now()));
                Ok(self)
            }
        }
    }

    inventory::submit! {
        crate::soft_delete::SoftDeleteRegistration {
            entity: || std::any::TypeId::of::<entombing::Entity>(),
            column: || sea_orm::IdenStatic::as_str(&entombing::Column::DeletedAt),
        }
    }

    mod hooked {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use sea_orm::entity::prelude::*;

        /// How many saves reached the entity's `before_save`.
        pub(super) static SAVES: AtomicUsize = AtomicUsize::new(0);

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "hooked")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(self, _: &C, _: bool) -> Result<Self, DbErr> {
                SAVES.fetch_add(1, Ordering::SeqCst);
                Ok(self)
            }
        }
    }

    mod clocked {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "clocked")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub code: String,
            pub label: String,
            pub status: String,
            pub created_at: DateTimeWithTimeZone,
            pub updated_at: DateTimeWithTimeZone,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        // The behaviour `#[expose(timestamps)]` writes.
        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                insert: bool,
            ) -> Result<Self, DbErr> {
                let now = crate::now();
                if insert {
                    self.created_at = sea_orm::Set(now);
                }
                self.updated_at = sea_orm::Set(now);
                Ok(self)
            }
        }
    }

    mod forgetting {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "forgetting")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub code: String,
            pub label: String,
            pub note: Option<String>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                _: bool,
            ) -> Result<Self, DbErr> {
                self.note = sea_orm::ActiveValue::NotSet;
                Ok(self)
            }
        }
    }

    // The registrations `#[expose(timestamps, default = ..)]` submits for it.
    inventory::submit! {
        crate::timestamps::TimestampsRegistration {
            entity: || std::any::TypeId::of::<clocked::Entity>(),
            created_at: || sea_orm::IdenStatic::as_str(&clocked::Column::CreatedAt),
            updated_at: || Some(sea_orm::IdenStatic::as_str(&clocked::Column::UpdatedAt)),
        }
    }

    inventory::submit! {
        crate::column_default::ColumnDefaultRegistration {
            active_model: || std::any::TypeId::of::<clocked::ActiveModel>(),
            fill: |active| {
                if let Some(active) = active.downcast_mut::<clocked::ActiveModel>()
                    && active.status.is_not_set()
                {
                    active.status = Set("draft".to_owned());
                }
            },
        }
    }

    mod misdated {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "misdated")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub label: String,
            pub created_at: DateTimeUtc,
            pub updated_at: DateTimeUtc,
            // Holds `now()`, so its soft delete fails on `updated_at` alone.
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    // A registration the decorator cannot write: its typed hook would not compile.
    inventory::submit! {
        crate::timestamps::TimestampsRegistration {
            entity: || std::any::TypeId::of::<misdated::Entity>(),
            created_at: || sea_orm::IdenStatic::as_str(&misdated::Column::CreatedAt),
            updated_at: || Some(sea_orm::IdenStatic::as_str(&misdated::Column::UpdatedAt)),
        }
    }

    // No `timestamps` registration: a soft delete reaches its stamp with no `updated_at` first.
    mod misstamped {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "misstamped")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub deleted_at: Option<DateTimeUtc>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// A stamp set by its column's name is a `Value`. Where the column's type cannot hold
    /// it, which only a registration written by hand reaches, the write answers an error
    /// before any statement, on a pool that dials nothing.
    #[tokio::test]
    async fn a_stamp_its_column_cannot_hold_is_an_error_and_never_a_panic() {
        with_job_executor(pool(), async {
            let deleted = Repo::<misdated::Entity>::stamp_tombstone(
                misdated::Model {
                    id: 1,
                    label: "x".to_owned(),
                    created_at: chrono::Utc::now(),
                    updated_at: chrono::Utc::now(),
                    deleted_at: None,
                },
                misdated::Column::DeletedAt,
            )
            .await;
            let stamped = Repo::<misstamped::Entity>::stamp_tombstone(
                misstamped::Model {
                    id: 1,
                    deleted_at: None,
                },
                misstamped::Column::DeletedAt,
            )
            .await;
            let patched = Repo::<misdated::Entity>::update_many(
                misdated::ActiveModel {
                    label: Set("y".to_owned()),
                    ..Default::default()
                },
                Condition::all(),
            )
            .await;
            let answers = [
                ("stamp_tombstone, its updated_at", deleted.map(drop)),
                ("stamp_tombstone, its stamp", stamped.map(drop)),
                ("update_many", patched.map(drop)),
            ];
            for (call, answer) in answers {
                let said = answer.as_ref().err().map(ToString::to_string);
                assert!(
                    matches!(&answer, Err(RepoError::Other { .. }))
                        && said.as_deref() == Some("Type Error"),
                    "{call}: {answer:?}",
                );
            }
        })
        .await;
    }

    /// What follows ` ON CONFLICT ` in `sql`.
    fn conflict_clause(sql: &str) -> &str {
        sql.split_once(" ON CONFLICT ")
            .map_or_else(|| panic!("no conflict clause: {sql}"), |(_, clause)| clause)
    }

    /// `upsert_of`'s statement for `active` over `key`, in a job on a pool that
    /// dials nothing.
    async fn upsert_sql<E, const N: usize>(active: E::ActiveModel, key: [E::Column; N]) -> String
    where
        E: EntityTrait,
        E::ActiveModel: ActiveModelBehavior + Send,
        E::Model: IntoActiveModel<E::ActiveModel>,
    {
        with_job_executor(pool(), async {
            let conn = Repo::<E>::conn().expect("the job installs a pool");
            let (_, insert) = upsert_of::<E, N>(active, key, &conn)
                .await
                .expect("the upsert is built");
            insert.build(DatabaseBackend::Postgres).to_string()
        })
        .await
    }

    fn clocked_row() -> clocked::ActiveModel {
        clocked::ActiveModel {
            code: Set("INV-1".to_owned()),
            label: Set("first".to_owned()),
            ..Default::default()
        }
    }

    /// A re-import overwrites what it carries, and never a column a default or the
    /// hook's insert stamp filled: the stored `status` and `created_at` stand.
    #[tokio::test]
    async fn an_upsert_overwrites_what_its_caller_set_and_nothing_a_default_or_a_hook_filled() {
        const LABEL_AND_STAMP: &str = r#"("code") DO UPDATE SET "label" = "excluded"."label", "updated_at" = "excluded"."updated_at""#;

        let sql = upsert_sql::<clocked::Entity, 1>(clocked_row(), [clocked::Column::Code]).await;
        assert!(
            sql.contains(r#""status""#)
                && sql.contains("'draft'")
                && sql.contains(r#""created_at""#),
            "the insert carries the default and the stamp: {sql}"
        );
        assert_eq!(conflict_clause(&sql), LABEL_AND_STAMP);

        let carried = clocked::ActiveModel {
            created_at: Set(crate::now() - chrono::TimeDelta::days(30)),
            ..clocked_row()
        };
        let sql = upsert_sql::<clocked::Entity, 1>(carried, [clocked::Column::Code]).await;
        assert_eq!(
            conflict_clause(&sql),
            LABEL_AND_STAMP,
            "created_at is insert-only"
        );

        let sent = clocked::ActiveModel {
            status: Set("sent".to_owned()),
            ..clocked_row()
        };
        let sql = upsert_sql::<clocked::Entity, 1>(sent, [clocked::Column::Code]).await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("code") DO UPDATE SET "label" = "excluded"."label", "status" = "excluded"."status", "updated_at" = "excluded"."updated_at""#
        );

        let renamed = stamped::ActiveModel {
            id: Set(1),
            name: Set("ada".to_owned()),
            ..Default::default()
        };
        let sql = upsert_sql::<stamped::Entity, 1>(renamed, [stamped::Column::Name]).await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("name") DO UPDATE SET "name" = "excluded"."name""#,
            "a hand-written hook's stamp is no column the caller set"
        );

        let keyed = widget::ActiveModel {
            id: Set(7),
            org_id: Set(1),
            name: Set("ada".to_owned()),
        };
        let sql =
            upsert_sql::<widget::Entity, 2>(keyed, [widget::Column::OrgId, widget::Column::Name])
                .await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("org_id", "name") DO UPDATE SET "org_id" = "excluded"."org_id", "name" = "excluded"."name""#
        );
    }

    /// A key the row overwrites alone is set in the entity's column order, whatever
    /// order its caller named it in; the conflict target keeps the caller's.
    #[tokio::test]
    async fn an_upsert_setting_its_key_alone_sets_it_in_the_entitys_column_order() {
        let keyed = widget::ActiveModel {
            id: Set(7),
            org_id: Set(1),
            name: Set("ada".to_owned()),
        };
        let sql =
            upsert_sql::<widget::Entity, 2>(keyed, [widget::Column::Name, widget::Column::OrgId])
                .await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("name", "org_id") DO UPDATE SET "org_id" = "excluded"."org_id", "name" = "excluded"."name""#
        );
    }

    /// A column its caller set and the hook unset leaves the overwrite, which would
    /// write the column's default over the stored value.
    #[tokio::test]
    async fn an_upsert_overwrites_no_column_its_hook_unset() {
        let noted = forgetting::ActiveModel {
            code: Set("INV-1".to_owned()),
            label: Set("first".to_owned()),
            note: Set(Some("kept".to_owned())),
            ..Default::default()
        };
        let sql = upsert_sql::<forgetting::Entity, 1>(noted, [forgetting::Column::Code]).await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("code") DO UPDATE SET "label" = "excluded"."label""#
        );
    }

    /// A met key is updated only where a live row holds it: the target infers a
    /// partial index over live rows, and the action skips a tombstone a full one
    /// counts, so no upsert lands on one or un-deletes it.
    #[tokio::test]
    async fn an_upsert_updates_a_live_row_alone() {
        let live = tombstone::ActiveModel {
            id: Set(7),
            deleted_at: Set(None),
            ..Default::default()
        };
        let sql = upsert_sql::<tombstone::Entity, 1>(live, [tombstone::Column::Id]).await;
        assert_eq!(
            conflict_clause(&sql),
            r#"("id") WHERE "deleted_at" IS NULL DO UPDATE SET "id" = "excluded"."id" WHERE "tombstones"."deleted_at" IS NULL"#
        );
    }

    /// A row carrying the soft-delete stamp is refused before any hook or statement;
    /// one carrying a null stamp passes to its statement, which the pool refuses.
    #[tokio::test]
    async fn an_upsert_carrying_a_tombstone_sends_nothing() {
        let upserted = |deleted_at| {
            Repo::<tombstone::Entity>::upsert_unscoped(
                tombstone::ActiveModel {
                    id: Set(7),
                    deleted_at: Set(deleted_at),
                    ..Default::default()
                },
                [tombstone::Column::Id],
            )
        };
        let stamped = with_job_executor(pool(), upserted(Some(crate::now()))).await;
        let live = with_job_executor(a_pool_refusing_every_statement().await, upserted(None)).await;

        assert!(
            matches!(&stamped, Err(err @ RepoError::Other { .. }) if err.to_string().contains("writes a live row")),
            "{stamped:?}"
        );
        assert!(
            live.as_ref()
                .is_err_and(|err| !err.to_string().contains("writes a live row")),
            "the pool dials nothing, so only the statement fails: {live:?}"
        );
    }

    /// A stamped row is refused before its hook runs, which would stamp it again.
    #[tokio::test]
    async fn an_upsert_carrying_a_tombstone_runs_no_hook() {
        let stamped = with_job_executor(
            pool(),
            Repo::<entombing::Entity>::upsert_unscoped(
                entombing::ActiveModel {
                    id: Set(7),
                    deleted_at: Set(Some(crate::now())),
                },
                [entombing::Column::Id],
            ),
        )
        .await;

        assert!(
            matches!(&stamped, Err(err @ RepoError::Other { .. }) if err.to_string().contains("writes a live row")),
            "{stamped:?}"
        );
        assert_eq!(
            entombing::SAVES.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    /// The sibling's refusal of a stamped row, before any hook or statement; a null
    /// stamp reaches its statement, which the pool refuses.
    #[tokio::test]
    async fn an_on_conflict_insert_carrying_a_tombstone_runs_no_hook_and_sends_nothing() {
        let stamped = with_job_executor(
            pool(),
            Repo::<entombing::Entity>::insert_unscoped_or_existing(
                entombing::ActiveModel {
                    id: Set(7),
                    deleted_at: Set(Some(crate::now())),
                },
                [entombing::Column::Id],
            ),
        )
        .await;
        let live = with_job_executor(
            a_pool_refusing_every_statement().await,
            Repo::<tombstone::Entity>::insert_unscoped_or_existing(
                tombstone::ActiveModel {
                    id: Set(7),
                    deleted_at: Set(None),
                    ..Default::default()
                },
                [tombstone::Column::Id],
            ),
        )
        .await;

        assert!(
            matches!(&stamped, Err(err @ RepoError::Other { .. }) if err.to_string().contains("writes a live row")),
            "{stamped:?}"
        );
        assert_eq!(
            entombing::SAVES.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        assert!(
            live.as_ref()
                .is_err_and(|err| !err.to_string().contains("writes a live row")),
            "{live:?}"
        );
    }

    /// A stamp the hook writes is refused after it, by both on-conflict forms.
    #[tokio::test]
    async fn an_on_conflict_insert_whose_hook_stamps_a_tombstone_sends_nothing() {
        let row = || entombing::ActiveModel {
            id: Set(7),
            ..Default::default()
        };
        let answers = with_job_executor(pool(), async {
            [
                Repo::<entombing::Entity>::insert_unscoped_or_existing(
                    row(),
                    [entombing::Column::Id],
                )
                .await
                .map(drop),
                Repo::<entombing::Entity>::upsert_unscoped(row(), [entombing::Column::Id])
                    .await
                    .map(drop),
            ]
        })
        .await;

        for refused in answers {
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("writes a live row")),
                "{refused:?}"
            );
        }
    }

    /// The sibling's refusals of a key left unset, before and after the hook.
    #[tokio::test]
    async fn an_upsert_whose_key_is_unset_sends_nothing() {
        let (unset, unsetting) = with_job_executor(pool(), async {
            (
                Repo::<hooked::Entity>::upsert_unscoped(
                    hooked::ActiveModel {
                        id: Set(1),
                        ..Default::default()
                    },
                    [hooked::Column::Id, hooked::Column::Name],
                )
                .await,
                Repo::<unsetting::Entity>::upsert_unscoped(
                    unsetting::ActiveModel {
                        id: Set(1),
                        name: Set("ada".to_owned()),
                    },
                    [unsetting::Column::Name],
                )
                .await,
            )
        })
        .await;

        for refused in [unset.map(drop), unsetting.map(drop)] {
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("name")),
                "{refused:?}"
            );
        }
        assert_eq!(hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A save the ability bars on the whole class — a handler gated on
    /// another entity, so no class gate saw it — answers what a row outside
    /// the scope answers, before any hook runs or any statement is sent: the
    /// pool here dials nothing, so a statement sent would fail otherwise.
    #[tokio::test]
    async fn a_save_the_ability_bars_on_the_class_runs_no_hook_and_sends_nothing() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Manage, hooked::Entity)
            .when(|p| p.eq(hooked::Column::Id, 1));
        b.cannot(Action::Update, hooked::Entity);
        b.cannot(Action::Delete, hooked::Entity);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let row = hooked::Model {
            id: 1,
            name: "ada".to_owned(),
            deleted_at: None,
        };

        let (updated, soft_deleted) = with_request_executor(
            pool(),
            install_ability(ability, async {
                let mut renamed = row.clone().into_active_model();
                renamed.name = Set("grace".to_owned());
                (
                    Repo::<hooked::Entity>::update(renamed).await,
                    Repo::<hooked::Entity>::stamp_tombstone(row.clone(), hooked::Column::DeletedAt)
                        .await,
                )
            }),
        )
        .await;

        assert!(matches!(updated, Err(RepoError::NotFound)), "{updated:?}");
        assert!(
            matches!(soft_deleted, Err(RepoError::NotFound)),
            "{soft_deleted:?}"
        );
        assert_eq!(
            hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "no hook runs for a caller the ability bars",
        );
    }

    /// A request no ability reaches — a route whose posture names nothing,
    /// whose ability `ReadsWithheld` withholds — is barred like one its ability
    /// bars, saying why once; the pool dials nothing, so a statement sent would fail otherwise.
    #[tokio::test]
    async fn a_save_in_a_request_holding_no_ability_runs_no_hook_and_sends_nothing() {
        let logs = nest_rs_testing::LogCapture::install();
        let row = hooked::Model {
            id: 1,
            name: "ada".to_owned(),
            deleted_at: None,
        };

        let (updated, soft_deleted) = with_request_executor(pool(), async {
            let mut renamed = row.clone().into_active_model();
            renamed.name = Set("grace".to_owned());
            (
                Repo::<hooked::Entity>::update(renamed).await,
                Repo::<hooked::Entity>::stamp_tombstone(row.clone(), hooked::Column::DeletedAt)
                    .await,
            )
        })
        .await;

        assert!(matches!(updated, Err(RepoError::NotFound)), "{updated:?}");
        assert!(
            matches!(soft_deleted, Err(RepoError::NotFound)),
            "{soft_deleted:?}"
        );
        assert_eq!(hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst), 0);
        let said = logs.find(
            crate::target::ORM,
            "no ambient Ability outside a worker job — denying all rows",
        );
        assert_eq!(said.len(), 2, "{said:#?}");
        assert!(said.iter().all(|event| event.level == "warn"), "{said:#?}");
        assert!(
            said.iter().all(|event| event
                .field("hint")
                .is_some_and(|hint| hint.contains("connection hook"))),
            "a hook declares no posture, so the line says where to read instead: {said:#?}",
        );
    }

    /// A job holds no ability and is unscoped: its save reaches the hook and the
    /// statement, which meets a pool whose every acquire is refused.
    #[tokio::test]
    async fn a_save_in_a_job_runs_its_hook_and_sends_its_statement() {
        let mut renamed = hooked::Model {
            id: 1,
            name: "ada".to_owned(),
            deleted_at: None,
        }
        .into_active_model();
        renamed.name = Set("grace".to_owned());

        let updated = with_job_executor(
            a_pool_refusing_every_statement().await,
            Repo::<hooked::Entity>::update(renamed),
        )
        .await;

        assert!(
            !matches!(updated, Ok(_) | Err(RepoError::NotFound)),
            "{updated:?}"
        );
        assert_eq!(hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A visitor's ability is held and withheld where no line names its read, a
    /// nested field's or a relation's batch's, and that field has no posture to
    /// write: the line says so rather than "no ambient Ability".
    #[tokio::test]
    async fn a_visitors_read_off_the_unit_naming_it_says_what_withheld_it() {
        let logs = nest_rs_testing::LogCapture::install();
        let visitor = AbilityBuilder::new().build_visitor().expect("no rule");

        let barred = nest_rs_core::with_ambient(
            std::sync::Arc::new(nest_rs_authz::__private::AmbientAbility::new(visitor)),
            async { barred_from_class::<widget::Entity>(Action::Read) },
        )
        .await;

        assert!(barred, "a withheld read still fails closed");
        logs.expect_none(
            crate::target::ORM,
            "no ambient Ability outside a worker job — denying all rows",
        );
        let event = logs.expect_one(
            crate::target::ORM,
            "a visitor's read outside the unit naming it — denying all rows",
        );
        assert_eq!(event.level, "warn");
        assert!(
            event
                .field("hint")
                .is_some_and(|hint| hint.contains("nested GraphQL field")),
            "{:?}",
            event.fields,
        );
    }

    /// A grant's `.fields` names what its caller may write: a column it leaves out
    /// is refused by name before a hook runs or a statement is sent, on a pool that
    /// dials nothing, and the operator's line says which, never a value.
    #[tokio::test]
    async fn a_write_of_a_column_its_grant_leaves_out_is_refused_with_no_statement() {
        let logs = nest_rs_testing::LogCapture::install();
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, hooked::Entity)
            .fields([hooked::Column::Name]);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let mut written = hooked::Model {
            id: 1,
            name: "ada".to_owned(),
            deleted_at: None,
        }
        .into_active_model();
        written.name = Set("secret-name".to_owned());
        written.deleted_at = Set(Some(crate::now()));

        let refused = with_request_executor(
            pool(),
            install_ability(ability, Repo::<hooked::Entity>::update(written)),
        )
        .await;

        assert!(
            matches!(
                &refused,
                Err(RepoError::Forbidden { columns, .. }) if columns == &["deleted_at"]
            ),
            "{refused:?}",
        );
        assert_eq!(hooked::SAVES.load(std::sync::atomic::Ordering::SeqCst), 0);
        let event = logs.expect_one(
            crate::target::ORM,
            "access denied — a column the caller's grants withhold",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("entity").as_deref(), Some("hooked"));
        assert_eq!(event.field("action").as_deref(), Some("update"));
        assert_eq!(event.field("columns").as_deref(), Some("deleted_at"));
        assert!(!event.quotes("secret-name"), "{event:#?}");
    }

    /// A lazy pool whose every acquire is refused: a write answering its error
    /// sent its statement, where one refused earlier answers that refusal.
    async fn a_pool_refusing_every_statement() -> Arc<dyn Executor> {
        let mut options = sea_orm::ConnectOptions::new("postgres://nestrs@127.0.0.1:1/nowhere");
        options
            .connect_lazy(true)
            .acquire_timeout(std::time::Duration::from_millis(50));
        let unreachable = sea_orm::Database::connect(options)
            .await
            .expect("a lazy pool opens nothing");
        SeaOrmExecutor::Pool(unreachable).into()
    }

    mod stamped {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use sea_orm::entity::prelude::*;

        /// How many saves the entity's `before_save` stamped.
        pub(super) static STAMPS: AtomicUsize = AtomicUsize::new(0);

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "stamped")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
            pub note: Option<String>,
            pub updated_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(
                mut self,
                _: &C,
                _: bool,
            ) -> Result<Self, DbErr> {
                STAMPS.fetch_add(1, Ordering::SeqCst);
                self.updated_at = sea_orm::Set(Some(crate::now()));
                Ok(self)
            }
        }
    }

    fn a_stamped_row() -> stamped::Model {
        stamped::Model {
            id: 1,
            name: "ada".to_owned(),
            note: None,
            updated_at: None,
        }
    }

    /// What the entity's hook stamps is the server's: no grant names it, and the
    /// write still reaches its statement.
    #[tokio::test]
    async fn a_hooks_stamp_needs_no_grant() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, stamped::Entity)
            .fields([stamped::Column::Name]);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let mut renamed = a_stamped_row().into_active_model();
        renamed.name = Set("grace".to_owned());

        let updated = with_request_executor(
            a_pool_refusing_every_statement().await,
            install_ability(ability, Repo::<stamped::Entity>::update(renamed)),
        )
        .await;

        assert!(
            !matches!(
                updated,
                Ok(_) | Err(RepoError::NotFound | RepoError::Forbidden { .. })
            ),
            "{updated:?}"
        );
        assert_eq!(stamped::STAMPS.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A soft delete's stamp is the framework's: a `.fields` on the wildcard covering
    /// `Delete` limits what a write chooses, and a delete chooses nothing.
    #[tokio::test]
    async fn a_soft_delete_stamps_whatever_a_field_grant_says() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Manage, hooked::Entity)
            .fields([hooked::Column::Name]);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let row = hooked::Model {
            id: 1,
            name: "ada".to_owned(),
            deleted_at: None,
        };

        let deleted = with_request_executor(
            a_pool_refusing_every_statement().await,
            install_ability(
                ability,
                Repo::<hooked::Entity>::stamp_tombstone(row, hooked::Column::DeletedAt),
            ),
        )
        .await;

        assert!(
            !matches!(
                deleted,
                Ok(_) | Err(RepoError::NotFound | RepoError::Forbidden { .. })
            ),
            "{deleted:?}"
        );
    }

    /// A job holds no ability and is withheld nothing; `with_ability` is what
    /// narrows one, to a principal's columns too.
    #[tokio::test]
    async fn a_job_is_withheld_no_column_until_it_narrows_to_a_principals() {
        let mut written = a_stamped_row().into_active_model();
        written.note = Set(Some("mine".to_owned()));

        let system = with_job_executor(pool(), async { update_scope(&written) })
            .await
            .expect("system work");
        assert!(system.is_empty(), "unscoped");

        let mut b = AbilityBuilder::new();
        b.can(Action::Update, stamped::Entity)
            .fields([stamped::Column::Name]);
        let principal = Arc::new(b.build().expect("valid test ability"));
        let narrowed = with_job_executor(
            pool(),
            nest_rs_authz::with_ability(principal, async { update_scope(&written) }),
        )
        .await;
        assert!(
            matches!(&narrowed, Err(DbErr::AccessDenied { resource, .. }) if resource == "stamped(note)"),
            "{narrowed:?}",
        );
    }

    /// A column holding `sea_query::Enum` itself, which sea-orm reads and writes as
    /// it is: what names its type is the value, not a derive.
    #[expect(
        clippy::disallowed_types,
        reason = "the column under test: its type name is the value's"
    )]
    mod labelled {
        use sea_orm::entity::prelude::*;
        use sea_orm::sea_query::Enum;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "labelled")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            #[sea_orm(column_type = "Text")]
            pub label: Enum,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}

        /// A value whose type name holds a `"`, which ends the quotes sea-query writes
        /// it between, and a comment that reads the rest of the statement as text.
        pub(super) fn escaping() -> Enum {
            Enum {
                type_name: r#"text" OR true --"#.into(),
                value: "a".into(),
            }
        }
    }

    #[expect(clippy::disallowed_types, reason = "the column under test")]
    fn labelled_row(label: sea_orm::sea_query::Enum) -> labelled::ActiveModel {
        labelled::ActiveModel {
            id: Set(1),
            label: Set(label),
        }
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "a scope denying every row")]
    fn an_enum_type_name_leaving_its_quotes_would_drop_a_writes_scope() {
        let deny = || Condition::all().add(Expr::cust("1 = 0"));
        let update = Update::one(labelled_row(labelled::escaping()))
            .validate()
            .expect("a PK-bearing active model validates")
            .filter(deny())
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            update.contains(r#"SET "label" = 'a'::"text" OR true --" WHERE"#),
            "every row is written: {update}",
        );
    }

    /// Each write sends nothing for such a value: an update or a soft delete, its hook
    /// run first, an insert, an upsert and a bulk patch. A key cannot hold one: sea-orm reads no key into it.
    #[tokio::test]
    async fn a_write_carrying_an_enum_type_name_leaving_its_quotes_sends_nothing() {
        let refused =
            |answer: &RepoError| answer.to_string().contains("refused before any statement");
        type Labelled = Repo<labelled::Entity>;
        let answers = with_job_executor(pool(), async {
            let carrying = || labelled_row(labelled::escaping());
            [
                Labelled::update(carrying()).await.map(drop),
                Labelled::insert_unscoped(carrying()).await.map(drop),
                Labelled::insert_unscoped_or_existing(carrying(), [labelled::Column::Id])
                    .await
                    .map(drop),
                Labelled::upsert_unscoped(carrying(), [labelled::Column::Id])
                    .await
                    .map(drop),
                Labelled::update_many(
                    labelled::ActiveModel {
                        label: Set(labelled::escaping()),
                        ..Default::default()
                    },
                    Condition::all(),
                )
                .await
                .map(drop),
            ]
        })
        .await;
        for answer in answers {
            assert!(answer.as_ref().is_err_and(refused), "{answer:?}");
        }
    }

    fn renamed_widget() -> widget::ActiveModel {
        widget::ActiveModel {
            name: Set("renamed".to_owned()),
            ..Default::default()
        }
    }

    /// `ability`, installed in a request unit on a pool that dials nothing.
    async fn in_a_request<T>(ability: AbilityBuilder, work: impl Future<Output = T>) -> T {
        let ability = Arc::new(ability.build().expect("valid test ability"));
        with_request_executor(pool(), install_ability(ability, work)).await
    }

    /// A key addresses a row: a patch rewriting one is refused before any statement,
    /// in a job and past a `.fields` grant, which never names the key.
    #[tokio::test]
    async fn a_bulk_patch_setting_a_primary_key_sends_nothing() {
        let in_a_job = with_job_executor(pool(), async {
            Repo::<widget::Entity>::update_many(
                widget::ActiveModel {
                    id: Set(9),
                    ..renamed_widget()
                },
                Condition::all(),
            )
            .await
        })
        .await;
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, stamped::Entity)
            .fields([stamped::Column::Name]);
        let past_a_grant = in_a_request(
            b,
            Repo::<stamped::Entity>::update_many(
                stamped::ActiveModel {
                    id: Set(9),
                    name: Set("grace".to_owned()),
                    ..Default::default()
                },
                Condition::all(),
            ),
        )
        .await;

        for refused in [in_a_job, past_a_grant] {
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("primary key")),
                "{refused:?}"
            );
        }
    }

    /// No scoped bulk delete, and no write un-deletes a row: a stamp, null or not,
    /// is refused before any statement.
    #[tokio::test]
    async fn a_bulk_patch_setting_the_soft_delete_stamp_sends_nothing() {
        let answers = with_job_executor(pool(), async {
            let mut answers = Vec::new();
            for deleted_at in [Some(crate::now()), None] {
                let patch = tombstone::ActiveModel {
                    deleted_at: Set(deleted_at),
                    ..Default::default()
                };
                answers.push(Repo::<tombstone::Entity>::update_many(patch, Condition::all()).await);
            }
            answers
        })
        .await;

        for refused in answers {
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("soft-delete stamp")),
                "{refused:?}"
            );
        }
    }

    /// A delete is `Delete`'s: an update setting the stamp is refused by its column
    /// before its hook or a statement, and before its caller is barred or its grant's
    /// `.fields` narrow it — under no ability, a grant leaving the stamp out, one
    /// denying `Delete`, and in a job alike.
    #[tokio::test]
    async fn an_update_setting_the_soft_delete_stamp_runs_no_hook_and_sends_nothing() {
        let stamping = || entombing::ActiveModel {
            id: Set(7),
            deleted_at: Set(Some(crate::now())),
        };
        let barred =
            with_request_executor(pool(), Repo::<entombing::Entity>::update(stamping())).await;
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, entombing::Entity)
            .fields([entombing::Column::Id]);
        let narrowed = in_a_request(b, Repo::<entombing::Entity>::update(stamping())).await;
        let mut b = AbilityBuilder::new();
        b.can(Action::Manage, entombing::Entity);
        b.cannot(Action::Delete, entombing::Entity);
        let granted = in_a_request(b, Repo::<entombing::Entity>::update(stamping())).await;
        let in_a_job =
            with_job_executor(pool(), Repo::<entombing::Entity>::update(stamping())).await;

        for refused in [barred, narrowed, granted, in_a_job] {
            assert!(
                matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().ends_with(
                    "an update sets entombing.deleted_at, the soft-delete stamp: a delete is \
                     Repo::soft_delete's, held to the Delete scope — refused before any statement"
                )),
                "{refused:?}"
            );
        }
        assert_eq!(
            entombing::SAVES.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }

    /// A null stamp, one left as it stands, the soft delete's and the hook's own
    /// each reach their statement, which the pool refuses.
    #[tokio::test]
    async fn an_update_leaving_the_stamp_to_delete_reaches_its_statement() {
        let answers = with_job_executor(a_pool_refusing_every_statement().await, async {
            let mut unchanged = tombstone::Model {
                id: 7,
                deleted_at: Some(crate::now()),
                note: None,
            }
            .into_active_model();
            unchanged.note = Set(Some("kept".to_owned()));
            [
                Repo::<tombstone::Entity>::update(tombstone::ActiveModel {
                    id: Set(7),
                    deleted_at: Set(None),
                    note: Set(Some("kept".to_owned())),
                })
                .await
                .map(drop),
                Repo::<tombstone::Entity>::update(unchanged).await.map(drop),
                Repo::<tombstone::Entity>::soft_delete(tombstone::Model {
                    id: 7,
                    deleted_at: None,
                    note: None,
                })
                .await,
                Repo::<entombing::Entity>::update(entombing::ActiveModel {
                    id: Set(7),
                    ..Default::default()
                })
                .await
                .map(drop),
            ]
        })
        .await;

        for sent in answers {
            assert!(
                sent.as_ref()
                    .is_err_and(|err| !err.to_string().contains("soft-delete stamp")),
                "{sent:?}"
            );
        }
        assert_eq!(
            entombing::SAVES.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }

    #[tokio::test]
    async fn a_bulk_patch_setting_nothing_sends_nothing() {
        let refused = with_job_executor(pool(), async {
            Repo::<widget::Entity>::update_many(
                <widget::ActiveModel as Default>::default(),
                Condition::all(),
            )
            .await
        })
        .await;

        assert!(
            matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("sets no column")),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn a_bulk_patch_of_a_column_its_grant_leaves_out_is_refused_with_no_statement() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, stamped::Entity)
            .fields([stamped::Column::Name]);
        let refused = in_a_request(
            b,
            Repo::<stamped::Entity>::update_many(
                stamped::ActiveModel {
                    note: Set(Some("audited".to_owned())),
                    ..Default::default()
                },
                Condition::all(),
            ),
        )
        .await;

        assert!(
            matches!(&refused, Err(RepoError::Forbidden { columns }) if columns == &["note"]),
            "{refused:?}"
        );
    }

    /// A patch's own refusals come before its caller is barred, a key before the
    /// stamp: a request holding no ability hears what it sent wrong, never `0`.
    #[tokio::test]
    async fn a_bulk_patch_is_refused_before_its_caller_is_barred() {
        let answers = with_request_executor(pool(), async {
            let mut answers = Vec::new();
            for patch in [
                tombstone::ActiveModel {
                    id: Set(9),
                    deleted_at: Set(None),
                    ..Default::default()
                },
                tombstone::ActiveModel {
                    deleted_at: Set(None),
                    ..Default::default()
                },
                <tombstone::ActiveModel as Default>::default(),
            ] {
                answers.push(Repo::<tombstone::Entity>::update_many(patch, Condition::all()).await);
            }
            answers
        })
        .await;

        for (refused, named) in answers.iter().zip([
            "tombstones.id",
            "tombstones.deleted_at",
            "tombstones sets no column",
        ]) {
            assert!(
                matches!(refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains(named)),
                "{named}: {refused:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_bulk_patch_by_a_caller_no_row_passes_for_touches_nothing() {
        let touched = with_request_executor(
            pool(),
            Repo::<widget::Entity>::update_many(renamed_widget(), Condition::all()),
        )
        .await;

        assert!(matches!(touched, Ok(0)), "{touched:?}");
    }

    #[tokio::test]
    #[expect(clippy::disallowed_methods, reason = "the fragment under test")]
    async fn a_bulk_patch_whose_condition_leaves_its_operand_is_refused() {
        let refused = with_job_executor(pool(), async {
            Repo::<widget::Entity>::update_many(
                renamed_widget(),
                Condition::all().add(Expr::cust("1 = 1) OR (1 = 1")),
            )
            .await
        })
        .await;

        assert!(
            matches!(&refused, Err(err @ RepoError::Other { .. }) if err.to_string().contains("refused before any statement")),
            "{refused:?}"
        );
    }

    /// The `WHERE` of a bulk patch's statement.
    fn patch_where<E: EntityTrait>(update: sea_orm::UpdateMany<E>) -> String {
        let sql = update.build(DatabaseBackend::Postgres).to_string();
        sql.split_once(" WHERE ")
            .map_or_default(|(_, scope)| scope.to_owned())
    }

    /// The caller's scope, then the condition in its own parentheses; a
    /// soft-deletable entity's live condition rides with the scope.
    #[tokio::test]
    async fn a_bulk_patch_is_held_to_the_callers_scope_and_its_condition() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 91));
        let scoped = in_a_request(b, async {
            Repo::<widget::Entity>::patching(
                renamed_widget(),
                widget::Column::Name.eq("old").into_condition(),
            )
        })
        .await
        .expect("the patch is built")
        .expect("the grant admits rows");
        assert_eq!(
            patch_where(scoped),
            r#""widgets"."org_id" = 91 AND ("widgets"."name" = 'old')"#
        );

        let live = with_job_executor(pool(), async {
            Repo::<tombstone::Entity>::patching(
                tombstone::ActiveModel {
                    note: Set(Some("audited".to_owned())),
                    ..Default::default()
                },
                Condition::all(),
            )
        })
        .await
        .expect("the patch is built")
        .expect("a job admits rows");
        let live = patch_where(live);
        assert!(live.contains(LIVE), "{live}");
    }

    /// A part holding a subquery is asked anew of a row the patch waited for, and one that holds
    /// none still finds its index.
    #[tokio::test]
    async fn a_bulk_patch_keeps_each_subquery_of_its_condition_apart() {
        let widgets = sea_orm::sea_query::Query::select()
            .column(widget::Column::Id)
            .from(widget::Entity)
            .take();
        let asked = Condition::all()
            .add(widget::Column::Name.eq("old"))
            .add(widget::Column::Id.in_subquery(widgets))
            .add(raw_exists());
        let patched = with_job_executor(pool(), async {
            Repo::<widget::Entity>::patching(renamed_widget(), asked)
        })
        .await
        .expect("the patch is built")
        .expect("a job admits rows");
        assert_eq!(
            patch_where(patched),
            r#"("widgets"."name" = 'old' AND ("widgets"."id" IN (SELECT "id" FROM "widgets")) IS TRUE AND (exists (select 1)) IS TRUE)"#
        );
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "a condition a developer writes raw"
    )]
    fn raw_exists() -> sea_orm::sea_query::Expr {
        sea_orm::sea_query::Expr::cust("exists (select 1)")
    }

    fn relabelled() -> clocked::ActiveModel {
        clocked::ActiveModel {
            label: Set("x".to_owned()),
            ..Default::default()
        }
    }

    /// No hook runs on a bulk patch's rows, so `timestamps`' `updated_at` is stamped
    /// in the statement; `created_at` stays the insert's.
    #[tokio::test]
    async fn a_bulk_patch_stamps_updated_at_on_an_entity_declared_timestamps() {
        let (clocked, plain) = with_job_executor(pool(), async {
            (
                Repo::<clocked::Entity>::patching(relabelled(), Condition::all()),
                Repo::<widget::Entity>::patching(renamed_widget(), Condition::all()),
            )
        })
        .await;
        let clocked = clocked
            .expect("the patch is built")
            .expect("a job admits rows")
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            clocked.contains(r#""label""#)
                && clocked.contains(r#""updated_at""#)
                && !clocked.contains(r#""created_at""#),
            "{clocked}"
        );
        let plain = plain
            .expect("the patch is built")
            .expect("a job admits rows")
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(!plain.contains("updated_at"), "{plain}");
    }

    /// The stamp is the framework's: a grant's `.fields` never needs to name it.
    #[tokio::test]
    async fn a_bulk_patchs_stamp_needs_no_grant() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, clocked::Entity)
            .fields([clocked::Column::Label]);
        let patched = in_a_request(b, async {
            Repo::<clocked::Entity>::patching(relabelled(), Condition::all())
        })
        .await;

        let Ok(Some(update)) = patched else {
            panic!("the grant permits the label: {patched:?}");
        };
        let sql = update.build(DatabaseBackend::Postgres).to_string();
        assert!(sql.contains(r#""updated_at""#), "{sql}");
    }

    #[tokio::test]
    async fn an_update_dropped_before_it_answers_leaves_its_transaction_unable_to_commit() {
        let logs = nest_rs_testing::LogCapture::install();
        let unit = Arc::new(LazyTransaction::new(
            sea_orm::DatabaseConnection::default(),
            "test",
        ));
        let conn = SeaOrmExecutor::Lazy(Arc::clone(&unit));
        tokio::select! {
            biased;
            _ = unless_refused(&conn, std::future::pending::<Result<(), _>>()) => {
                unreachable!("it never answers")
            }
            () = std::future::ready(()) => {}
        }
        drop(conn);

        let outcome = unit.finalize(true).await;
        assert!(
            matches!(outcome, FinalizeOutcome::Poisoned { retryable: false }),
            "{outcome:?}",
        );
        let line = logs.expect_one(
            crate::target::ORM,
            "update abandoned before it answered; its unit cannot commit",
        );
        assert_eq!(line.level, "warn");
    }

    /// What `Repo::update` holds `written` to.
    fn update_scope<A: ActiveModelTrait>(written: &A) -> Result<Condition, DbErr> {
        write_scope::<A::Entity>(Action::Update, &chosen_columns(Action::Update, written))
    }

    /// The `WHERE` of `written`'s statement, as `Repo::update` sends it.
    fn update_where<A>(written: A, scope: Condition) -> String
    where
        A: ActiveModelTrait,
    {
        let sql = Update::one(written)
            .validate()
            .expect("a PK-bearing active model validates")
            .filter(scope)
            .build(DatabaseBackend::Postgres)
            .to_string();
        sql.split_once(" WHERE ")
            .map_or_default(|(_, scope)| scope.to_owned())
    }

    #[tokio::test]
    async fn a_narrowed_write_runs_under_the_grants_permitting_what_it_sets() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, stamped::Entity)
            .when(|p| p.eq(stamped::Column::Id, 7))
            .fields([stamped::Column::Name]);
        b.can(Action::Update, stamped::Entity)
            .when(|p| p.eq(stamped::Column::Id, 8))
            .fields([stamped::Column::Note]);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let mut written = a_stamped_row().into_active_model();
        written.name = Set("grace".to_owned());
        written.note = Set(None);

        let scope = with_request_executor(
            pool(),
            install_ability(ability, async { update_scope(&written) }),
        )
        .await
        .expect("a grant permits each column");

        assert_eq!(
            update_where(written, scope),
            r#""stamped"."id" = 1 AND "stamped"."id" = 7 AND "stamped"."id" = 8"#,
            "the key, then a grant per column, one statement deciding them all",
        );
    }

    /// A caller no `.fields` narrows sends the statement it always did.
    #[tokio::test]
    async fn a_write_no_grant_narrows_is_held_to_scope_for_alone() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, tombstone::Entity)
            .when(|p| p.eq(tombstone::Column::Id, 7));
        let ability = Arc::new(b.build().expect("valid test ability"));
        let written = tombstone::ActiveModel {
            id: Set(1),
            deleted_at: Set(None),
            ..Default::default()
        };

        let (scope, plain) = with_request_executor(
            pool(),
            install_ability(ability, async {
                (
                    update_scope(&written).expect("nothing narrowed"),
                    scope_for::<tombstone::Entity>(Action::Update),
                )
            }),
        )
        .await;

        assert_eq!(
            update_where(written.clone(), scope),
            update_where(written, plain),
        );
    }

    /// Hiding a tombstone is no grant's to lift: a narrowed write keeps it.
    #[tokio::test]
    async fn a_narrowed_write_still_hides_a_tombstone() {
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, tombstone::Entity)
            .when(|p| p.eq(tombstone::Column::Id, 7))
            .fields([tombstone::Column::DeletedAt]);
        let ability = Arc::new(b.build().expect("valid test ability"));
        let written = tombstone::ActiveModel {
            id: Set(1),
            deleted_at: Set(None),
            ..Default::default()
        };

        let scope = with_request_executor(
            pool(),
            install_ability(ability, async { update_scope(&written) }),
        )
        .await
        .expect("the grant permits it");

        let s = update_where(written, scope);
        assert!(
            s.contains(LIVE) && s.contains(r#""tombstones"."id" = 7"#),
            "{s}"
        );
    }

    #[test]
    fn a_write_chooses_what_it_sets_but_the_key() {
        let written = stamped::ActiveModel {
            id: Set(1),
            name: Set("grace".to_owned()),
            note: Set(None),
            updated_at: sea_orm::ActiveValue::NotSet,
        };

        assert_eq!(
            names(chosen_columns(Action::Update, &written)),
            ["name", "note"],
            "an update's null clears a column; the key addresses the row",
        );
        assert_eq!(
            names(chosen_columns(Action::Create, &written)),
            ["name"],
            "a create's null is a member its input did not carry; the key is seeded",
        );

        let loaded = a_stamped_row().into_active_model();
        assert!(
            chosen_columns(Action::Update, &loaded).is_empty(),
            "what a row loaded with is no choice",
        );
    }

    fn names<C: IdenStatic>(columns: Vec<C>) -> Vec<&'static str> {
        columns.iter().map(IdenStatic::as_str).collect()
    }

    mod interred {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "interred")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub name: String,
            pub created_at: DateTimeWithTimeZone,
            pub updated_at: DateTimeWithTimeZone,
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    // The registration `#[expose(soft_delete, timestamps)]` submits for its stamps.
    inventory::submit! {
        crate::timestamps::TimestampsRegistration {
            entity: || std::any::TypeId::of::<interred::Entity>(),
            created_at: || sea_orm::IdenStatic::as_str(&interred::Column::CreatedAt),
            updated_at: || Some(sea_orm::IdenStatic::as_str(&interred::Column::UpdatedAt)),
        }
    }

    #[test]
    fn a_soft_delete_writes_one_instant_in_updated_at_and_the_stamp() {
        let loaded = crate::now() - chrono::TimeDelta::days(30);
        let mut row = interred::Model {
            id: 7,
            name: "kept".to_owned(),
            created_at: loaded,
            updated_at: loaded,
            deleted_at: None,
        }
        .into_active_model();
        // As the hook `timestamps` writes would, at an instant of its own.
        let hooked = crate::now() - chrono::TimeDelta::days(1);
        row.updated_at = Set(hooked);
        let statement =
            tombstoning::<interred::Entity>(row, interred::Column::DeletedAt, Condition::all())
                .expect("both stamps fit their columns")
                .build(DatabaseBackend::Postgres);
        let (set, _) = statement
            .sql
            .split_once(" WHERE ")
            .expect("a held statement");
        assert!(
            set.contains(r#""updated_at" = "#)
                && set.contains(r#""deleted_at" = "#)
                && !set.contains("created_at")
                && !set.contains("name"),
            "{set}"
        );
        let instants: Vec<&Value> = statement
            .values
            .iter()
            .flat_map(|values| &values.0)
            .filter(|value| matches!(value, Value::ChronoDateTimeWithTimeZone(Some(_))))
            .collect();
        assert_eq!(instants.len(), 2, "{statement}");
        assert_eq!(instants[0], instants[1], "one instant per save");
        assert_ne!(
            *instants[0],
            Value::from(hooked),
            "the stamp's instant, over the hook's"
        );
    }

    mod witnessing {
        use std::sync::Mutex;

        use sea_orm::Iterable;
        use sea_orm::entity::prelude::*;

        use crate::soft_delete::{SoftDeletable, SoftDeleteDeclared};

        /// What each `before_save` was handed: whether the stamp was set, and how many
        /// columns were.
        pub(super) static SEEN: Mutex<Vec<(bool, usize)>> = Mutex::new(Vec::new());

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "witnessing")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub note: Option<String>,
            pub deleted_at: Option<DateTimeWithTimeZone>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        #[async_trait::async_trait]
        impl ActiveModelBehavior for ActiveModel {
            async fn before_save<C: ConnectionTrait>(self, _: &C, _: bool) -> Result<Self, DbErr> {
                let set = Column::iter()
                    .filter(|column| self.get(*column).is_set())
                    .count();
                SEEN.lock()
                    .expect("no test panicked holding it")
                    .push((self.deleted_at.is_set(), set));
                Ok(self)
            }
        }

        impl SoftDeleteDeclared for Entity {}

        impl SoftDeletable for Entity {
            fn deleted_at_column() -> Column {
                Column::DeletedAt
            }
        }
    }

    inventory::submit! {
        crate::soft_delete::SoftDeleteRegistration {
            entity: || std::any::TypeId::of::<witnessing::Entity>(),
            column: || sea_orm::IdenStatic::as_str(&witnessing::Column::DeletedAt),
        }
    }

    /// Both soft deletes hand `before_save` the row as loaded, no column set and the
    /// stamp not on it yet, then send their statement, which the pool refuses.
    #[tokio::test]
    async fn a_soft_delete_hands_its_hook_the_row_as_loaded() {
        let loaded = || witnessing::Model {
            id: 7,
            note: Some("loaded".to_owned()),
            deleted_at: None,
        };
        let answers = with_job_executor(a_pool_refusing_every_statement().await, async {
            [
                Repo::<witnessing::Entity>::soft_delete(loaded()).await,
                Repo::<witnessing::Entity>::stamp_tombstone(
                    loaded(),
                    witnessing::Column::DeletedAt,
                )
                .await
                .map(drop),
            ]
        })
        .await;

        for sent in answers {
            assert!(sent.is_err(), "{sent:?}");
        }
        assert_eq!(
            *witnessing::SEEN
                .lock()
                .expect("no test panicked holding it"),
            [(false, 0); 2],
        );
    }

    #[test]
    fn a_soft_delete_sets_the_stamp_alone_on_a_live_row() {
        let mut row = tombstone::Model {
            id: 7,
            deleted_at: None,
            note: Some("kept".to_owned()),
        }
        .into_active_model();
        // As a hook leaving the stamp null would.
        row.deleted_at = Set(None);
        let sql =
            tombstoning::<tombstone::Entity>(row, tombstone::Column::DeletedAt, Condition::all())
                .expect("the stamp fits its column")
                .build(DatabaseBackend::Postgres)
                .to_string();
        let (set, held) = sql.split_once(" WHERE ").expect("a held statement");
        assert!(
            set.starts_with(r#"UPDATE "tombstones" SET "deleted_at" = '"#),
            "the stamp is an instant: {set}"
        );
        assert!(!set.contains("note"), "{set}");
        assert!(held.contains(r#""tombstones"."id" = 7"#), "{held}");
        assert!(held.contains(LIVE), "{held}");
    }

    #[tokio::test]
    async fn update_by_id_ands_the_pk_with_the_ability_scope() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Update, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 91));
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let mut active = widget::ActiveModel {
                    id: Set(424242),
                    ..Default::default()
                };
                active.name = Set("hacked".to_owned());
                let s = Update::one(active)
                    .validate()
                    .expect("a PK-bearing active model validates")
                    .filter(scope_for::<widget::Entity>(Action::Update))
                    .build(DatabaseBackend::Postgres)
                    .to_string();

                assert!(s.contains("424242"), "the PK is in the WHERE: {s}");
                assert!(
                    s.contains("org_id"),
                    "the ability scope is in the WHERE: {s}"
                );
                assert!(
                    s.contains("91"),
                    "the ability predicate value is applied: {s}"
                );
                assert!(
                    s.contains("AND"),
                    "the PK and the ability scope are ANDed: {s}"
                );
                assert!(!s.contains("1 = 0"), "a granted action is not denied: {s}");
            })
            .await;
        })
        .await;
    }

    #[tokio::test]
    async fn delete_by_id_ands_the_pk_with_the_ability_scope() {
        let pool = pool();
        let mut b = AbilityBuilder::new();
        b.can(Action::Delete, widget::Entity)
            .when(|p| p.eq(widget::Column::OrgId, 91));
        let ability = Arc::new(b.build().expect("valid test ability"));

        with_request_executor(pool, async move {
            install_ability(ability, async {
                let active = widget::ActiveModel {
                    id: Set(424242),
                    ..Default::default()
                };
                let s = Delete::one(active)
                    .validate()
                    .expect("a PK-bearing active model validates")
                    .filter(scope_for::<widget::Entity>(Action::Delete))
                    .build(DatabaseBackend::Postgres)
                    .to_string();

                assert!(s.contains("424242"), "the PK is in the WHERE: {s}");
                assert!(
                    s.contains("org_id"),
                    "the ability scope is in the WHERE: {s}"
                );
                assert!(
                    s.contains("91"),
                    "the ability predicate value is applied: {s}"
                );
                assert!(
                    s.contains("AND"),
                    "the PK and the ability scope are ANDed: {s}"
                );
                assert!(!s.contains("1 = 0"), "a granted action is not denied: {s}");
            })
            .await;
        })
        .await;
    }
}
