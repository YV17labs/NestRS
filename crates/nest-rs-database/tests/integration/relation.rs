//! What an entity says of its table past its columns: what is unique, what is indexed,
//! which row each relation points to, and what deleting that row does.

use nest_rs_database::__private::{
    BelongsTo, Condition, Criteria, Entity, ErasedCondition, HasMany, HasOne, IndexInfo, Lengthens,
    Loading, OnDelete, ReadAs, Relation, RelationKind, RowFilter, Statement, TableShape, Timestamp,
    Value,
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
    let read = plain(&Statement::rows(E::info(), RowFilter::unscoped(), asked));
    let (_, asked) = read.split_once(" WHERE ").expect("a condition");
    asked.to_owned()
}

/// The text of `statement`, its schemas left out.
fn plain(statement: &Statement) -> String {
    let text = statement.text().replace("OPERATOR(pg_catalog.", "");
    let text = text.replace("pg_catalog.", "").replace("=) ", "= ");
    text.replace(">) ", "> ")
}

/// The read of the rows `filter` reaches, and of `member` beside each.
fn beside<E: Entity>(filter: RowFilter, member: impl Lengthens<E, E>) -> Statement {
    let mut asked = Criteria::new();
    drop(member.lengthen(ReadAs::new(E::read), &mut asked));
    Statement::rows(E::info(), filter, asked)
}

fn refused(statement: &Statement) -> Option<&'static str> {
    let why = |value: &Value| match value {
        Value::Refused(_, why) => Some(*why),
        _ => None,
    };
    statement.values().iter().find_map(why)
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
fn a_rule_that_asks_for_the_rows_a_relation_chooses_is_refused_unsent() {
    let rule = |by: Condition<Seller>| {
        let filter = RowFilter::scoped(by.into(), |_| ErasedCondition::always());
        Statement::rows(Seller::info(), filter, Criteria::new())
    };
    let chosen = || Seller::cheapest.has(Offer::price.lt(3));
    for by in [chosen(), !chosen()] {
        assert_eq!(
            refused(&rule(by)),
            Some(
                "a rule asks no relation with an order or a bound: deleting the row it chooses \
                 would open what it closes. Say it of every row"
            )
        );
    }
    assert_eq!(refused(&rule(!Seller::offers.exists())), None);
    // A caller who asks for it is told of the rows as they are: it bars nothing.
    assert!(asking(!chosen()).starts_with("NOT (EXISTS (SELECT 1 FROM (SELECT "));
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Bid {
    id: i64,
    offer_id: i64,
    offer: BelongsTo<Offer>,
}

/// What a relation reaches is held to its reader where it is joined: anywhere after, it would take
/// the row it is added to away.
#[test]
fn a_row_one_points_to_is_joined_where_it_is_held_to_its_reader() {
    let bids = RowFilter::scoped(Bid::id.gt(0).into(), |target| match target.name {
        "Offer" => Offer::id.gt(1).into(),
        _ => ErasedCondition::always(),
    });
    let offer = Bid::offer.filter(Offer::price.gt(3)).with(Offer::seller);
    assert_eq!(
        plain(&beside::<Bid>(bids, offer)),
        concat!(
            r#"SELECT t1."id", t1."offer_id", "#,
            r#"t2."id", t2."price", t2."seller_code", t2."deleted_at", t3."id", t3."code" "#,
            r#"FROM "bid" AS t1 "#,
            r#"LEFT JOIN "offer" AS t2 ON t2."id" = t1."offer_id" AND t2."deleted_at" IS NULL "#,
            r#"AND t2."id" > $1::int8 AND t2."price" > $2::int4 "#,
            r#"LEFT JOIN "seller" AS t3 ON t2."id" IS NOT NULL AND t3."code" = t2."seller_code" "#,
            r#"WHERE t1."id" > $3::int8"#,
        )
    );
}

/// The one row that points to another is joined as the one a key finds is: no order says which, and
/// its key is unique.
#[test]
fn the_one_row_that_points_to_another_is_joined_too() {
    assert_eq!(
        plain(&beside::<Seller>(RowFilter::unscoped(), Seller::badge)),
        concat!(
            r#"SELECT t1."id", t1."code", t2."id", t2."seller_id" FROM "seller" AS t1 "#,
            r#"LEFT JOIN "badge" AS t2 ON t2."seller_id" = t1."id""#,
        )
    );
}

#[entity]
struct Room {
    id: i64,
    #[relation(filter = Door::room.has(Room::doors.exists()))]
    doors: HasMany<Door>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Door {
    id: i64,
    room_id: i64,
    room: BelongsTo<Room>,
}

/// The boot refuses it; what an entity no app imports asks is refused unsent, and never overflows.
#[test]
fn a_relation_whose_declaration_asks_itself_is_refused_unsent() {
    let endless = "what this relation declares asks for it again, and never ends: ask its rows' \
                   columns alone";
    // As often as it is asked: none is left behind.
    for ask in [Room::doors.exists(), Room::doors.count().gt(1)] {
        let mut asked = Criteria::new();
        asked.filter(ask);
        let rooms = Statement::rows(Room::info(), RowFilter::unscoped(), asked);
        assert_eq!(refused(&rooms), Some(endless));
    }
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Shop {
    id: i64,
    code: String,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Till {
    id: i64,
    shop_code: String,
    #[relation(key = shop_code, to = code)]
    shop: BelongsTo<Shop>,
}

/// Joined, two shops of one code would answer their till twice: the boot refuses it, and so does
/// the read of an entity no app imports.
#[test]
fn a_row_is_joined_by_a_column_one_row_alone_holds() {
    let several = "a relation to one row goes by a column that several may hold: mark it unique";
    let joined = beside::<Till>(RowFilter::unscoped(), Till::shop);
    assert_eq!(refused(&joined), Some(several));
    let mut asked = Criteria::new();
    asked.order_by(Till::shop.select(Shop::id).asc().nulls_last());
    let ordered = Statement::rows(Till::info(), RowFilter::unscoped(), asked);
    assert_eq!(refused(&ordered), Some(several));
    let bid = beside::<Bid>(RowFilter::unscoped(), Bid::offer.with(Offer::seller));
    assert_eq!(refused(&bid), None);
}

/// The parent is asked for as any row is, by its key; the rows a relation chooses are chosen of it
/// alone, whatever the select asks of them after.
#[test]
fn the_rows_of_one_row_are_asked_beside_it() {
    let of = |relation: Relation<Seller, _>, more: Option<Condition<Offer>>| {
        let mut asked = Criteria::new();
        asked.of(relation, 7);
        more.into_iter().for_each(|more| asked.filter(more));
        let read = plain(&Statement::rows(
            Offer::info(),
            RowFilter::unscoped(),
            asked,
        ));
        read.split_once(" WHERE ")
            .expect("a condition")
            .1
            .to_owned()
    };
    assert_eq!(
        of(Seller::offers.order_by(Offer::price.desc()), None),
        concat!(
            r#"t1."deleted_at" IS NULL AND t1."price" > $1::int4 "#,
            r#"AND EXISTS (SELECT 1 FROM "seller" AS t2 WHERE t2."code" = t1."seller_code" "#,
            r#"AND t2."id" = $2::int8) ORDER BY t1."price" DESC, t1."id" DESC"#,
        )
    );
    assert_eq!(
        of(Seller::offers.filter(None::<Condition<Offer>>), None),
        of(Seller::offers, None)
    );
    assert_eq!(
        of(Seller::offers.limit(3), Some(Offer::id.gt(9))),
        concat!(
            r#"t1."deleted_at" IS NULL AND EXISTS (SELECT 1 FROM "seller" AS t2 "#,
            r#"CROSS JOIN LATERAL (SELECT t3."id", t3."price", t3."seller_code", t3."deleted_at" "#,
            r#"FROM "offer" AS t3 WHERE t3."seller_code" = t2."code" AND t3."deleted_at" IS NULL "#,
            r#"AND t3."price" > $1::int4 LIMIT $2::int8) AS t4 "#,
            r#"WHERE t4."id" = t1."id" AND t2."id" = $3::int8) AND t1."id" > $4::int8"#,
        )
    );
}

/// What loading `relation` into `rows` sends, its reader held to an offer dearer than 1.
fn loading<K: RelationKind>(rows: Vec<Seller>, relation: Relation<Seller, K>) -> Option<Statement> {
    let filter = RowFilter::scoped(Offer::price.gt(1).into(), |_| ErasedCondition::always());
    Loading::new(rows, relation, filter).statement().cloned()
}

fn sellers(codes: &[&str]) -> Vec<Seller> {
    let seller = |(id, code): (i64, &&str)| Seller {
        id,
        code: (*code).to_owned(),
    };
    (1..).zip(codes).map(seller).collect()
}

/// The keys come in one array, each once, and each row says which it is for by the one it holds. A
/// bound is each key's own.
#[test]
fn what_a_relation_reaches_from_every_row_is_one_statement() {
    let keys = |statement: &Statement| {
        let lists = statement.values().iter().filter_map(|value| match value {
            Value::List(_, keys) => Some(keys.len()),
            _ => None,
        });
        lists.collect::<Vec<_>>()
    };
    let whole = loading(sellers(&["a", "b", "a"]), Seller::offers).expect("keys");
    assert_eq!(
        plain(&whole),
        concat!(
            r#"SELECT t1."id", t1."price", t1."seller_code", t1."deleted_at" FROM "offer" AS t1 "#,
            r#"WHERE t1."deleted_at" IS NULL AND t1."price" > $1::int4 "#,
            r#"AND t1."price" > $2::int4 AND t1."seller_code" = ANY($3::text[])"#,
        )
    );
    assert_eq!(keys(&whole), [2]);
    let first = loading(sellers(&["a", "b", "a"]), Seller::cheapest).expect("keys");
    assert_eq!(
        plain(&first),
        concat!(
            r#"SELECT nestrs_rows.*, nestrs_from.nestrs_key FROM ROWS FROM (unnest($1::text[])) AS nestrs_from (nestrs_key) "#,
            r#"CROSS JOIN LATERAL (SELECT t1."id", t1."price", t1."seller_code", t1."deleted_at" "#,
            r#"FROM "offer" AS t1 WHERE t1."seller_code" = nestrs_from.nestrs_key "#,
            r#"AND t1."deleted_at" IS NULL AND t1."price" > $2::int4 "#,
            r#"ORDER BY t1."price" ASC, t1."id" ASC LIMIT $3::int8) AS nestrs_rows"#,
        )
    );
    assert_eq!(keys(&first), [2]);
    assert!(loading(Vec::new(), Seller::offers).is_none());
}
