//! What an entity says of its table past its columns: what is unique, what is indexed,
//! which row each relation points to, and what deleting that row does.

use nest_rs_database::__private::{
    BelongsTo, Condition, Criteria, Entity, ErasedCondition, HasMany, HasOne, IndexInfo, OnDelete,
    RowFilter, Statement, TableShape, Timestamp, Value,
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

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Seller {
    id: i64,
    #[column(unique)]
    code: String,
    #[relation(key = seller_code, to = code, filter = Offer::price.gt(0))]
    offers: HasMany<Offer>,
    #[relation(key = seller_code, to = code, order_by = Offer::price.asc())]
    cheapest: HasOne<Offer>,
    badge: HasOne<Badge>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Offer {
    id: i64,
    price: i32,
    seller_code: String,
    #[relation(key = seller_code, to = code)]
    seller: BelongsTo<Seller>,
    deleted_at: Option<Timestamp>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Badge {
    id: i64,
    #[column(unique)]
    seller_id: i64,
    seller: BelongsTo<Seller>,
}

/// The `WHERE` of a read of what meets `condition`, or why it is not sent.
fn asking<E: Entity>(condition: Condition<E>) -> String {
    let mut asked = Criteria::new();
    asked.filter(condition);
    let read = Statement::rows(E::info(), RowFilter::unscoped(), asked);
    let (_, asked) = read.text().split_once(" WHERE ").expect("a condition");
    let plain = asked
        .replace("OPERATOR(pg_catalog.", "")
        .replace("pg_catalog.", "");
    plain.replace("=) ", "= ").replace(">) ", "> ")
}

#[test]
fn an_entity_says_the_rows_that_point_to_it() {
    let said: Vec<_> = Seller::info()
        .inverses
        .iter()
        .map(|by| {
            (
                by.name,
                (by.target)().name,
                by.key.to_string(),
                by.to,
                by.one,
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            ("offers", "Offer", "seller_code".into(), 1, false),
            ("cheapest", "Offer", "seller_code".into(), 1, false),
            ("badge", "Badge", "seller_id".into(), 0, true),
        ]
    );
    assert!(Seller::info().relations.is_empty());
    let columns = Seller::info().columns.iter().map(|column| column.field);
    assert_eq!(columns.collect::<Vec<_>>(), ["id", "code"]);
}

#[test]
fn a_condition_asks_of_the_rows_a_relation_reaches_or_of_those_it_chooses() {
    let whole = r#"EXISTS (SELECT 1 FROM "offer" AS t2 WHERE t2."seller_code" = t1."code" AND t2."deleted_at" IS NULL AND t2."price" > $1::int4"#;
    assert_eq!(asking(Seller::offers.exists()), format!("{whole})"));
    assert_eq!(
        asking(Seller::offers.has(Offer::id.eq(7))),
        format!(r#"{whole} AND t2."id" = $2::int8)"#)
    );
    assert_eq!(
        asking(Seller::cheapest.has(Offer::id.eq(7))),
        concat!(
            r#"EXISTS (SELECT 1 FROM (SELECT t2."id", t2."price", t2."seller_code", t2."deleted_at" "#,
            r#"FROM "offer" AS t2 WHERE t2."seller_code" = t1."code" AND t2."deleted_at" IS NULL "#,
            r#"ORDER BY t2."price" ASC, t2."id" ASC LIMIT $1::int8) AS t3 WHERE t3."id" = $2::int8)"#,
        )
    );
    // One of them is there whichever it is.
    assert_eq!(
        asking(Seller::cheapest.exists()),
        r#"EXISTS (SELECT 1 FROM "offer" AS t2 WHERE t2."seller_code" = t1."code" AND t2."deleted_at" IS NULL)"#
    );
    assert_eq!(
        asking(Seller::badge.exists()),
        r#"EXISTS (SELECT 1 FROM "badge" AS t2 WHERE t2."seller_id" = t1."id")"#
    );
    // The orders of the use come before the declaration's.
    let ordered = Seller::offers.order_by(Offer::id.desc()).offset(3);
    assert!(
        asking(ordered.has(Offer::price.eq(2)))
            .contains(r#"ORDER BY t2."id" DESC OFFSET $2::int8) AS t3"#)
    );
}

#[test]
fn a_rule_that_bars_by_the_rows_a_relation_chooses_is_refused_unsent() {
    let rule = |by: Condition<Seller>| {
        let filter = RowFilter::scoped(by.into(), |_| ErasedCondition::always());
        Statement::rows(Seller::info(), filter, Criteria::new())
    };
    let chosen = || Seller::cheapest.has(Offer::price.lt(3));
    let refused = |statement: &Statement| {
        let refused = |value: &&Value| matches!(value, Value::Refused(..));
        statement
            .values()
            .iter()
            .find(refused)
            .map(|value| match value {
                Value::Refused(_, why) => *why,
                _ => "",
            })
    };
    assert_eq!(refused(&rule(chosen())), None);
    assert_eq!(
        refused(&rule(!chosen())),
        Some(
            "a rule that bars by a relation with an order or a bound would be lifted by deleting \
             the row it chooses: say it of every row"
        )
    );
    assert_eq!(refused(&rule(!Seller::offers.exists())), None);
    // A caller who asks for it is told of the rows as they are: it bars nothing.
    assert!(asking(!chosen()).starts_with("NOT (EXISTS (SELECT 1 FROM (SELECT "));
}
