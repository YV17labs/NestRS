//! Covers `src/draft/tables.rs`, `indexes.rs`, `foreign_keys.rs` and `labels.rs` where nothing
//! stands yet.

#![expect(
    dead_code,
    reason = "an entity is declared for its table, and no test reads a row of one"
)]

use nest_rs_database::__private::{BelongsTo, Entity as _, Timestamp};
use nest_rs_orm_macros::{column_enum, entity};
use uuid::Uuid;

use super::Bench;
use crate::accounts::{Account, Badge, Device, ExternalAccount, Invoice, Region, Session};
use crate::blog::{Author, Comment, Post, Report, Vote};

#[tokio::test]
async fn a_blog_is_drafted_as_a_person_writes_it() {
    let blog = [
        Author::info(),
        Comment::info(),
        Post::info(),
        Report::info(),
        Vote::info(),
        Account::info(),
        Badge::info(),
        Device::info(),
        ExternalAccount::info(),
        Invoice::info(),
        Region::info(),
        Session::info(),
    ];
    let mut bench = Bench::new("").await;
    let (files, said) = bench.drawn(&blog).await;
    let [file] = &files[..] else {
        panic!("one file: {files:#?}");
    };
    assert_eq!(file.name, "drafted");
    assert_eq!(file.sql, include_str!("blog.sql"));
    let tables = [
        "Author", "Post", "Comment", "Region", "Account", "Badge", "Device", "Invoice", "Report",
        "Session", "Vote",
    ];
    let said_of = tables.map(|name| {
        let table = name.to_lowercase();
        format!("{name}: no table {table:?} in schema public; created")
    });
    assert_eq!(said, said_of);
    bench.correct(&[
        (
            "banned boolean NOT NULL DEFAULT …",
            "banned boolean NOT NULL DEFAULT false",
        ),
        ("DEFAULT …", "DEFAULT 'draft'"),
    ]);
    bench.holds(1, &blog).await;
}

#[column_enum(type = "billing.order_state")]
enum OrderState {
    #[column(name = "it's new")]
    New,
    Paid,
}

#[entity(
    table = "billing.order",
    unique(shop_id, number),
    index(shop_id, state)
)]
struct Order {
    id: Uuid,
    shop_id: Uuid,
    shop: BelongsTo<Shop>,
    number: i32,
    state: OrderState,
    past: Vec<OrderState>,
    #[column(default = "it's a \\ note")]
    note: String,
    #[column(name = "Total", default = -1)]
    total: i64,
    parent_id: Option<Uuid>,
    #[relation(key = parent_id, on_delete = set_null)]
    parent: BelongsTo<Order>,
}

#[entity]
struct Shop {
    #[column(key, default)]
    id: Uuid,
    #[column(generated)]
    label: String,
    last_order_id: Option<Uuid>,
    #[relation(key = last_order_id, on_delete = set_null)]
    last_order: BelongsTo<Order>,
}

/// Its indexes and its key would be cut, two of them to one name.
#[entity(table = "measurements_of_every_sensor_in_every_warehouse_of_the_company")]
struct Measurement {
    #[column(key)]
    warehouse: i32,
    #[column(key)]
    sensor: i32,
    #[column(index)]
    taken_at: Timestamp,
    #[column(index)]
    taken_by: Uuid,
    shop_id: Uuid,
    shop: BelongsTo<Shop>,
}

#[tokio::test]
async fn two_tables_that_point_at_each_other_are_closed_once_both_stand() {
    let entities = [Measurement::info(), Order::info(), Shop::info()];
    let mut bench = Bench::new("").await;
    let (files, said) = bench.drawn(&entities).await;
    let [file] = &files[..] else {
        panic!("one file: {files:#?}");
    };
    assert_eq!(file.sql, include_str!("shop.sql"));
    let long = "measurements_of_every_sensor_in_every_warehouse_of_the_company";
    assert_eq!(
        said,
        [
            r#"Shop: no table "shop" in schema public; created"#,
            r#"Order: no table "billing"."order"; created"#,
            &format!("Measurement: no table {long:?} in schema public; created"),
            r#"Shop.last_order_id: no foreign key to "billing"."order" (id) on delete set null; added"#,
        ]
    );
    bench.correct(&[
        ("(…)", "('shop')"),
        ("DEFAULT …", "DEFAULT gen_random_uuid()"),
    ]);
    bench.holds(1, &entities).await;
}

#[tokio::test]
async fn two_indexes_of_a_new_table_that_derive_one_name_are_told_apart() {
    #[entity(index(author, kind))]
    struct Post {
        id: i64,
        author: i64,
        kind: i64,
        #[column(index)]
        author_kind: i64,
    }
    let mut bench = Bench::new("").await;
    let (files, _) = bench.drawn(&[Post::info()]).await;
    for made in [
        "CREATE INDEX post_author_kind_idx ON post (author, kind);",
        "CREATE INDEX post_author_kind_idx1 ON post (author_kind);",
    ] {
        assert!(files[0].sql.contains(made), "{}", files[0].sql);
    }
    bench.holds(1, &[Post::info()]).await;
}
