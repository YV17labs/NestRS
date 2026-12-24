//! What an entity says of its table past its columns: what is unique, what is indexed,
//! which row each relation points to, and what deleting that row does.

use nest_rs_database::__private::{BelongsTo, Entity, IndexInfo, OnDelete};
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
