//! A select chooses columns and values of its own rows, eight at most.

use nest_rs::authz::Read;
use nest_rs::database::__private::BelongsTo;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::{entity, expression};

#[entity]
pub struct User {
    pub id: i64,
    pub name: String,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    pub author: BelongsTo<User>,
}

fn refused() {
    let posts = || Repo::<Post>::scoped(Read);
    posts().select(User::name);
    posts().select((Post::id, User::name));
    posts().select(Post::author);
    posts().select(expression!("lower({User::name})" as String));
    posts().with(Post::author).select(Post::id);
    let id = Post::id;
    posts().select((id, id, id, id, id, id, id, id, id));
}

fn main() {}
