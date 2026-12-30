//! A rule on the rows of an entity is said of its own columns, on a tenant only where a row has
//! one, and starts from a row where it updates one.

use nest_rs::authz::__private::RowRules;
use nest_rs::authz::{Create, Read, Update};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Country {
    pub id: i64,
    pub name: String,
}

#[entity]
pub struct Post {
    pub id: i64,
    #[column(tenant)]
    pub org_id: i64,
    pub title: String,
}

fn rules(mut rules: RowRules<'_>) {
    rules.can(Update, Post).from(Post::title.eq("draft"));
    rules.can(Read, Post).when(Country::name.eq("France"));
    rules.can(Read, Post).fields((Post::title, Country::name));
    rules.can((Read, Update), Post).from(Post::title.eq("draft"));
    rules.can(Create, NewPost);
    rules.can(Read, (Post, Country)).when(Post::title.eq("draft"));
    rules.tenant(7_i64).can(Read, Country);
    rules.tenant("seven").can(Read, Post);
}

fn main() {}
