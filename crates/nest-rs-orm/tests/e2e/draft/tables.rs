//! Covers `src/draft/tables.rs`, `indexes.rs`, `foreign_keys.rs` and `labels.rs` where nothing
//! stands yet.

#![expect(
    dead_code,
    reason = "an entity is declared for its table, and no test reads a row of one"
)]

use nest_rs_database::__private::{BelongsTo, Decimal, Entity as _, HasMany, HasOne, Timestamp};
use nest_rs_orm_macros::{column_enum, column_group, entity};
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

#[entity]
struct Publisher {
    id: i64,
    #[column(unique)]
    code: String,
    parent_code: Option<String>,
    #[relation(key = parent_code, to = code)]
    parent: BelongsTo<Publisher>,
    #[relation(key = parent_code, to = code)]
    imprints: HasMany<Publisher>,
    #[relation(filter = Volume::pages.gt(100))]
    volumes: HasMany<Volume>,
    #[relation(key = editor_id)]
    edited: HasMany<Volume>,
    #[relation(order_by = Volume::id.desc())]
    latest: HasOne<Volume>,
    logo: HasOne<Logo>,
    #[relation(key = publisher_code, to = code)]
    coupons: HasMany<Coupon>,
}

#[entity]
struct Volume {
    id: i64,
    pages: i32,
    publisher_id: i64,
    publisher: BelongsTo<Publisher>,
    editor_id: Option<i64>,
    #[relation(on_delete = set_null)]
    editor: BelongsTo<Publisher>,
}

#[entity]
struct Logo {
    id: i64,
    #[column(unique)]
    publisher_id: i64,
    #[relation(on_delete = cascade)]
    publisher: BelongsTo<Publisher>,
}

#[entity]
struct Coupon {
    id: i64,
    publisher_code: String,
    #[relation(key = publisher_code, to = code)]
    publisher: BelongsTo<Publisher>,
}

/// Each key points to the column its relation names, and what points back writes nothing.
#[tokio::test]
async fn a_key_points_to_the_column_its_relation_names() {
    let entities = [
        Coupon::info(),
        Logo::info(),
        Publisher::info(),
        Volume::info(),
    ];
    let mut bench = Bench::new("").await;
    let (files, said) = bench.drawn(&entities).await;
    let [file] = &files[..] else {
        panic!("one file: {files:#?}");
    };
    assert_eq!(file.sql, include_str!("publisher.sql"), "{said:#?}");
    bench.holds(1, &entities).await;
}

/// The column stands, and no index holds it unique: that one comes first.
#[tokio::test]
async fn a_key_to_a_column_waits_for_what_holds_it_unique() {
    let entities = [Coupon::info(), Publisher::info()];
    let mut bench = Bench::new(
        "CREATE TABLE publisher (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
             code text NOT NULL, parent_code text);
         CREATE TABLE coupon (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY,
             publisher_code text NOT NULL);
         INSERT INTO publisher (code) VALUES ('a');
         INSERT INTO coupon (publisher_code) VALUES ('a');",
    )
    .await;
    let (files, _) = bench.drawn(&entities).await;
    let whole: String = files.iter().map(|file| &*file.sql).collect();
    let at = |text: &str| {
        whole
            .find(text)
            .unwrap_or_else(|| panic!("{text}: {whole}"))
    };
    assert!(
        at("CREATE UNIQUE INDEX") < at("REFERENCES publisher (code) ON DELETE RESTRICT"),
        "{whole}"
    );
    bench.holds(files.len(), &entities).await;
}

/// What the boot refuses of the entities themselves is said, and no file is written for it.
#[tokio::test]
async fn a_relation_that_is_to_be_corrected_drafts_nothing() {
    #[entity(table = "depot")]
    struct Depot {
        id: i64,
        code: i64,
        #[relation(key = by_code)]
        parcels: HasMany<Crate>,
        #[relation(key = depot_id)]
        parcel: HasOne<Crate>,
        #[relation(key = depot_id, filter = Crate::depot.has(Depot::ring.exists()))]
        ring: HasMany<Crate>,
    }
    #[entity(table = "crate")]
    struct Crate {
        id: i64,
        depot_id: i64,
        depot: BelongsTo<Depot>,
        by_code: i64,
        #[relation(key = by_code, to = code)]
        coded: BelongsTo<Depot>,
    }
    let bench = Bench::new("").await;
    let cases: [(&[_], &[_]); 2] = [
        (
            &[Crate::info(), Depot::info()],
            &[
                "Depot.parcels: the relation of `Crate` by \"crate\".\"by_code\" points to `code`: say \
                 `to = code`",
                "Depot.parcel: \"crate\".\"depot_id\" is not unique: mark it so, or say which row with \
                 `order_by`",
                "Depot.ring: what it asks never ends, Depot.ring asks Depot.ring",
            ],
        ),
        (
            &[Crate::info()],
            &["Crate.by_code: it points to \"depot\".\"code\", which is not unique: mark it so"],
        ),
    ];
    for (entities, lines) in cases {
        let ended = bench.asked(entities, "").await;
        let ended = ended.expect_err("one to correct").to_string();
        let why = "nothing was written\n      why        no migration changes what an entity says";
        assert!(ended.starts_with(why), "{ended}");
        for line in lines {
            assert!(ended.contains(line), "{line}: {ended}");
        }
    }
}

#[tokio::test]
async fn a_new_table_and_a_new_column_have_the_sizes_their_fields_say() {
    #[column_group]
    struct Place {
        #[column(length = 2)]
        country: String,
        city: String,
    }
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        #[column(length = 200)]
        name: String,
        #[column(precision = 10, scale = 2)]
        price: Decimal,
        notes: String,
        made_in: Place,
    }
    #[entity(table = "article")]
    struct Priced {
        id: Uuid,
        #[column(length = 12)]
        code: Option<String>,
    }
    let mut bench = Bench::new("").await;
    let (files, _) = bench.drawn(&[Article::info()]).await;
    let [file] = &files[..] else {
        panic!("one file: {files:#?}");
    };
    assert_eq!(
        file.sql,
        "CREATE TABLE article (
    id uuid PRIMARY KEY,
    name varchar(200) NOT NULL,
    price numeric(10,2) NOT NULL,
    notes text NOT NULL,
    made_in_country varchar(2) NOT NULL,
    made_in_city text NOT NULL
);

-- down
DROP TABLE article;
"
    );
    bench.up();
    let entities = [Article::info(), Priced::info()];
    let (files, said) = bench.drawn(&entities).await;
    assert_eq!(
        said,
        [r#"Priced.code: no column "code"; added as varchar(12), may be null"#]
    );
    let added = "ALTER TABLE article ADD COLUMN code varchar(12);";
    assert!(files[0].sql.starts_with(added), "{}", files[0].sql);
    bench.holds(1, &entities).await;
}

/// Two entities read one column, and the first of them says no size.
#[tokio::test]
async fn a_column_is_made_of_the_size_any_entity_of_its_table_says() {
    #[entity(table = "article")]
    struct Article {
        id: Uuid,
        name: String,
        code: Option<String>,
    }
    #[entity(table = "article")]
    struct Named {
        id: Uuid,
        #[column(length = 16)]
        name: String,
        #[column(length = 8)]
        code: Option<String>,
    }
    let entities = [Article::info(), Named::info()];
    let mut bench = Bench::new("").await;
    let (files, _) = bench.drawn(&entities).await;
    assert_eq!(files.len(), 1, "{files:#?}");
    assert!(
        files[0].sql.contains("name varchar(16) NOT NULL"),
        "{files:#?}"
    );
    let stands = "CREATE TABLE article (id uuid PRIMARY KEY, name uuid NOT NULL);";
    let mut bench = Bench::new(stands).await;
    let (files, said) = bench.drawn(&entities).await;
    assert_eq!(
        said,
        [
            r#"Article.code: no column "code"; added as varchar(8), may be null"#,
            "Article.name: the column is uuid, and the field reads text; made varchar(16), where \
             every value fits",
        ]
    );
    assert_eq!(files.len(), 2, "{files:#?}");
}
