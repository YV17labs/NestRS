//! Covers `src/row_reader.rs` and `src/engines/postgres_value.rs`: the rows a real server
//! answers, read into their entity or refused.

use std::fmt::Debug;
use std::net::IpAddr;
use std::str::FromStr;

use nest_rs_core::Secret;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    Answered, Column, ColumnType, Condition, DatabasePool, Date, Decimal, Entity, ErrorClass, Json,
    Lease, LocalDateTime, Time, Timestamp,
};
use nest_rs_orm::__private::{Repo, RepoSelect, unqualified};
use nest_rs_orm_macros::{column_enum, column_type, condition, entity, expression};
use nest_rs_testing::{LogCapture, printed};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::harness::{OnLease as _, empty, execute, pool};
use crate::on_pool::OnPool as _;

#[column_type(String)]
#[derive(PartialEq)]
struct Email(String);

impl TryFrom<String> for Email {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let held = text.contains('@').then(|| Self(text.clone()));
        held.ok_or_else(|| format!("{text:?} has no @"))
    }
}

#[column_enum(type = "billing.state")]
enum State {
    Draft,
    #[column(name = "Sent; paid")]
    Paid,
}

/// The database holds no such type.
#[column_enum(type = "billing.absent")]
enum Absent {
    Draft,
}

/// The database holds no such schema.
#[column_enum(type = "nowhere.state")]
enum Nowhere {
    Draft,
}

#[column_enum]
enum Kind {
    Invoice,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Preferences {
    theme: String,
}

#[entity(table = "billing.every_kind")]
#[derive(PartialEq)]
struct Kinds {
    id: Uuid,
    name: String,
    token: Secret<String>,
    small: i16,
    medium: i32,
    large: i64,
    paid: bool,
    at: Timestamp,
    tiny: i8,
    real: f32,
    double: f64,
    ip: IpAddr,
    ip6: IpAddr,
    price: Decimal,
    finest: Decimal,
    day: Date,
    first: Date,
    hour: Time,
    local: LocalDateTime,
    digest: Vec<u8>,
    labels: Vec<String>,
    days: Vec<Date>,
    nobody: Vec<i64>,
    tokens: Vec<Secret<String>>,
    digests: Vec<Vec<u8>>,
    emails: Vec<Email>,
    email: Email,
    state: State,
    states: Vec<State>,
    kind: Kind,
    preferences: Json<Preferences>,
    no_id: Option<Uuid>,
    no_name: Option<String>,
    no_token: Option<Secret<String>>,
    no_small: Option<i16>,
    no_medium: Option<i32>,
    no_large: Option<i64>,
    no_paid: Option<bool>,
    no_at: Option<Timestamp>,
}

/// That `column`, chosen alone and computed as what its field is, answers what that field does.
async fn answers<T>(column: Column<Kinds, T>, held: &Answered<T>, pool: &DatabasePool)
where
    T: ColumnType,
    Answered<T>: PartialEq + Debug,
{
    let computed = expression!("{column}" as T);
    let chosen = Repo::unscoped().select((column, computed, column));
    let chosen = chosen.all().run(pool).await.expect("it reads");
    let [(first, computed, last)] = &*chosen else {
        panic!("one row: {chosen:?}");
    };
    assert_eq!([first, computed, last], [held; 3]);
}

macro_rules! each_answers {
    ($pool:ident $row:ident: $($field:ident)+) => {$(
        answers(Kinds::$field, &$row.$field, &$pool).await;
    )+};
}

fn read<T: FromStr<Err: Debug>>(text: &str) -> T {
    text.parse().expect(text)
}

#[tokio::test]
async fn each_type_and_its_null_are_read_and_written_alike() {
    let database = empty().await;
    execute(
        &database,
        r#"CREATE SCHEMA billing;
         CREATE TYPE billing.state AS ENUM ('draft', 'Sent; paid');
         CREATE TABLE billing.every_kind (
             id uuid PRIMARY KEY, name varchar(20) NOT NULL, token text NOT NULL,
             small smallint NOT NULL, medium integer NOT NULL, large bigint NOT NULL,
             paid boolean NOT NULL, at timestamptz NOT NULL, tiny smallint NOT NULL,
             real real NOT NULL, double double precision NOT NULL, ip inet NOT NULL,
             ip6 inet NOT NULL, price numeric NOT NULL, finest numeric NOT NULL,
             day date NOT NULL, first date NOT NULL, hour time NOT NULL,
             local timestamp NOT NULL, digest bytea NOT NULL, labels text[] NOT NULL,
             days date[] NOT NULL, nobody bigint[] NOT NULL, tokens text[] NOT NULL,
             digests bytea[] NOT NULL, emails text[] NOT NULL, email text NOT NULL,
             state billing.state NOT NULL, states billing.state[] NOT NULL,
             kind text NOT NULL, preferences jsonb NOT NULL, no_id uuid, no_name text,
             no_token text, no_small smallint, no_medium integer, no_large bigint,
             no_paid boolean, no_at timestamptz
         );
         INSERT INTO billing.every_kind VALUES (
             'a1b2c3d4-0000-4000-8000-000000000007', 'Zoé', 'k3y', -7, -70000,
             -7000000000, true, '1969-12-31T23:59:59.250001Z', -128, '-Infinity', -0.1,
             '192.0.2.1', '2001:db8::1', '-12345.6780',
             '0.0000000000000000000000000001', '2000-02-29', '0001-01-01 BC',
             '23:59:59.999999', '9999-12-31T23:59:59.999999', '\x00ff',
             '{"a,b",""}', '{2000-02-29}', '{}', '{k3y,""}',
             ARRAY['\x00ff', '']::bytea[], '{zoe@example.com}', 'zoe@example.com',
             'Sent; paid', '{"Sent; paid",draft}', 'invoice', '{"theme":"dark","old":1}'
         )"#,
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let held = Kinds::tokens.contains(Secret::from("k3y"))
        & Kinds::digests.contains(vec![0, 255])
        & Kinds::emails.contains(Email("zoe@example.com".into()));
    let rows = Repo::unscoped().filter(held).all_on(&mut lease).await;
    let written = Kinds {
        id: Uuid::from_u128(0xa1b2c3d4_0000_4000_8000_000000000007),
        name: "Zoé".into(),
        token: "k3y".into(),
        small: -7,
        medium: -70_000,
        large: -7_000_000_000,
        paid: true,
        at: read("1969-12-31T23:59:59.250001Z"),
        tiny: -128,
        real: f32::NEG_INFINITY,
        double: -0.1,
        ip: read("192.0.2.1"),
        ip6: read("2001:db8::1"),
        price: read("-12345.6780"),
        finest: read("0.0000000000000000000000000001"),
        day: read("2000-02-29"),
        first: read("0000-01-01"),
        hour: read("23:59:59.999999"),
        local: read("9999-12-31T23:59:59.999999"),
        digest: vec![0, 255],
        labels: vec!["a,b".into(), String::new()],
        days: vec![read("2000-02-29")],
        nobody: vec![],
        tokens: vec!["k3y".into(), "".into()],
        digests: vec![vec![0, 255], vec![]],
        emails: vec![Email("zoe@example.com".into())],
        email: Email("zoe@example.com".into()),
        state: State::Paid,
        states: vec![State::Paid, State::Draft],
        kind: Kind::Invoice,
        preferences: Json(Preferences {
            theme: "dark".into(),
        }),
        no_id: None,
        no_name: None,
        no_token: None,
        no_small: None,
        no_medium: None,
        no_large: None,
        no_paid: None,
        no_at: None,
    };
    let rows = rows.expect("it reads");
    assert_eq!(rows, [written]);
    assert_eq!(rows[0].price.to_string(), "-12345.6780");
    let row = &rows[0];
    each_answers! { pool row:
        id name token small medium large paid at tiny real double ip ip6 price finest day first hour
        local digest labels days nobody tokens digests emails email state states kind preferences
        no_id no_name no_token no_small no_medium no_large no_paid no_at
    }

    let copy = NewKinds {
        no_name: Some("Zoé".into()),
        no_small: Some(-7),
        ..rows[0].clone().into()
    };
    let copy = Repo::unscoped().insert(copy).run(&pool).await;
    let copy = copy.expect("it is written");
    let expected = Kinds {
        id: copy.id,
        no_name: Some("Zoé".into()),
        no_small: Some(-7),
        ..rows[0].clone()
    };
    assert_eq!(copy, expected);
    let kept = Repo::unscoped()
        .limit(None)
        .find_on(copy.id, &mut lease)
        .await;
    assert_eq!(kept.expect("it reads"), Some(expected));
}

#[entity(table = "reading")]
struct Reading {
    id: i64,
}

macro_rules! misread {
    ($($entity:ident { $(#[$name:meta])? $column:ident: $rust:ty })*) => {$(
        #[expect(dead_code, reason = "it is refused, so no field of it is read")]
        #[entity(table = "reading")]
        struct $entity {
            id: i64,
            $(#[$name])?
            $column: $rust,
        }
    )*};
}

misread! {
    Titled { title: String }
    Voted { votes: i64 }
    Seen { seen_at: Timestamp }
    Priced { #[column(name = "amt")] price: i64 }
    Mailed { email: String }
    Located { country: String }
    Graded { grade: i8 }
    Weighed { weight: f64 }
    Routed { net: IpAddr }
    Billed { total: Decimal }
    Opened { opens: Time }
    Born { born: Date }
    Tagged { tags: Vec<String> }
    Scored { scores: Vec<i64> }
    Labelled { labels: Vec<String> }
    Reached { address: Email }
    Copied { emails: Vec<Email> }
    Moderated { state: Kind }
    Preferring { preferences: Json<Preferences> }
    Staged { stage: State }
    Phased { phase: State }
    Listed { stages: Vec<State> }
    Unmade { #[column(name = "phase")] state: Absent }
    Strayed { #[column(name = "phase")] state: Nowhere }
}

async fn refused<E: Entity>(lease: &mut Lease) -> String {
    let read = Repo::<E>::unscoped().limit(None).all_on(lease).await;
    let refused = read.map(drop).expect_err("its field does not read it");
    assert_eq!(refused.class(), ErrorClass::Unreadable);
    let reading = Repo::<Reading>::unscoped().limit(None).one_on(lease).await;
    let reading = reading.expect("the lease goes on").expect("the one there");
    assert_eq!(reading.id, 1);
    refused.to_string()
}

#[tokio::test]
async fn a_column_its_field_does_not_read_is_refused_by_name_and_never_by_value() {
    let database = empty().await;
    execute(
        &database,
        "CREATE EXTENSION citext;
         CREATE SCHEMA billing;
         CREATE TYPE billing.state AS ENUM ('draft', 'Sent; paid');
         CREATE TYPE other_state AS ENUM ('draft', 'Sent; paid');
         CREATE TABLE reading (
             id bigint PRIMARY KEY, title text, votes integer, seen_at timestamptz, amt numeric,
             email citext, country char(3), grade smallint, weight double precision, net inet,
             total numeric, opens time, born date,
             tags text[], scores bigint[], labels varchar(20)[],
             address text, emails text[], state text, preferences jsonb,
             stage text, phase other_state, stages text[]
         );
         INSERT INTO reading VALUES
             (1, NULL, 71077, 'infinity', 71077, 'Zoe71077@Example.com', 'FR', 300,
              'NaN', '10.71.0.0/16', 71077000000000000000000000000,
              '24:00', 'infinity', '[0:1]={a,b}', '{71077,NULL}', '{a}', '71077',
              '{zoe@example.com,71077}', '71077', '{\"theme\":71077}',
              '71077', 'draft', '{71077}')",
    )
    .await;
    let logs = LogCapture::install();
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    assert_eq!(
        [
            refused::<Titled>(lease).await,
            refused::<Voted>(lease).await,
            refused::<Seen>(lease).await,
            refused::<Priced>(lease).await,
            refused::<Mailed>(lease).await,
            refused::<Located>(lease).await,
            refused::<Graded>(lease).await,
            refused::<Weighed>(lease).await,
            refused::<Routed>(lease).await,
            refused::<Billed>(lease).await,
            refused::<Opened>(lease).await,
            refused::<Born>(lease).await,
            refused::<Tagged>(lease).await,
            refused::<Scored>(lease).await,
            refused::<Labelled>(lease).await,
            refused::<Reached>(lease).await,
            refused::<Copied>(lease).await,
            refused::<Moderated>(lease).await,
            refused::<Preferring>(lease).await,
            refused::<Staged>(lease).await,
            refused::<Phased>(lease).await,
            refused::<Listed>(lease).await,
            refused::<Unmade>(lease).await,
            refused::<Strayed>(lease).await,
        ],
        [
            "`Titled.title` reads text, and its column holds null",
            "`Voted.votes` reads bigint, and its column holds int4",
            "`Seen.seen_at` reads timestamptz, and its column holds an instant outside the years 0 to 9999 in UTC",
            "`Priced.price` reads bigint, and its column holds numeric",
            "`Mailed.email` reads text, and its column holds citext",
            "`Located.country` reads text, and its column holds char",
            "`Graded.grade` reads smallint, and its column holds one that is no `i8`",
            "`Weighed.weight` reads double precision, and its column holds a NaN",
            "`Routed.net` reads inet, and its column holds an address with a mask",
            "`Billed.total` reads numeric, and its column holds a number past 28 digits, or none at all",
            "`Opened.opens` reads time, and its column holds a time past the end of a day",
            "`Born.born` reads date, and its column holds a date outside the years 0 to 9999",
            "`Tagged.tags` reads text[], and its column holds an array that is no list: it holds a null, or has other dimensions",
            "`Scored.scores` reads bigint[], and its column holds an array that is no list: it holds a null, or has other dimensions",
            "`Labelled.labels` reads text[], and its column holds varchar[]",
            "`Reached.address` reads text, and its column holds one that is no `Email`",
            "`Copied.emails` reads text[], and its column holds one that is no `Email`",
            "`Moderated.state` reads text, and its column holds one that is no `Kind`",
            "`Preferring.preferences` reads jsonb, and its column holds one that is no `Preferences`: `theme`: invalid type: an integer, expected a string",
            r#"`Staged.stage` reads "billing"."state", and its column holds another type"#,
            r#"`Phased.phase` reads "billing"."state", and its column holds another type"#,
            r#"`Listed.stages` reads "billing"."state"[], and its column holds another type"#,
            r#"`Unmade.state` reads "billing"."absent", and its column holds another type"#,
            r#"`Strayed.state` reads "nowhere"."state", and its column holds another type"#,
        ]
    );
    let lines = logs.find(ORM, "statement");
    let met = lines.iter().filter(|line| line.field("error").is_some());
    assert_eq!(
        met.count(),
        18,
        "all but what the row's reader refuses: {lines:#?}"
    );
    assert!(!logs.quotes("71077"), "{:#?}", logs.events());

    // Chosen without the others, it is named as they are.
    let votes = Repo::unscoped().select((Voted::id, Voted::votes)).all();
    let votes = votes.run(&pool).await.expect_err("another type");
    let said = "`Voted.votes` reads bigint, and its column holds int4";
    assert!(printed(&votes).contains(said), "{votes:?}");
    let stage = Repo::unscoped().select((Staged::id, Staged::stage)).all();
    let stage = stage.run(&pool).await.expect_err("another type");
    let said = "`Staged.stage` reads \"billing\".\"state\", and its column holds another type";
    assert!(printed(&stage).contains(said), "{stage:?}");

    // Neither a row nor the comparison is needed to refuse it.
    let none = Repo::unscoped().filter(Staged::stage.eq(State::Draft));
    let none = none.limit(0).all_on(lease).await;
    let none = none.map(drop).expect_err("a text is no `State`");
    assert_eq!(
        (none.class(), none.code()),
        (ErrorClass::Unreadable, Some("42804"))
    );
}

#[entity]
struct Post {
    id: i64,
    deleted_at: Option<Timestamp>,
}

#[tokio::test]
async fn a_deleted_row_is_never_read() {
    let database = empty().await;
    execute(
        &database,
        "CREATE TABLE post (id bigint PRIMARY KEY, deleted_at timestamptz);
         INSERT INTO post VALUES (1, now()), (2, NULL)",
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let posts = Repo::<Post>::unscoped()
        .limit(None)
        .all_on(&mut lease)
        .await;
    let posts = posts.expect("it reads");
    let posts = posts.iter().map(|post| (post.id, post.deleted_at));
    assert_eq!(posts.collect::<Vec<_>>(), [(2, None)]);
    execute(&database, "UPDATE post SET deleted_at = now()").await;
    let post = Repo::<Post>::unscoped()
        .limit(None)
        .one_on(&mut lease)
        .await;
    assert!(post.expect("it reads").is_none());
}

/// The database lists `packed` last.
#[column_enum(type = "item_state")]
enum ItemState {
    New,
    Packed,
    Sent,
}

#[expect(dead_code, reason = "its rows are told apart by their id")]
#[entity]
struct Item {
    id: i64,
    code: Uuid,
    name: String,
    nick: Option<String>,
    token: Secret<String>,
    small: i16,
    medium: i32,
    paid: bool,
    at: Timestamp,
    weight: f64,
    ip: IpAddr,
    price: Decimal,
    day: Date,
    hour: Time,
    local: LocalDateTime,
    labels: Vec<String>,
    state: ItemState,
    #[column(generated)]
    total: i64,
}

/// Three items, `1` and `2` with a nick and `3` with none.
async fn items() -> nest_rs_testing::EphemeralDatabase {
    let database = empty().await;
    execute(
        &database,
        "CREATE TYPE item_state AS ENUM ('sent', 'new', 'packed');
         CREATE TABLE item (
             id bigint PRIMARY KEY, code uuid NOT NULL, name text NOT NULL, nick text,
             token text NOT NULL, small smallint NOT NULL, medium integer NOT NULL,
             paid boolean NOT NULL, at timestamptz NOT NULL,
             weight double precision NOT NULL, ip inet NOT NULL, price numeric NOT NULL,
             day date NOT NULL, hour time NOT NULL, local timestamp NOT NULL,
             labels text[] NOT NULL, state item_state NOT NULL,
             total bigint NOT NULL GENERATED ALWAYS AS (id * medium) STORED
         );
         INSERT INTO item VALUES
             (1, '00000000-0000-0000-0000-000000000001', '100%', 'Ann', 'a', 1, 10, true,
              '2026-01-01T00:00:00Z', 0, '10.0.0.9', 1.50,
              '2026-01-01', '09:00', '2026-01-01T09:00', '{rust,sql}', 'packed'),
             (2, '00000000-0000-0000-0000-000000000002', '100 euros', 'ann', 'b', 2, 20, false,
              '2026-01-02T00:00:00.000001Z', -1.5, '10.0.0.10', 1.5,
              '2026-02-01', '10:00', '2026-02-01T10:00', '{sql}', 'sent'),
             (3, '00000000-0000-0000-0000-000000000003', 'Straße', NULL, 'c', 3, 0, false,
              '1969-12-31T23:59:59Z', 'Infinity', '::1', 10,
              '2026-03-01', '11:00', '2026-03-01T11:00', '{}', 'new')",
    )
    .await;
    database
}

#[tokio::test]
async fn a_condition_keeps_the_rows_that_meet_it() {
    let database = items().await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let second: Timestamp = read("2026-01-02T00:00:00.000001Z");
    let new_year = read::<Date>("2026-01-01").in_zone("Europe/Paris");
    let new_year = new_year.expect("a zone").instants();
    let secret = || Secret::from("b");
    let of = Uuid::from_u128;
    let none: [i64; 0] = [];
    let conditions: Vec<(Condition<Item>, &[i64])> = vec![
        (Item::code.eq(of(2)), &[2]),
        (Item::code.is_in([of(2), of(3)]), &[2, 3]),
        (Item::name.eq("100%"), &[1]),
        (Item::name.is_in(["100%", "Straße"]), &[1, 3]),
        (Item::token.eq(secret()), &[2]),
        (Item::token.is_in([secret()]), &[2]),
        (Item::small.eq(2), &[2]),
        (Item::small.is_in([2, 3]), &[2, 3]),
        (Item::medium.eq(20), &[2]),
        (Item::medium.is_in([0, 20]), &[2, 3]),
        (Item::id.eq(2), &[2]),
        (Item::id.is_in([1, 2]), &[1, 2]),
        (Item::paid.eq(true), &[1]),
        (Item::paid.is_in([true]), &[1]),
        (Item::at.eq(second), &[2]),
        (Item::at.is_in([second]), &[2]),
        (Item::at.within(..second), &[1, 3]),
        (Item::at.within(new_year), &[1]),
        (
            Item::at
                .date_in("Europe/Paris")
                .eq(read::<Date>("1970-01-01")),
            &[3],
        ),
        (Item::weight.eq(-0.0), &[1]),
        (Item::weight.gt(1e300), &[3]),
        (Item::ip.lt(read::<IpAddr>("10.0.0.10")), &[1]),
        (Item::price.eq(read::<Decimal>("1.5")), &[1, 2]),
        (Item::price.gt(Decimal::from(2)), &[3]),
        (
            Item::day.within(read::<Date>("2026-01-02")..read("2026-03-01")),
            &[2],
        ),
        (Item::hour.lt(read::<Time>("10:00:00")), &[1]),
        (
            Item::local.eq(read::<LocalDateTime>("2026-03-01T11:00:00")),
            &[3],
        ),
        (Item::labels.contains("rust"), &[1]),
        (Item::labels.contains_all(["sql", "rust"]), &[1]),
        (Item::labels.overlaps(["sql", "go"]), &[1, 2]),
        (Item::labels.len().eq(0), &[3]),
        (Item::labels.eq(Vec::<String>::new()), &[3]),
        (
            Item::state.is_in([ItemState::New, ItemState::Sent]),
            &[2, 3],
        ),
        (Item::id.is_in(none), &[]),
        (Item::nick.not_in(Vec::<String>::new()), &[1, 2, 3]),
        (Item::id.not_in([1]), &[2, 3]),
        (Item::name.contains("0%"), &[1]),
        (Item::name.like("100%"), &[1, 2]),
        (Item::nick.ignore_case().eq("ANN"), &[1, 2]),
        (Item::nick.ignore_case().is_in(["ANN"]), &[1, 2]),
        (Item::nick.ne("Ann"), &[2]),
        (Item::nick.is_distinct_from("Ann"), &[2, 3]),
        (Item::nick.is_distinct_from(Item::nick), &[]),
        (Item::nick.is_null(), &[3]),
        (Item::total.gt(Item::id), &[1, 2]),
        (Item::small.within(2..=3) & !Item::paid.eq(true), &[2, 3]),
    ];
    for (place, (condition, ids)) in conditions.into_iter().enumerate() {
        let items = Repo::unscoped().filter(condition).all_on(&mut lease).await;
        let mut kept: Vec<i64> = items
            .expect("it reads")
            .iter()
            .map(|item| item.id)
            .collect();
        kept.sort_unstable();
        assert_eq!(kept, ids, "condition {place}");
    }
}

#[tokio::test]
async fn a_value_of_another_type_is_another_statement() {
    let database = items().await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let (few, many) = (10_i32, 10_i64);
    let conditions: [Condition<Item>; 4] = [
        condition!("{Item::id} * {few} = 20"),
        condition!("{Item::id} * {many} = 20"),
        expression!("length({Item::name})" as i32).eq(9),
        expression!("length({Item::name})" as i64).eq(9),
    ];
    for (place, condition) in conditions.into_iter().enumerate() {
        let items = Repo::unscoped().filter(condition).all_on(&mut lease).await;
        let items = items.expect("it reads");
        let kept: Vec<i64> = items.iter().map(|item| item.id).collect();
        assert_eq!(kept, [2], "condition {place}");
    }
}

#[expect(dead_code, reason = "a row is told by its pin")]
#[entity]
struct PostTag {
    #[column(key)]
    post_id: i64,
    #[column(key)]
    tag: String,
    pinned: bool,
}

#[tokio::test]
async fn a_row_is_found_by_every_column_of_its_key() {
    let database = empty().await;
    execute(
        &database,
        "CREATE TABLE post_tag (
             post_id bigint, tag text, pinned boolean NOT NULL, PRIMARY KEY (post_id, tag)
         );
         INSERT INTO post_tag VALUES (1, 'rust', false), (1, 'sql', true), (2, 'sql', false)",
    )
    .await;
    let logs = LogCapture::install();
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let tags = || Repo::<PostTag>::unscoped().limit(None);
    let found = tags().find_on((1, "sql".into()), &mut lease).await;
    assert!(found.expect("it reads").expect("the one there").pinned);
    let line = logs.expect_one(ORM, "statement");
    let text = unqualified(&line.field("text").expect("its text"));
    assert!(
        text.ends_with(
            r#" WHERE (t1."post_id" = $1::int8 AND t1."tag" = $2::text) LIMIT $3::int8"#
        ),
        "{text}"
    );
    let filtered = tags().filter(PostTag::pinned.eq(false));
    let found = filtered.find_on((1, "sql".into()), &mut lease).await;
    assert!(found.expect("it reads").is_none());
}

#[tokio::test]
async fn an_order_answers_its_nulls_where_it_says_and_its_ties_by_the_key() {
    let database = items().await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let items = || Repo::<Item>::unscoped().limit(None);
    // Two rows hold one nick, whatever its case.
    let nick = || Item::nick.ignore_case();
    let selects: Vec<(RepoSelect<Item>, [i64; 3])> = vec![
        (items().order_by(nick().asc().nulls_first()), [3, 1, 2]),
        (items().order_by(nick().desc().nulls_last()), [2, 1, 3]),
        (items().order_by(Item::paid.asc()), [2, 3, 1]),
        (items().order_by(Item::paid.desc()), [1, 3, 2]),
        (items().order_by(Item::small.in_order_of([3, 2])), [3, 2, 1]),
        (
            items().order_by(Item::state.in_order_of([
                ItemState::New,
                ItemState::Packed,
                ItemState::Sent,
            ])),
            [3, 1, 2],
        ),
        (items().order_by(nick().in_order_of(["ANN"])), [1, 2, 3]),
        (items().order_by(Item::nick.in_order_of(["ann"])), [2, 1, 3]),
    ];
    for (place, (select, ids)) in selects.into_iter().enumerate() {
        let items = select.all_on(&mut lease).await.expect("it reads");
        let answered: Vec<i64> = items.iter().map(|item| item.id).collect();
        assert_eq!(answered, ids, "select {place}");
    }
}

#[tokio::test]
async fn a_literal_is_read_by_the_server_and_reveals_no_deleted_row() {
    let database = items().await;
    execute(
        &database,
        "CREATE TABLE post (id bigint PRIMARY KEY, deleted_at timestamptz);
         INSERT INTO post VALUES (1, now()), (2, NULL), (3, NULL)",
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    let ids = vec![1_i64, 3];
    let filters: Vec<(Condition<Post>, &[i64])> = vec![
        (condition!("true OR true"), &[2, 3]),
        (condition!("{Post::id} = ANY({ids})"), &[3]),
    ];
    for (filter, live) in filters {
        let posts = Repo::unscoped().filter(filter).order_by(Post::id.asc());
        let posts = posts.all_on(&mut lease).await.expect("it reads");
        assert_eq!(posts.iter().map(|post| post.id).collect::<Vec<_>>(), live);
    }
    let rank = expression!("rank() OVER (PARTITION BY {Item::paid} ORDER BY {Item::id})" as i64);
    let items = Repo::<Item>::unscoped()
        .order_by(rank.desc())
        .all_on(&mut lease)
        .await;
    let items = items.expect("it reads");
    // `3` is the second of the unpaid; the key closes the tie of the other two.
    assert_eq!(
        items.iter().map(|item| item.id).collect::<Vec<_>>(),
        [3, 2, 1]
    );
}
