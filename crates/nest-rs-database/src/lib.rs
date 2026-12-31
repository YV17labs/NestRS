//! ORM-agnostic port for the request/job data layer: the unit of work every
//! edge runs through, and the ambient executor its body reads.
//!
//! `nest-rs-database` ships **only the port**. An edge runs each unit of work
//! through [`run_unit`], which asks the bound [`UnitOfWork`] to open it, runs
//! the body with the unit's [`Executor`] installed in the kernel's ambient
//! context, and settles it on the edge's own outcome. The readers
//! ([`current_executor`], [`current_executor_scope`], [`current_unit_of_work`])
//! serve the code the body calls; a streaming body, a DataLoader batch and
//! after-commit work run on a pool unit of the same binding, and a task gets
//! none, so a detached write cannot run outside a unit of work.
//! [`after_commit`] is the one way an effect waits for that unit of work to
//! commit, and [`atomic`](fn@atomic) a savepoint of it that rolls back alone.
//! It is what every ORM integration plugs into — not an ORM itself.
//!
//! The first-class implementation is `nest-rs-seaorm` (SeaORM): it ships
//! `Repo` (row-level filter), `CrudService`, the loader `bind = Service` runs,
//! and `SeaOrmDatabaseModule`, which binds its `UnitOfWork`.
//!
//! ## Extension contract
//!
//! To add a new ORM:
//!
//! 1. Implement [`Executor`] on what your units install, and say what each
//!    handle [holds](Executor::holds): the pool ([`HeldPool`]) or a
//!    transaction ([`HeldTransaction`]). The port reads the rest off that
//!    answer, and no method of the three traits has a default, so a handle
//!    holding a transaction cannot leave one out:
//!    - [`HeldTransaction::after_commit`] holds the work [`after_commit`]
//!      hands it, runs it after the commit — or after a unit that succeeded
//!      without opening one — and drops it otherwise; on a pool the port runs
//!      the work at once.
//!    - [`HeldTransaction::savepoint`] and [`HeldPool::transaction`] open the
//!      [`AtomicBlock`] [`atomic`](fn@atomic) runs its work in — a savepoint
//!      of the transaction, a transaction of its own on the pool — settled
//!      once. A resilience policy runs each attempt of a call it may send
//!      again in the savepoint, and on the pool itself.
//!    - [`HeldTransaction::outbox`] and [`HeldPool::outbox`] answer the
//!      outbox of step 5, or `None` for a driver keeping none.
//! 2. Implement [`UnitOfWork`]: `open` answers an [`OpenUnit`] for the
//!    [`UnitSpec`] an edge declares — a transaction opened on the unit's first
//!    touch for [`TransactionPolicy::PerUnit`], the pool for
//!    [`TransactionPolicy::Pool`] — whose `settle` commits or rolls back.
//!    Bind it once, through [`provide_unit_of_work`] from your module: every
//!    edge then opens its units through it, and every lifecycle hook runs in
//!    one.
//! 3. Provide your own `Repo`-equivalent query API that calls
//!    [`current_executor`] and recovers your handle off what it holds
//!    ([`Holds::downcast_ref`]) — a type private to your crate, so a service
//!    reading [`current_executor`] finds no handle it could run a statement on
//!    that your row filter never saw.
//! 4. Match [`ExecutorScope`] and [`TransactionPolicy`] with a `_` arm that
//!    fails closed: both can grow in a minor release.
//! 5. Keep the queue port's transactional outbox, so a job pushed inside a
//!    unit is filed after its commit and never on its rollback: implement
//!    [`OutboxStore`] over a table of your own, bind it as
//!    `Arc<dyn OutboxStore>` beside your unit of work and import the queue
//!    port's `QueueOutboxModule`, which attaches the relay draining it; then answer
//!    an [`Outbox`] from every handle holding a transaction, writing on that
//!    transaction once the store is armed, and an [`OutboxKept`] from the pool
//!    handles your units install too, for a cancel there. A handle answering
//!    `None` has its pushes filed at once, and a rollback leaves the job
//!    behind.
//!
//! A new ORM integration ships its own row-level-filter equivalent: the
//! SeaORM pieces (`Repo`, `condition_for`, the bound-row loader) are unreachable from it.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod answers_apart;
#[cfg(feature = "postgres")]
mod arithmetic;
#[cfg(feature = "postgres")]
mod asked_columns;
mod atomic;
mod block_notes;
#[cfg(feature = "postgres")]
mod changeset;
#[cfg(feature = "postgres")]
mod column;
#[cfg(feature = "postgres")]
mod column_list;
#[cfg(feature = "postgres")]
mod column_name;
#[cfg(feature = "postgres")]
mod column_size;
#[cfg(feature = "postgres")]
mod comparison;
#[cfg(feature = "postgres")]
mod condition;
#[cfg(feature = "postgres")]
mod config;
#[cfg(feature = "postgres")]
mod connection;
#[cfg(feature = "postgres")]
mod criteria;
#[cfg(feature = "postgres")]
mod date;
#[cfg(feature = "postgres")]
mod day;
#[cfg(feature = "postgres")]
mod decimal;
#[cfg(feature = "postgres")]
mod declared;
#[cfg(feature = "postgres")]
mod dialer;
#[cfg(feature = "postgres")]
mod difference;
#[cfg(feature = "postgres")]
mod direct_dialer;
#[cfg(feature = "postgres")]
mod document_probe;
#[cfg(feature = "postgres")]
mod engine;
#[cfg(feature = "postgres")]
mod engine_error;
#[cfg(feature = "postgres")]
mod engines;
#[cfg(feature = "postgres")]
mod entity;
#[cfg(feature = "postgres")]
mod entity_proof;
#[cfg(feature = "postgres")]
mod erased_condition;
mod error;
mod executor;
#[cfg(feature = "postgres")]
mod expression;
#[cfg(feature = "postgres")]
mod field;
#[cfg(feature = "postgres")]
mod finite;
mod held_work;
#[cfg(feature = "postgres")]
mod indicator;
#[cfg(feature = "postgres")]
mod insertable;
#[cfg(feature = "postgres")]
mod inventory;
#[cfg(feature = "postgres")]
mod json;
#[cfg(feature = "postgres")]
mod json_path;
#[cfg(feature = "postgres")]
mod key;
#[cfg(feature = "postgres")]
mod lease;
#[cfg(feature = "postgres")]
mod leftover;
#[cfg(feature = "postgres")]
mod link;
#[cfg(feature = "postgres")]
mod literal;
#[cfg(feature = "postgres")]
mod loadable;
#[cfg(feature = "postgres")]
mod loaded_rows;
#[cfg(feature = "postgres")]
mod loading;
#[cfg(feature = "postgres")]
mod local_date_time;
#[cfg(feature = "postgres")]
mod minted;
#[cfg(feature = "postgres")]
mod module;
#[cfg(feature = "postgres")]
mod new_row;
mod notice;
#[cfg(feature = "postgres")]
mod on_delete;
#[cfg(feature = "postgres")]
mod order;
mod outbox;
#[cfg(feature = "postgres")]
mod pool;
#[cfg(feature = "postgres")]
mod read_as;
mod readable_rows;
#[cfg(feature = "postgres")]
mod reference;
#[cfg(feature = "postgres")]
mod relation;
#[cfg(feature = "postgres")]
mod relation_criteria;
#[cfg(feature = "postgres")]
mod relation_info;
#[cfg(feature = "postgres")]
mod relation_kind;
#[cfg(feature = "postgres")]
mod row_condition;
#[cfg(feature = "postgres")]
mod row_count;
#[cfg(feature = "postgres")]
mod row_filter;
#[cfg(feature = "postgres")]
mod row_lock;
#[cfg(feature = "postgres")]
mod row_reader;
#[cfg(feature = "postgres")]
mod row_with;
#[cfg(feature = "postgres")]
mod rows;
#[cfg(feature = "postgres")]
mod selectable;
#[cfg(feature = "postgres")]
mod settable;
#[cfg(feature = "postgres")]
mod soft_deletable;
#[cfg(feature = "postgres")]
mod sql;
#[cfg(feature = "postgres")]
mod statement;
#[cfg(feature = "postgres")]
mod stored_as;
#[cfg(feature = "graphql")]
mod stored_on_graphql;
#[cfg(feature = "postgres")]
mod subject;
#[cfg(feature = "postgres")]
mod subquery;
#[cfg(feature = "postgres")]
mod table;
#[cfg(feature = "postgres")]
mod table_shape;
mod target;
#[cfg(feature = "postgres")]
mod tenanted;
#[cfg(feature = "postgres")]
mod text;
#[cfg(feature = "postgres")]
mod time;
#[cfg(feature = "postgres")]
mod timestamp;
mod truth;
#[cfg(feature = "postgres")]
mod union_row;
#[cfg(feature = "postgres")]
mod unique_key;
mod unit;
#[cfg(feature = "postgres")]
mod unit_of_work;
#[cfg(feature = "postgres")]
mod unit_pool;
#[cfg(feature = "postgres")]
mod unit_transaction;
#[cfg(feature = "postgres")]
mod unit_turn;
mod unseen_commit;
#[cfg(feature = "postgres")]
mod url;
#[cfg(feature = "postgres")]
mod value;
#[cfg(feature = "postgres")]
mod wire_id;
#[cfg(feature = "graphql")]
mod wire_scalar;
#[cfg(feature = "postgres")]
mod wire_type;
#[cfg(feature = "postgres")]
mod writable;

pub use atomic::{AtomicBlock, atomic};
pub use error::{AtomicError, OutboxError, UnhonouredError};
pub use executor::{
    Deferred, Executor, ExecutorScope, HeldPool, HeldTransaction, Holds, after_commit,
    current_executor, current_executor_scope,
};
pub use held_work::wait_for_held_work;
pub use outbox::{ClaimedRecord, Outbox, OutboxClaim, OutboxKept, OutboxRecord, OutboxStore};
pub use unit::{
    BACKEND_REMEDY, JobRef, OpenUnit, Settlement, TransactionPolicy, UnitOfWork, UnitSpec,
    current_unit_of_work, provide_unit_of_work, run_unit,
};
pub use unseen_commit::UnseenCommit;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's sibling crates. Not API: may change in any
    //! release.

    pub use crate::answers_apart::{AnswersApart, answered_apart};
    pub use crate::error::{is_in_doubt, said_above_doubt};
    pub use crate::executor::{
        InstalledSavepoint, SettlingSavepoint, installed_scope, with_executor, with_job_executor,
        with_request_executor,
    };
    pub use crate::held_work::giving_up;
    #[cfg(feature = "postgres")]
    pub use crate::readable_rows::readable;
    pub use crate::readable_rows::{AskedRow, ReadableRows, readable_rows};
    pub use crate::truth::Truth;
    pub use crate::unit::{current_unit, run_unit_bounded};
    pub use crate::unseen_commit::{Unseen, unheard, watched};
    #[cfg(feature = "postgres")]
    pub use nest_rs_core::inventory;

    #[cfg(feature = "graphql")]
    pub use crate::stored_on_graphql::StoredOnGraphql;
    #[cfg(feature = "postgres")]
    pub use crate::{
        asked_columns::AskedColumns,
        changeset::Changeset,
        column::Column,
        column_list::ColumnList,
        column_name::ColumnName,
        column_size::ColumnSize,
        comparison::{Bounds, Compared, Containing, Given, OneValue, Values},
        condition::{Condition, Unequal},
        config::{DatabaseConfig, Pooler},
        criteria::Criteria,
        date::Date,
        day::Day,
        decimal::Decimal,
        declared::Declared,
        difference::{Difference, Differing, differences},
        direct_dialer::{DirectDialer, SessionId},
        document_probe::{DocumentProbe, DocumentProbeFallback},
        engine::Catalog,
        engine_error::{EngineError, ErrorClass},
        engines::{MIGRATION_LOCK, catalog},
        entity::{
            ColumnInfo, Entity, EntityInfo, IndexInfo, KeyValue, Stamp, WrittenAt, keyed, stamp,
            written_at,
        },
        erased_condition::ErasedCondition,
        expression::{Expr, Expression, generated},
        field::{
            Constant, Field, FieldInfo, MemberInfo, Members, columns, holds, indexed,
            left_to_its_table, member, place,
        },
        insertable::Insertable,
        inventory::{
            LinkedEntity, Over, Pointed, Pointer, linked_entities, over, pointing_to,
            pointing_within,
        },
        json::{Document, Json},
        json_path::{InDocument, JsonKeys, JsonPath, NumberInDocument},
        key::Key,
        lease::Lease,
        leftover::{Leftover, leftovers, needed},
        link::{Link, LinksOf},
        literal::{Literal, Slot},
        loadable::{Loadable, RowOf},
        loading::Loading,
        local_date_time::LocalDateTime,
        minted::{Minted, counted},
        module::{DatabaseModule, DatabaseSetup},
        new_row::{IntoNewRow, NewRow},
        on_delete::{Emptied, OnDelete, cascade, set_null},
        order::{Nullable, Nulls, NullsSaid, Order, OrderBy, Said, Unsaid},
        pool::DatabasePool,
        read_as::ReadAs,
        reference::Reference,
        relation::{Finds, FoundBy, OfSelect, Relation, found, pointed, pointing, target},
        relation_criteria::RelationCriteria,
        relation_info::{InverseInfo, LinkInfo, RelationInfo},
        relation_kind::{
            AskedBy, BelongsTo, BelongsToMany, ByLink, ByRow, HasMany, HasOne, RelationKind,
            ToMany, ToOne,
        },
        row_condition::RowCondition,
        row_count::RowCount,
        row_filter::{Reaches, ReachesByEach, RowFilter},
        row_lock::{IfHeld, RowLock},
        row_reader::RowReader,
        row_with::{Adds, Lengthens, LengthensRelated, RowWith},
        rows::{Extreme, Rows, Summed},
        selectable::{Aggregated, Answered, Groupable, Grouped, Selectable},
        settable::{Granted, InGroup, Inserting, Kept, OfRows, Settable, Whose},
        soft_deletable::{Erased, SoftDeletable},
        statement::Statement,
        stored_as::{ConvertedInto, ParsedFrom, StoredAs, deserialize_stored, serialize_stored},
        subject::Subject,
        subquery::{OfCaller, Subquery},
        table::Table,
        table_shape::{ColumnShape, ForeignKeyShape, IndexShape, TableShape},
        tenanted::Tenanted,
        text::TextError,
        time::Time,
        timestamp::Timestamp,
        union_row::{UnionRow, UnionValue},
        unique_key::UniqueKey,
        unit_of_work::DatabaseUnitOfWork,
        unit_turn::UnitTurn,
        url::DatabaseUrl,
        value::{
            Array, ColumnType, Equal, Listed, Numeric, Ordered, Ranked, Scalar, SqlType, Textual,
            Value, Whole, is_no, text_in_sql,
        },
        wire_id::{WireId, WireIp},
        wire_type::WireType,
        writable::Writable,
    };

    /// The span targets this crate owns.
    pub mod target {
        pub use crate::target::{DATABASE, ORM};
    }
}
