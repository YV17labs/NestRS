//! What an entity says of its table past its columns: what is unique, what is indexed,
//! which row each relation points to, and what deleting that row does.

use nest_rs_database::__private::{
    BelongsTo, Entity, ErasedCondition, IndexInfo, OnDelete, TableShape,
};
use nest_rs_orm_macros::entity;
use uuid::Uuid;

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(unique(org_id, slug), index(org_id, votes), index(votes, org_id))]
struct Post {
    id: i64,
    org_id: Uuid,
    #[column(unique)]
    slug: String,
    #[column(index)]
    votes: i32,
    author_id: i64,
    author: BelongsTo<User>,
    #[relation(key = checked_by, on_delete = set_null)]
    reviewer: BelongsTo<User>,
    checked_by: Option<i64>,
    #[column(unique)]
    cover_id: i64,
    #[relation(on_delete = cascade)]
    cover: BelongsTo<Cover>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct User {
    id: i64,
    pinned_id: Option<i64>,
    #[relation(on_delete = restrict)]
    pinned: BelongsTo<Post>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Cover {
    id: i64,
}

#[test]
fn an_entity_says_what_is_unique_and_what_is_indexed() {
    let index = |columns: &'static [usize], unique| IndexInfo { columns, unique };
    assert_eq!(
        Post::info().indexes,
        [
            index(&[2], true),
            index(&[3], false),
            index(&[6], true),
            index(&[1, 2], true),
            index(&[1, 3], false),
            index(&[3, 1], false),
        ]
    );
    assert_eq!(Cover::info().indexes, []);
}

#[test]
fn a_relation_says_its_key_its_target_and_what_a_delete_does() {
    let said = |entity: &nest_rs_database::__private::EntityInfo| -> Vec<_> {
        let relations = entity.relations.iter();
        relations
            .map(|relation| (relation.key, (relation.target)().name, relation.on_delete))
            .collect()
    };
    let post = Post::info();
    assert_eq!(
        said(post),
        [
            (4, "User", OnDelete::Restrict),
            (5, "User", OnDelete::SetNull),
            (6, "Cover", OnDelete::Cascade),
        ]
    );
    assert_eq!(post.columns.len(), 7, "a relation is no column");
    let user = (post.relations[0].target)();
    assert_eq!(said(user), [(1, "Post", OnDelete::Restrict)]);
    assert!(std::ptr::eq((user.relations[0].target)(), post));
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Review {
    id: i64,
    of: Option<String>,
    #[relation(key = of, to = slug)]
    post: BelongsTo<Post>,
}

#[test]
fn a_key_finds_the_column_its_relation_names_and_else_the_key() {
    let found_by = |entity: &'static nest_rs_database::__private::EntityInfo| -> Vec<String> {
        let relations = entity.relations.iter();
        relations.map(|by| by.found_by().name.to_string()).collect()
    };
    assert_eq!(found_by(Review::info()), ["slug"]);
    assert_eq!(found_by(User::info()), ["id"]);
    let shape = TableShape::from(Review::info());
    assert_eq!(
        shape.foreign_keys[0].to_string(),
        r#"foreign key to "post" (slug) on delete restrict"#
    );
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Portrait {
    id: i64,
    author_id: i64,
    author: BelongsTo<Cover>,
}

#[test]
fn one_condition_is_another_where_the_rows_they_ask_of_are_one_entitys() {
    let of_user = |id: i64| ErasedCondition::from(Post::author.has(User::id.eq(id)));
    let of_cover = ErasedCondition::from(Portrait::author.has(Cover::id.eq(1)));
    assert!(of_user(1) == of_user(1));
    assert!(of_user(1) != of_user(2));
    assert!(of_user(1) != of_cover, "the same key, to another table");
}

#[test]
fn a_condition_names_each_column_it_reads_once() {
    let once = ErasedCondition::all(vec![
        Post::votes.gt(1).into(),
        (Post::author.has(User::id.eq(1)) | Post::votes.lt(9)).into(),
        Post::author_id.eq(1).into(),
    ]);
    let named: Vec<String> = once.columns().iter().map(ToString::to_string).collect();
    assert_eq!(named, ["votes", "author_id"]);
}
