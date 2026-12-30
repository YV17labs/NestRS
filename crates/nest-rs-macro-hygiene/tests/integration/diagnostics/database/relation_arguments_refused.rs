//! A relation points through a column of its entity, and says what a delete does in a word
//! of its own. A key has one relation: two could say two things of one delete.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub author: BelongsTo<User>,
    #[relation(key = checker_id)]
    pub reviewer: BelongsTo<User>,
    pub editor_id: i64,
    #[column(name = "edited_by")]
    #[relation(on_delete = delete)]
    pub editor: BelongsTo<User>,
    #[relation(on_delete = cascade)]
    pub owner_id: i64,
    #[relation(on_destroy = cascade)]
    pub owner: BelongsTo<User>,
    pub sponsor_id: Option<i64>,
    #[relation(on_delete = set_null)]
    pub sponsor: Option<BelongsTo<User>>,
    pub checked_by: i64,
    #[relation(on_delete = delete, key = checked_by)]
    pub checker: BelongsTo<User>,
    #[relation(key = 5)]
    pub witness: BelongsTo<User>,
    #[relation(on_delete = set null, key = checked_by)]
    pub auditor: BelongsTo<User>,
    #[relation(key = "checked_by")]
    pub proof: BelongsTo<User>,
    #[relation(key = Post::checked_by)]
    pub counsel: BelongsTo<User>,
    #[relation(key =)]
    pub notary: BelongsTo<User>,
    #[relation(key = checked_by, to = User::code)]
    pub surety: BelongsTo<User>,
    pub witness_id: i64,
    #[relation(key = witness_id, filter = User::id.eq(1), order_by = User::id.asc())]
    pub seer: BelongsTo<User>,
}

#[entity]
pub struct Comment {
    pub id: i64,
    pub user_id: Option<i64>,
    #[relation(on_delete = cascade)]
    pub user: BelongsTo<User>,
    #[relation(key = user_id, on_delete = set_null)]
    pub author: BelongsTo<User>,
}

#[entity]
pub struct User {
    pub id: i64,
    #[relation(on_delete = cascade)]
    pub posts: HasMany<Post>,
    pub drafts: Option<HasMany<Post>>,
    pub latest_post: Option<HasOne<Post>>,
    #[relation(to = code)]
    pub comments: HasMany<Comment>,
}

fn main() {}
