//! A blog two orgs share: its entities, and the unit of work one of its people reads in.

use std::sync::Arc;

use nest_rs_authz::__private::{RowRules, install_ability};
use nest_rs_authz::{Ability, AbilityBuilder};
use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_database::__private::{BelongsTo, DatabasePool, DatabaseUnitOfWork, Timestamp};
use nest_rs_database::{
    ExecutorScope, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec, run_unit,
};
use nest_rs_orm::__private::RepoError;
use nest_rs_orm_macros::{column_enum, entity};

#[entity]
pub(crate) struct Author {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) name: String,
    #[column(default)]
    pub(crate) banned: bool,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[column_enum]
pub(crate) enum PostStatus {
    Draft,
    Published,
}

#[entity]
pub(crate) struct Post {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    #[column(granted)]
    pub(crate) author_id: Option<i64>,
    pub(crate) author: BelongsTo<Author>,
    #[column(unique)]
    pub(crate) slug: String,
    pub(crate) title: String,
    #[column(default)]
    pub(crate) status: PostStatus,
    pub(crate) created_at: Timestamp,
    pub(crate) updated_at: Timestamp,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[entity]
pub(crate) struct Comment {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) post_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) post: BelongsTo<Post>,
    pub(crate) body: String,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// The ability `rules` write.
pub(crate) fn ability(rules: impl FnOnce(&mut RowRules<'_>)) -> Ability {
    let mut builder = AbilityBuilder::new();
    rules(&mut RowRules::of(&mut builder));
    builder.build().expect("rules as they are meant")
}

/// Whom a unit works for.
pub(crate) enum For {
    Caller(Ability),
    /// A request no guard gave an ability.
    Nobody,
    Job,
}

#[derive(Debug)]
pub(crate) enum Failed {
    Repo(RepoError),
    Unit(UnhonouredError),
}

impl From<RepoError> for Failed {
    fn from(met: RepoError) -> Self {
        Self::Repo(met)
    }
}

const REQUEST: Unit =
    nest_rs_core::__private::declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message");

/// What `body` answers in a unit of work on `pool`, kept where it is `Ok`.
pub(crate) async fn unit<T: Send>(
    pool: DatabasePool,
    of: For,
    body: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, Failed> {
    unit_under(TransactionPolicy::PerUnit, pool, of, body).await
}

/// The same, `policy` saying what its statements run in.
pub(crate) async fn unit_under<T: Send>(
    policy: TransactionPolicy,
    pool: DatabasePool,
    of: For,
    body: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, Failed> {
    let binding: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(pool));
    let scope = match of {
        For::Job => ExecutorScope::Job,
        _ => ExecutorScope::Request,
    };
    let body = async {
        Ok(match of {
            For::Caller(ability) => install_ability(Arc::new(ability), body).await?,
            For::Nobody | For::Job => body.await?,
        })
    };
    let spec = UnitSpec::new(REQUEST, scope, policy);
    let unkept = |why| Err(Failed::Unit(why));
    run_unit(Some(&binding), spec, body, Result::is_ok, unkept).await
}
