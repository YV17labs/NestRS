//! The framework's own ORM.
//!
//! Nothing of it is public yet: what stands here is reached by the framework's
//! own crates alone, until the ORM is handed to apps.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod advisory_lock;
mod draft;
mod embedded_probe;
mod ended;
mod error;
mod exposure;
mod fresh_rows;
mod insertion;
mod migrations;
mod process;
mod repo;
mod repo_aggregate;
mod repo_chunks;
mod repo_delete_many;
mod repo_deletion;
mod repo_group_by;
mod repo_insert;
mod repo_insert_many;
mod repo_insert_many_or_existing;
mod repo_insert_many_or_update;
mod repo_insert_or_existing;
mod repo_insert_or_update;
mod repo_load;
mod repo_lock;
mod repo_rows;
mod repo_scope;
mod repo_select;
mod repo_sync;
mod repo_union;
mod repo_unscoped;
mod repo_update;
mod repo_update_many;
mod repo_write;
mod retry;
mod scratch_database;
#[cfg(feature = "seed")]
mod seed;
mod slug;
mod stored_row;
mod synced;
#[cfg(feature = "test-support")]
mod testing;
mod upsertion;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::advisory_lock::{advisory_lock, try_advisory_lock};
    pub use crate::draft::{
        Answer, Draft, DraftFile, Kept, Outcome, Question, draft, drafted, run_draft,
    };
    pub use crate::embedded_probe::{EmbeddedProbe, EmbeddedProbeFallback};
    pub use crate::ended::Ended;
    pub use crate::error::{Diagnostics, RepoError};
    pub use crate::exposure::{Alone, Complete, Exposable, Expose, Exposes, nullable_schema};
    pub use crate::insertion::Insertion;
    pub use crate::migrations::{Down, Migration, Part, Waits, migrate, run_migrate};
    pub use crate::repo::Repo;
    pub use crate::repo_aggregate::RepoAggregate;
    pub use crate::repo_chunks::RepoChunks;
    pub use crate::repo_delete_many::RepoDeleteMany;
    pub use crate::repo_group_by::RepoGroupBy;
    pub use crate::repo_insert::RepoInsert;
    pub use crate::repo_insert_many::RepoInsertMany;
    pub use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
    pub use crate::repo_insert_many_or_update::RepoInsertManyOrUpdate;
    pub use crate::repo_insert_or_existing::RepoInsertOrExisting;
    pub use crate::repo_insert_or_update::RepoInsertOrUpdate;
    pub use crate::repo_load::RepoLoad;
    pub use crate::repo_lock::{RepoLock, Unwaiting, Waiting};
    pub use crate::repo_select::RepoSelect;
    pub use crate::repo_sync::RepoSync;
    pub use crate::repo_union::{RepoUnion, UnionSide};
    pub use crate::repo_unscoped::RepoUnscoped;
    pub use crate::repo_update::{RepoUpdate, Set, Unset};
    pub use crate::repo_update_many::RepoUpdateMany;
    pub use crate::retry::retry_on_conflict;
    pub use crate::scratch_database::ScratchDatabase;
    #[cfg(feature = "seed")]
    pub use crate::seed::{
        Definition, Factory, FactorySettable, Fake, Graph, LinkedSeeder, Making, Parents, Seeder,
        Told, define, make, make_one, run_seed, seed,
    };
    pub use crate::slug::resolve_unique_slug;
    #[cfg(feature = "graphql")]
    pub use crate::stored_row::AnExposedRowIsNoObject;
    pub use crate::stored_row::{AStoredRowCrossesNoWire, NothingExposed, StoredRow};
    pub use crate::synced::Synced;
    #[cfg(feature = "test-support")]
    pub use crate::testing::{TestAppBuilderExt, TestDatabase, unqualified};
    pub use crate::upsertion::Upsertion;
    #[cfg(feature = "seed")]
    pub use futures_util::future::BoxFuture;
    pub use nest_rs_authz::__private::{
        ExposedColumns, Judged, JudgedRow, RefusedAnswer, RowJudge, WireRow, inventory,
    };
    #[cfg(feature = "graphql")]
    pub use nest_rs_authz::__private::{judged_at, judged_field};
    pub use nest_rs_authz::Grantable;
    pub use nest_rs_database::__private::{RowCondition, RowCount, WireType};
    #[cfg(feature = "graphql")]
    pub use nest_rs_graphql::async_graphql;
    pub use nest_rs_orm_macros::migrations;
    #[cfg(feature = "seed")]
    pub use nest_rs_orm_macros::{factory, seeder};
    pub use schemars;
    pub use serde;
}
