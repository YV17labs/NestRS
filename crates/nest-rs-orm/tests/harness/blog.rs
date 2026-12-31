//! A blog two orgs share: its entities, and the unit of work one of its people reads in.

use std::sync::Arc;

use nest_rs_authz::__private::{RowRules, install_ability};
use nest_rs_authz::{Ability, AbilityBuilder};
use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_database::__private::{
    BelongsTo, BelongsToMany, DatabasePool, DatabaseUnitOfWork, HasMany, HasOne, Timestamp,
};
use nest_rs_database::{
    ExecutorScope, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec, run_unit,
};
use nest_rs_orm::__private::{RepoError, RepoInsert};
use nest_rs_orm_macros::{column_enum, column_group, entity};

#[entity]
pub(crate) struct Author {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) name: String,
    #[column(default)]
    pub(crate) banned: bool,
    pub(crate) deleted_at: Option<Timestamp>,
    pub(crate) posts: HasMany<Post>,
    #[relation(order_by = Post::id.desc())]
    pub(crate) latest_post: HasOne<Post>,
    #[relation(filter = Post::status.eq(PostStatus::Published))]
    pub(crate) published_posts: HasMany<Post>,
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
    pub(crate) comments: HasMany<Comment>,
    pub(crate) votes: HasMany<Vote>,
    #[relation(order_by = PostTag::position.asc())]
    pub(crate) tags: BelongsToMany<Tag, PostTag>,
    #[relation(filter = PostTag::pinned.eq(true), order_by = Tag::name.asc())]
    pub(crate) pinned_tags: BelongsToMany<Tag, PostTag>,
}

/// A word posts are filed under.
#[entity]
pub(crate) struct Tag {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) name: String,
    pub(crate) author_id: Option<i64>,
    pub(crate) author: BelongsTo<Author>,
    pub(crate) deleted_at: Option<Timestamp>,
    pub(crate) posts: BelongsToMany<Post, PostTag>,
}

/// That a post is filed under a tag, and in what place.
#[entity]
pub(crate) struct PostTag {
    #[column(key)]
    pub(crate) post_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) post: BelongsTo<Post>,
    #[column(key)]
    pub(crate) tag_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) tag: BelongsTo<Tag>,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) position: i64,
    #[column(default)]
    pub(crate) pinned: bool,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// What fills the two, for a test that reads them: 24 tags, every fifth deleted, every seventh of
/// org 2, and on each post some of them, one link in nine deleted.
pub(crate) const TAGS: &str = "\
    INSERT INTO tag SELECT n, CASE WHEN n % 7 = 0 THEN 2 ELSE 1 END, chr(97 + (n * 11 % 24)), nullif(n % 6, 0), CASE WHEN n % 5 = 0 THEN now() END \
        FROM generate_series(1, 24) n; \
    INSERT INTO post_tag SELECT p.id, t.id, p.org_id, (p.id * 7 + t.id * 13) % 17, (p.id / 10 + t.id) % 3 = 0, \
        CASE WHEN (p.id / 10 + t.id) % 9 = 0 THEN now() END FROM post p, tag t WHERE (p.id / 10 + t.id) % 4 <> 0;";

#[entity]
pub(crate) struct Comment {
    pub(crate) id: i64,
    #[column(tenant)]
    pub(crate) org_id: i64,
    pub(crate) post_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) post: BelongsTo<Post>,
    pub(crate) reply_to: Option<i64>,
    #[relation(key = reply_to, on_delete = cascade)]
    pub(crate) replied: BelongsTo<Comment>,
    pub(crate) pinned_by: Option<i64>,
    #[relation(key = pinned_by, on_delete = set_null)]
    pub(crate) pinner: BelongsTo<Author>,
    pub(crate) body: String,
    pub(crate) deleted_at: Option<Timestamp>,
    #[relation(key = reply_to)]
    pub(crate) replies: HasMany<Comment>,
    #[relation(key = reply_to, order_by = Comment::id.desc())]
    pub(crate) latest_reply: HasOne<Comment>,
}

/// The one vote of an author on a post.
#[entity]
pub(crate) struct Vote {
    #[column(key)]
    pub(crate) post_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) post: BelongsTo<Post>,
    #[column(key)]
    pub(crate) author_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) author: BelongsTo<Author>,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// What someone said against a comment, whose post is kept while it stands.
#[entity]
pub(crate) struct Report {
    pub(crate) id: i64,
    pub(crate) comment_id: i64,
    #[relation(on_delete = cascade)]
    pub(crate) comment: BelongsTo<Comment>,
    pub(crate) post_id: i64,
    pub(crate) post: BelongsTo<Post>,
    pub(crate) deleted_at: Option<Timestamp>,
}

#[column_group]
#[derive(PartialEq)]
pub(crate) struct Owner {
    pub(crate) region: String,
    pub(crate) code: Option<String>,
}

#[column_group]
#[derive(PartialEq)]
pub(crate) struct Zone {
    pub(crate) name: Option<String>,
    pub(crate) code: Option<String>,
}

/// One whose every group is its caller's to be granted: one with a member no null stands in, one
/// with none, and one that may be none.
#[entity]
#[derive(PartialEq)]
pub(crate) struct Lot {
    pub(crate) id: i64,
    #[column(unique)]
    pub(crate) slug: String,
    #[column(granted)]
    pub(crate) owner: Owner,
    #[column(granted)]
    pub(crate) zone: Zone,
    #[column(granted)]
    pub(crate) site: Option<Owner>,
}

/// The two columns of each group of a [`Lot`].
pub(crate) const GROUPS: [[&str; 2]; 3] = [
    ["owner_region", "owner_code"],
    ["zone_name", "zone_code"],
    ["site_region", "site_code"],
];

/// `insert`, saying of the group at `place` its code alone, and each other whole.
pub(crate) fn coded<W>(insert: RepoInsert<Lot, W>, place: usize) -> RepoInsert<Lot, W> {
    let owner = || Owner {
        region: "eu".into(),
        code: Some("a".into()),
    };
    let zone = Zone {
        name: Some("eu".into()),
        code: Some("a".into()),
    };
    let insert = match place {
        0 => insert.set(Lot::owner.code, Some("b".to_owned())),
        _ => insert.set(Lot::owner, owner()),
    };
    let insert = match place {
        1 => insert.set(Lot::zone.code, Some("b".to_owned())),
        _ => insert.set(Lot::zone, zone),
    };
    match place {
        2 => insert.set(Lot::site.code, Some("b".to_owned())),
        _ => insert.set(Lot::site, Some(owner())),
    }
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

/// The columns `answer` is refused for, and nothing else is.
pub(crate) fn forbidden<T>(answer: Result<T, RepoError>) -> Vec<String> {
    match answer.map(drop) {
        Err(RepoError::Forbidden { columns, .. }) => columns,
        other => panic!("a refusal: {other:?}"),
    }
}

/// The keys `answer` says point to no row its caller may read, and nothing else is said.
pub(crate) fn unknown<T>(answer: Result<T, RepoError>) -> Vec<String> {
    match answer.map(drop) {
        Err(RepoError::UnknownReference { columns, .. }) => columns,
        other => panic!("a key out of reach: {other:?}"),
    }
}

pub(crate) const REQUEST: Unit =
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
