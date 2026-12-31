//! What an entity says of its table that the database does not hold so: one line each, and
//! whether the app starts all the same.

use nest_rs_database::__private::{
    BelongsTo, BelongsToMany, ColumnShape, ColumnSize, Decimal, Difference, Entity, EntityInfo,
    ForeignKeyShape, HasMany, HasOne, TableShape, Timestamp, differences,
};
use nest_rs_orm_macros::{column_enum, column_group, entity};
use uuid::Uuid;

#[column_enum(type = "post_status")]
enum Status {
    Draft,
    Published,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct User {
    id: Uuid,
}

#[column_group]
struct Address {
    city: String,
    floor: Option<i32>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(unique(org_id, slug), index(org_id, title))]
struct Post {
    id: Uuid,
    #[column(tenant)]
    org_id: Uuid,
    title: String,
    slug: String,
    status: Status,
    lang: Option<String>,
    #[column(default = "calm")]
    tone: Option<String>,
    votes: i32,
    #[column(generated)]
    words: i32,
    author_id: Uuid,
    #[relation(on_delete = cascade)]
    author: BelongsTo<User>,
    sent_from: Address,
    deleted_at: Option<Timestamp>,
}

/// Its `id` and its `rank` are the database's to give.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Part {
    id: i64,
    #[column(default)]
    rank: i32,
    #[column(default = 0)]
    votes: i32,
    #[column(granted)]
    org_id: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Seat {
    #[column(key)]
    number: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "billing.invoice")]
struct Invoice {
    id: Uuid,
}

/// It knows nothing of a row that is deleted.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Badge {
    id: Uuid,
    #[column(unique)]
    code: String,
    #[column(index)]
    rank: i32,
}

/// It reads the rows of [`Post`], and leaves out what says that one is deleted, and whose it is.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "post")]
struct Card {
    id: Uuid,
    title: String,
}

/// It writes the rows of [`Post`] too, and says otherwise what becomes of one whose author goes.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "post")]
struct Draft {
    id: Uuid,
    #[column(tenant)]
    org_id: Uuid,
    author_id: Uuid,
    author: BelongsTo<User>,
    deleted_at: Option<Timestamp>,
}

/// What says a size, what says none, and what the database computes.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Product {
    id: Uuid,
    #[column(length = 200)]
    name: String,
    notes: Option<String>,
    #[column(precision = 12, scale = 4)]
    price: Decimal,
    rate: Option<Decimal>,
    #[column(generated = virtual)]
    total: Decimal,
    made_in: Place,
}

#[column_group]
struct Place {
    #[column(length = 2)]
    country: String,
    city: String,
}

/// Each line met by `entities` where `tables` stand, and whether it refuses the boot.
fn met(entities: &[&'static EntityInfo], tables: &[Option<TableShape>]) -> Vec<(String, bool)> {
    let met = differences(entities, "public", tables);
    let said = met.iter().map(|met| (met.to_string(), met.refuses()));
    said.collect()
}

fn column<'t>(table: &'t mut TableShape, name: &str) -> &'t mut ColumnShape {
    let mut columns = table.columns.iter_mut();
    columns
        .find(|column| column.name == name)
        .expect("a column of the entity")
}

/// A column the entity does not know, which may be null and which nothing fills.
fn unknown(name: &str) -> ColumnShape {
    ColumnShape {
        name: name.into(),
        sql: vec!["text".into()],
        size: None,
        labels: Vec::new(),
        nullable: true,
        required: false,
        generated: false,
        stored: true,
        filled: false,
        defaulted: false,
        readable: true,
    }
}

#[test]
fn a_table_differs_from_its_entity_by_one_line_for_each_thing_it_does_not_hold() {
    type Case = (fn(&mut TableShape), &'static [(&'static str, bool)]);
    let cases: [Case; 32] = [
        (|_| {}, &[]),
        (
            |post| post.view = true,
            &[(
                r#"Post: "post" is a view or a foreign table, and an entity reads a table"#,
                true,
            )],
        ),
        (
            |post| {
                post.columns
                    .retain(|column| column.name != "sent_from_city")
            },
            &[(r#"Post.sent_from.city: no column "sent_from_city""#, true)],
        ),
        (
            |post| column(post, "votes").sql = vec!["bigint".into()],
            &[(
                "Post.votes: the column is bigint, and the field reads integer",
                true,
            )],
        ),
        (
            // Whoever may create a type names it.
            |post| column(post, "votes").sql = vec!["app.a\n  b\u{1b}[2K".into()],
            &[(
                r"Post.votes: the column is app.a\n  b\u{1b}[2K, and the field reads integer",
                true,
            )],
        ),
        (
            |post| column(post, "title").sql = vec!["varchar".into(), "text".into()],
            &[],
        ),
        (
            |post| column(post, "title").nullable = true,
            &[(
                "Post.title: the column may be null, and the field is no Option",
                true,
            )],
        ),
        (
            // Its old rows may hold one, and no field that is an Option minds.
            |post| column(post, "deleted_at").required = true,
            &[(
                "Post.deleted_at: the column takes no null, and the field is an Option: a `None` is refused",
                false,
            )],
        ),
        (
            |post| column(post, "votes").generated = true,
            &[(
                "Post.votes: the column is generated, and the field does not say so",
                true,
            )],
        ),
        (
            |post| {
                let words = column(post, "words");
                (words.generated, words.stored) = (true, false);
            },
            &[(
                "Post.words: the column is computed as it is read, which may fail, and the field \
                 does not say so: write `#[column(generated = virtual)]`",
                true,
            )],
        ),
        (
            |post| column(post, "words").filled = false,
            &[(
                "Post.words: the column has no default, and an insert leaves it to the database",
                true,
            )],
        ),
        (
            // What fills a new row stands over a default, and one no `None` can reach is no loss.
            |post| {
                post.columns
                    .iter_mut()
                    .for_each(|column| column.defaulted = true)
            },
            &[
                (
                    "Post.lang: the column has a default, and a `None` writes a null over it: mark the field `#[column(default)]` to leave it to the table",
                    false,
                ),
                (
                    "Post.sent_from.floor: the column has a default, and a `None` writes a null over it: drop it, or say it on the group, `#[column(default = ...)]`",
                    false,
                ),
            ],
        ),
        (
            |post| column(post, "status").labels = vec!["draft".into(), "archived".into()],
            &[
                (
                    r#"Post.status: "post_status" has no label "published""#,
                    true,
                ),
                (
                    r#"Post.status: "post_status" has a label no variant reads, "archived""#,
                    false,
                ),
            ],
        ),
        (
            |post| {
                post.columns
                    .iter_mut()
                    .for_each(|column| column.readable = false)
            },
            &[(
                r#"Post: this role may not read "post": grant it SELECT, and USAGE on its schema"#,
                true,
            )],
        ),
        (
            |post| column(post, "slug").readable = false,
            &[(
                r#"Post.slug: this role may not read "slug": grant it SELECT, and USAGE on the schema of its type"#,
                true,
            )],
        ),
        (
            |post| post.denied = vec!["UPDATE".into(), "DELETE".into()],
            &[(r#"Post: this role may not UPDATE, DELETE in "post""#, false)],
        ),
        (|post| post.columns.push(unknown("note")), &[]),
        (
            |post| {
                post.columns.push(ColumnShape {
                    required: true,
                    filled: true,
                    ..unknown("seq")
                })
            },
            &[],
        ),
        (
            |post| {
                post.columns.push(ColumnShape {
                    required: true,
                    ..unknown("legacy")
                })
            },
            &[(
                r#"Post: no field is "legacy", which takes no null and which nothing fills: an insert is refused"#,
                false,
            )],
        ),
        (
            |post| post.indexes.remove(0).columns.clear(),
            &[("Post.id: no unique index on (id)", true)],
        ),
        (
            // As a table in partitions holds its key, beside what it is divided by.
            |post| post.indexes[0].columns.push(Some("org_id".into())),
            &[("Post.id: no unique index on (id)", true)],
        ),
        (
            |post| post.indexes[1].live = None,
            &[(
                "Post: no unique index on (org_id, slug) where deleted_at is null",
                true,
            )],
        ),
        (|post| post.indexes[1].columns.reverse(), &[]),
        (
            |post| post.indexes[1].columns.push(Some("title".into())),
            &[(
                "Post: no unique index on (org_id, slug) where deleted_at is null",
                true,
            )],
        ),
        (
            |post| post.indexes[2].columns.reverse(),
            &[("Post: no index on (org_id, title)", false)],
        ),
        (|post| post.indexes[3].columns.push(None), &[]),
        (|post| post.indexes[2].live = Some("deleted_at".into()), &[]),
        (
            // A deletion looks through it for the deleted rows too, and so does its foreign key.
            |post| post.indexes[3].live = Some("deleted_at".into()),
            &[(
                "Post.author_id: the index on (author_id) leaves the deleted rows out",
                false,
            )],
        ),
        (
            |post| post.foreign_keys[0].on_delete = "restrict".into(),
            &[(
                "Post.author_id: the foreign key is on delete restrict, and the relation says cascade",
                false,
            )],
        ),
        (
            |post| {
                let mut other = post.foreign_keys[0].clone();
                other.on_delete = "restrict".into();
                post.foreign_keys.insert(0, other);
            },
            &[],
        ),
        (
            |post| post.foreign_keys[0].tables = vec!["public.member".into(), "member".into()],
            &[(
                r#"Post.author_id: no foreign key to "user" (id) on delete cascade"#,
                true,
            )],
        ),
        (
            |post| {
                post.foreign_keys[0]
                    .columns
                    .push(("org_id".into(), "org_id".into()))
            },
            &[],
        ),
    ];
    for (place, (change, lines)) in cases.into_iter().enumerate() {
        let mut post = TableShape::from(Post::info());
        change(&mut post);
        let lines: Vec<_> = lines
            .iter()
            .map(|(line, refuses)| ((*line).to_owned(), *refuses))
            .collect();
        assert_eq!(met(&[Post::info()], &[Some(post)]), lines, "case {place}");
    }
}

#[test]
fn a_column_that_rounds_what_its_field_takes_refuses_the_boot_and_any_other_size_is_said() {
    const LENGTH: fn(u32) -> Option<ColumnSize> = |most| Some(ColumnSize::Length(most));
    const DIGITS: fn(u32, i32) -> Option<ColumnSize> =
        |precision, scale| Some(ColumnSize::Digits { precision, scale });
    let silent = "what it is given past that would be rounded in silence";
    for (name, size, line, refuses) in [
        ("name", LENGTH(200), String::new(), false),
        (
            "name",
            LENGTH(255),
            "Product.name: the column is varchar(255), and the field says varchar(200)".into(),
            false,
        ),
        (
            "name",
            None,
            "Product.name: the column has no bound, and the field says varchar(200)".into(),
            false,
        ),
        (
            "notes",
            LENGTH(255),
            "Product.notes: the column is varchar(255), and the field does not say so: write \
             `#[column(length = 255)]`, or widen the column"
                .into(),
            false,
        ),
        (
            "made_in_country",
            LENGTH(3),
            "Product.made_in.country: the column is varchar(3), and the field says varchar(2)"
                .into(),
            false,
        ),
        (
            "price",
            DIGITS(10, 2),
            format!(
                "Product.price: the column is numeric(10,2), and the field says numeric(12,4): \
                 {silent}"
            ),
            true,
        ),
        (
            "price",
            DIGITS(16, 2),
            format!(
                "Product.price: the column is numeric(16,2), and the field says numeric(12,4): \
                 {silent}"
            ),
            true,
        ),
        (
            // It refuses a larger number, and rounds none.
            "price",
            DIGITS(10, 4),
            "Product.price: the column is numeric(10,4), and the field says numeric(12,4)".into(),
            false,
        ),
        (
            "price",
            DIGITS(16, 6),
            "Product.price: the column is numeric(16,6), and the field says numeric(12,4)".into(),
            false,
        ),
        (
            "price",
            None,
            "Product.price: the column has no bound, and the field says numeric(12,4)".into(),
            false,
        ),
        (
            "rate",
            DIGITS(10, 2),
            format!(
                "Product.rate: the column is numeric(10,2), and the field does not say so: \
                 {silent}. Write `#[column(precision = 10, scale = 2)]`, or widen the column"
            ),
            true,
        ),
        (
            "rate",
            DIGITS(3, -2),
            format!(
                "Product.rate: the column is numeric(3,-2), and the field does not say so: \
                 {silent}. Widen the column"
            ),
            true,
        ),
        (
            "rate",
            DIGITS(3, 5),
            format!(
                "Product.rate: the column is numeric(3,5), and the field does not say so: \
                 {silent}. Widen the column"
            ),
            true,
        ),
        (
            "total",
            DIGITS(10, 2),
            "Product.total: the column is numeric(10,2), and the field does not say so: write \
             `#[column(precision = 10, scale = 2)]`, or widen the column"
                .into(),
            false,
        ),
    ] {
        let mut product = TableShape::from(Product::info());
        column(&mut product, name).size = size;
        let lines = (!line.is_empty()).then_some((line, refuses));
        let met = met(&[Product::info()], &[Some(product)]);
        assert_eq!(met, Vec::from_iter(lines), "{name} {size:?}");
    }
    // A type that differs is told alone.
    let mut product = TableShape::from(Product::info());
    let name = column(&mut product, "name");
    (name.sql, name.size) = (vec!["numeric".into()], DIGITS(10, 2));
    let line = "Product.name: the column is numeric, and the field reads text";
    let met = met(&[Product::info()], &[Some(product)]);
    assert_eq!(met, [(line.to_owned(), true)]);
}

/// It fails no statement: it loses its index alone.
#[test]
fn a_column_stored_that_its_field_calls_virtual_is_told_and_passes() {
    let mut product = TableShape::from(Product::info());
    column(&mut product, "total").stored = true;
    let line = "Product.total: the table stores the column, and the field says it is computed as it \
                is read: write `#[column(generated)]`";
    let met = met(&[Product::info()], &[Some(product)]);
    assert_eq!(met, [(line.to_owned(), false)]);
}

#[test]
fn a_table_nowhere_is_said_with_the_schemas_it_was_looked_for_in() {
    let entities = [Post::info(), Invoice::info()];
    for (schemas, post) in [
        (
            "app, public",
            r#"Post: no table "post" in schema app, public"#,
        ),
        (
            "",
            r#"Post: no table "post" in any schema this role may use"#,
        ),
        ("a\nb", r#"Post: no table "post" in schema a\nb"#),
    ] {
        let met = differences(&entities, schemas, &[None, None]);
        assert!(met.iter().all(Difference::refuses));
        let said = met.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(said, [post, r#"Invoice: no table "billing"."invoice""#]);
    }
}

#[test]
fn a_column_an_insert_leaves_to_the_database_is_one_it_fills() {
    let table = |entity: &EntityInfo, filled| {
        let mut table = TableShape::from(entity);
        let columns = table.columns.iter_mut();
        columns.for_each(|column| column.filled = filled);
        [Some(table)]
    };
    let line = "the column has no default, and an insert leaves it to the database";
    let lines = [format!("Part.id: {line}"), format!("Part.rank: {line}")];
    let of_part = met(&[Part::info()], &table(Part::info(), false));
    assert_eq!(of_part, lines.map(|line| (line, true)));
    assert_eq!(met(&[Part::info()], &table(Part::info(), true)), []);
    let of_seat = met(&[Seat::info()], &table(Seat::info(), false));
    assert_eq!(of_seat, [], "the app gives a key it marks");
    let of_user = met(&[User::info()], &table(User::info(), false));
    assert_eq!(of_user, [], "a `Uuid` is minted");
}

#[test]
fn an_entity_leaving_out_what_says_a_row_is_deleted_or_whose_is_refused_beside_one_that_says_it() {
    let table = || Some(TableShape::from(Post::info()));
    let lines = [
        r#"Card: no field is "deleted_at": it reads the deleted rows too"#,
        r#"Card: no field marked `tenant` is "org_id": it reads the rows of every tenant"#,
    ];
    let of = |met: Vec<(String, bool)>| {
        let refuses = |line| met.iter().find(|(said, _)| said == line).map(|met| met.1);
        lines.map(refuses)
    };
    let beside = met(&[Card::info(), Post::info()], &[table(), table()]);
    assert_eq!(of(beside), [Some(true), Some(true)]);
    let alone = met(&[Card::info()], &[table()]);
    assert_eq!(of(alone), [Some(false), None]);
}

/// A delete reads the relations of the entities linked, and one of the two would decide for both.
#[test]
fn two_entities_of_a_table_say_one_thing_of_what_a_delete_does_to_it() {
    let table = || Some(TableShape::from(Post::info()));
    let said = |met: Vec<(String, bool)>| -> Vec<(String, bool)> {
        let of_a_delete = met
            .into_iter()
            .filter(|(line, _)| line.contains("on_delete"));
        of_a_delete.collect()
    };
    let line = |of, other, own, theirs| {
        let line = format!(
            "{of}.author_id: its relation says `on_delete = {own}`, and {other}'s, by the same \
             column of the same table, `{theirs}`"
        );
        (line, true)
    };
    let both = met(&[Draft::info(), Post::info()], &[table(), table()]);
    let expected = [
        line("Draft", "Post", "restrict", "cascade"),
        line("Post", "Draft", "cascade", "restrict"),
    ];
    assert_eq!(said(both), expected);
    assert_eq!(
        said(met(&[Post::info(), Post::info()], &[table(), table()])),
        []
    );
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Desk {
    id: Uuid,
    #[column(unique)]
    code: i64,
    #[column(unique)]
    label: i64,
    room: i64,
    deleted_at: Option<Timestamp>,
}

/// The table of `Desk`, whose rows are never deleted.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "desk")]
struct CodedDesk {
    id: Uuid,
    #[column(unique)]
    code: i64,
    room: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Lamp {
    id: Uuid,
    code: i64,
    #[relation(key = code, to = code)]
    desk: BelongsTo<CodedDesk>,
    room: i64,
    #[relation(key = room, to = room)]
    beside: BelongsTo<CodedDesk>,
    label: i64,
    #[relation(key = label, to = label)]
    labelled: BelongsTo<Desk>,
}

#[test]
fn a_relation_points_to_a_column_that_finds_one_row() {
    let held = TableShape::from(Lamp::info());
    let said = [
        (
            "Lamp.room: it points to \"desk\".\"room\", which is not unique: mark it so",
            true,
        ),
        (
            "Lamp.label: it points to \"desk\".\"label\", unique among live rows alone, and a \
             foreign key is held to every row: point to the key, or to an entity of that table \
             keyed by it",
            true,
        ),
    ];
    let said = said.map(|(line, refuses)| (line.to_owned(), refuses));
    assert_eq!(met(&[Lamp::info()], &[Some(held)]), said);
}

#[entity]
struct Shop {
    id: i64,
    #[column(unique)]
    code: i64,
    #[relation(key = code)]
    receipts: HasMany<Receipt>,
    #[relation(key = shop_code)]
    by_code: HasMany<Receipt>,
    #[relation(key = shop_code, to = code)]
    one: HasOne<Receipt>,
    #[relation(key = shop_code, to = code, order_by = Receipt::id.desc())]
    latest: HasOne<Receipt>,
    #[relation(key = other_id)]
    others: HasOne<Receipt>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Receipt {
    id: i64,
    code: i64,
    shop_code: i64,
    #[relation(key = shop_code, to = code)]
    shop: BelongsTo<Shop>,
    #[column(unique)]
    other_id: i64,
    #[relation(to = code)]
    other: BelongsTo<Desk>,
}

/// The way back alone gives the key its check, its index and what a delete does.
#[test]
fn what_points_to_an_entity_says_so_itself() {
    let held = TableShape::from(Shop::info());
    let said = [
        "Shop.receipts: no relation points to \"shop\".\"id\" by \"receipt\".\"code\": declare it in \
         `Receipt` with a `BelongsTo<Shop>`",
        "Shop.by_code: the relation of `Receipt` by \"receipt\".\"shop_code\" points to `code`: say \
         `to = code`",
        "Shop.one: \"receipt\".\"shop_code\" is not unique: mark it so, or say which row with \
         `order_by`",
        "Shop.others: no relation points to \"shop\".\"id\" by \"receipt\".\"other_id\": declare it \
         in `Receipt` with a `BelongsTo<Shop>`",
    ];
    let said = said.map(|line| (line.to_owned(), true));
    assert_eq!(met(&[Shop::info()], &[Some(held)]), said);
}

#[entity]
struct Track {
    id: i64,
    playlists: BelongsToMany<Playlist, Listing>,
    #[relation(key = (track_id, label_id))]
    labels: BelongsToMany<Playlist, Listing>,
    #[relation(key = (rank, playlist_id))]
    ranked: BelongsToMany<Playlist, Listing>,
    artists: BelongsToMany<Artist, Credit>,
    #[relation(filter = Credit::voice.eq(1))]
    leads: BelongsToMany<Artist, Credit>,
    #[relation(filter = Credit::voice.gt(1))]
    others: BelongsToMany<Artist, Credit>,
    // Said of the artist, and not of the link.
    #[relation(filter = Artist::voice.eq(1))]
    singers: BelongsToMany<Artist, Credit>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Playlist {
    id: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Listing {
    #[column(key)]
    track_id: i64,
    track: BelongsTo<Track>,
    #[column(key)]
    playlist_id: i64,
    playlist: BelongsTo<Playlist>,
    label_id: i64,
    label: BelongsTo<Artist>,
    rank: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Artist {
    id: i64,
    voice: i64,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(unique(track_id, artist_id, voice))]
struct Credit {
    id: i64,
    track_id: i64,
    track: BelongsTo<Track>,
    artist_id: i64,
    artist: BelongsTo<Artist>,
    voice: i64,
}

/// One row reached by two links would stand twice in a list, and be counted twice.
#[test]
fn a_link_points_to_either_row_and_links_a_pair_once() {
    let held = TableShape::from(Track::info());
    let several = |name: &str| {
        format!(
            "Track.{name}: several rows of `Credit` may link one pair: key it by `track_id` and `artist_id`, or \
             ask for the links themselves with a `HasMany<Credit>`"
        )
    };
    let said = [
        "Track.labels: no relation points to \"playlist\".\"id\" by \"listing\".\"label_id\": declare it in \
         `Listing` with a `BelongsTo<Playlist>`"
            .to_owned(),
        "Track.ranked: no relation points to \"track\".\"id\" by \"listing\".\"rank\": declare it in `Listing` \
         with a `BelongsTo<Track>`"
            .to_owned(),
        several("artists"),
        several("others"),
        several("singers"),
    ];
    let said = said.map(|line| (line, true));
    assert_eq!(met(&[Track::info()], &[Some(held)]), said);
}

#[entity]
struct Team {
    id: i64,
    #[relation(filter = Member::plays.exists())]
    members: HasMany<Member>,
    #[relation(filter = Member::team.has(Team::members.exists()))]
    latest: HasMany<Member>,
}

#[entity]
struct Member {
    id: i64,
    team_id: i64,
    team: BelongsTo<Team>,
    #[relation(order_by = Play::id.asc(), filter = Play::member.has(Member::team.has(Team::members.exists())))]
    plays: HasMany<Play>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Play {
    id: i64,
    member_id: i64,
    member: BelongsTo<Member>,
}

/// Asked, each would overflow the stack, which ends the process.
#[test]
fn relations_that_ask_for_one_another_without_end_are_refused_by_their_names() {
    let of = |entity: &'static EntityInfo| met(&[entity], &[Some(TableShape::from(entity))]);
    let line = |of: &str, ring: &str| {
        let line = format!(
            "{of}: what it asks never ends, {ring}: ask one of them of its rows' columns alone"
        );
        (line, true)
    };
    let ring = "Team.members asks Member.plays asks Team.members";
    assert_eq!(
        of(Team::info()),
        // The second leads there.
        [line("Team.members", ring), line("Team.latest", ring)]
    );
    let ring = "Member.plays asks Team.members asks Member.plays";
    assert_eq!(of(Member::info()), [line("Member.plays", ring)]);
}

/// A migration in two releases adds the key first, so it is said, and the app starts.
#[test]
fn a_foreign_key_no_relation_says_is_told_but_the_tenants() {
    let key = |columns: &[&str]| ForeignKeyShape {
        name: None,
        columns: columns
            .iter()
            .map(|&key| (key.into(), "id".into()))
            .collect(),
        tables: vec!["public.topic".into(), "topic".into()],
        on_delete: "cascade".into(),
    };
    let said = |entity: &'static EntityInfo, columns: &[&str]| {
        let mut table = TableShape::from(Post::info());
        table.foreign_keys.push(key(columns));
        let met = met(&[entity, Post::info()], &[Some(table.clone()), Some(table)]);
        let said = met
            .into_iter()
            .filter(|(line, _)| line.starts_with(entity.name) && line.contains("no relation says"));
        said.collect::<Vec<_>>()
    };
    let line = |place: &str, to: &str| {
        let line = format!(
            r#"{place}: no relation says the foreign key to "public"."topic" ({to}) on delete cascade: a key written there is held to no one's rules, declare it with a `BelongsTo`"#
        );
        vec![(line, false)]
    };
    assert_eq!(said(Card::info(), &["title"]), line("Card.title", "id"));
    assert_eq!(
        said(Card::info(), &["org_id", "title"]),
        line("Card.title", "id, id")
    );
    // The tenant's, one beside a key a relation says, and one that no field reads.
    for columns in [
        &["org_id"][..],
        &["author_id"],
        &["org_id", "author_id"],
        &["topic_id"],
    ] {
        for entity in [Card::info(), Draft::info()] {
            assert_eq!(said(entity, columns), [], "{columns:?}");
        }
    }
}

#[test]
fn an_index_over_the_live_rows_does_half_of_what_an_entity_that_reads_them_all_says() {
    let table = |change: fn(&mut TableShape)| {
        let mut table = TableShape::from(Badge::info());
        change(&mut table);
        let live = Some("deleted_at".to_owned());
        table
            .indexes
            .iter_mut()
            .for_each(|index| index.live = live.clone());
        met(&[Badge::info()], &[Some(table)])
    };
    let line = |line: &str, refuses| (line.to_owned(), refuses);
    let lines = [
        line("Badge.id: no unique index on (id)", true),
        line(
            "Badge.code: the unique index on (code) leaves the deleted rows out",
            false,
        ),
        line(
            "Badge.rank: the index on (rank) leaves the deleted rows out",
            false,
        ),
    ];
    assert_eq!(table(|_| {}), lines);
    let [key, _, rank] = lines;
    let lines = [
        key,
        line("Badge.code: no unique index on (code)", true),
        rank,
    ];
    assert_eq!(table(|table| table.indexes[1].unique = false), lines);
}
