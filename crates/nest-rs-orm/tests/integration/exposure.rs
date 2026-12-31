//! Covers `src/exposure.rs` and `nest-rs-orm-macros`' own: what of a row goes out, for whom, and in
//! the words of which schema.

use std::net::IpAddr;
use std::sync::Arc;

use async_graphql::SimpleObject;
use nest_rs_authz::__private::{JudgedRow, RowRules, install_ability};
use nest_rs_authz::{Delete, Manage, Read, Update};
use nest_rs_core::{Secret, output, wire_enum};
use nest_rs_database::__private::{
    BelongsTo, Date, Decimal, HasMany, HasOne, Json, LocalDateTime, Time, Timestamp, WireId, WireIp,
};
use nest_rs_database::Executor;
use nest_rs_orm::__private::{Expose, schemars};
use nest_rs_orm_macros::{column_enum, column_group, column_type, entity};
use serde::Deserialize;
use serde_json::{Value, json, to_value};
use uuid::Uuid;

use crate::blog::ability;

#[column_enum]
#[wire_enum(graphql)]
pub(crate) enum Mood {
    Glad,
    VerySad,
}

#[column_type(String)]
pub(crate) struct Email(String);

impl From<String> for Email {
    fn from(text: String) -> Self {
        Self(text)
    }
}

#[column_type(Uuid)]
pub(crate) struct BadgeId(Uuid);

/// Where one lives.
#[output]
#[column_group]
#[derive(SimpleObject)]
pub(crate) struct Address {
    street: String,
    city: Option<String>,
}

/// What one asked for.
#[output]
#[derive(Clone, Debug, Deserialize, SimpleObject)]
pub(crate) struct Preferences {
    theme: String,
}

/// One column of each type.
///
/// None is left out but the hidden ones.
#[entity]
#[expose(graphql)]
pub(crate) struct Sample {
    #[expose]
    id: Uuid,
    hidden: String,
    password: Secret<String>,
    /// Its other key.
    #[expose]
    #[column(name = "parent")]
    parent_id: Option<Uuid>,
    #[expose]
    r#type: String,
    #[expose(nullable)]
    text: String,
    /// What one says.
    #[expose(nullable)]
    said: String,
    #[expose]
    tiny: i8,
    #[expose]
    small: i16,
    #[expose]
    int: i32,
    #[expose]
    big: i64,
    #[expose]
    flag: bool,
    #[expose]
    real: f32,
    #[expose]
    double: f64,
    #[expose]
    decimal: Decimal,
    #[expose]
    instant: Timestamp,
    #[expose]
    day: Date,
    #[expose]
    hour: Time,
    #[expose]
    local: LocalDateTime,
    #[expose]
    ip: IpAddr,
    #[expose]
    mood: Mood,
    #[expose]
    email: Email,
    #[expose]
    badge: BadgeId,
    #[expose]
    badges: Vec<BadgeId>,
    #[expose]
    ids: Vec<Uuid>,
    #[expose]
    tags: Option<Vec<String>>,
    #[expose]
    home: Address,
    #[expose]
    away: Option<Address>,
    #[expose(nullable)]
    work: Address,
    #[expose]
    preferences: Json<Preferences>,
    #[expose]
    #[column(generated)]
    double_int: i64,
}

fn address(city: Option<&str>) -> Address {
    Address {
        street: "1, High St".into(),
        city: city.map(Into::into),
    }
}

const ID: Uuid = Uuid::from_u128(0x0192_0000_0000_7000_8000_0000_0000_01a1);

pub(crate) fn sample() -> Sample {
    Sample {
        id: ID,
        hidden: "hidden".into(),
        password: "s3cr3t".to_owned().into(),
        parent_id: None,
        r#type: "a".into(),
        text: "text".into(),
        said: "said".into(),
        tiny: 1,
        small: 2,
        int: 3,
        big: i64::MAX,
        flag: true,
        real: 1.5,
        double: 0.1,
        decimal: "12.50".parse().expect("a decimal"),
        instant: "2026-12-29T10:30:00.25+02:00".parse().expect("an instant"),
        day: "2026-12-29".parse().expect("a day"),
        hour: "10:30:00".parse().expect("a time"),
        local: "2026-12-29T10:30:00".parse().expect("a local one"),
        ip: "2001:db8::7".parse().expect("an address"),
        mood: Mood::VerySad,
        email: "ada@example.com".to_owned().into(),
        badge: ID.into(),
        badges: vec![ID.into()],
        ids: vec![ID],
        tags: None,
        home: address(None),
        away: Some(address(Some("Lyon"))),
        work: address(None),
        preferences: Json(Preferences {
            theme: "dark".into(),
        }),
        double_int: 6,
    }
}

/// What `body` answers where `rules` are its caller's.
pub(crate) async fn under<T>(rules: impl FnOnce(&mut RowRules<'_>), body: impl FnOnce() -> T) -> T {
    install_ability(Arc::new(ability(rules)), async { body() }).await
}

/// Every key of `row`, whatever stands under it.
fn keys(row: &Value) -> Vec<&str> {
    let row = row.as_object().expect("an object");
    row.keys().map(String::as_str).collect()
}

#[tokio::test]
async fn a_row_goes_out_with_its_exposed_fields_and_no_other() {
    let all = |rules: &mut RowRules<'_>| drop(rules.can(Read, Sample));
    // As text, whose keys keep the order they are declared in.
    let written = under(all, || {
        serde_json::to_string_pretty(&sample().expose()).expect("a row its caller reads")
    });
    assert_eq!(
        written.await,
        include_str!("exposure/sample.json").trim_end()
    );
    let schema = schemars::schema_for!(ExposedSample);
    let schema = serde_json::to_string_pretty(&schema).expect("a schema");
    assert_eq!(
        schema,
        include_str!("exposure/sample.schema.json").trim_end()
    );
}

#[tokio::test]
async fn what_a_grant_withholds_is_null_and_keeps_its_key() {
    let named = |rules: &mut RowRules<'_>| {
        drop(rules.can(Read, Post).fields(Post::votes));
    };
    let narrowed = under(named, || to_value(post().expose()).expect("a row"));
    let expected = json!({ "id": 1, "title": null, "summary": null, "votes": 3 });
    assert_eq!(narrowed.await, expected);
    let whole = under(
        |rules| drop(rules.can(Read, Post)),
        || to_value(post().expose()).expect("a row"),
    );
    let expected = json!({ "id": 1, "title": "Q3", "summary": "kept", "votes": 3 });
    assert_eq!(whole.await, expected);
}

/// The key is never withheld, `title` is under another name in the database, and `notes` goes
/// nowhere.
#[entity]
struct Post {
    #[expose]
    id: i64,
    #[expose(nullable)]
    #[column(name = "headline")]
    title: String,
    #[expose]
    summary: Option<String>,
    #[expose]
    #[column(name = "vote_count")]
    votes: i64,
    notes: String,
}

fn post() -> Post {
    Post {
        id: 1,
        title: "Q3".into(),
        summary: Some("kept".into()),
        votes: 3,
        notes: "internal".into(),
    }
}

/// Whatever found the row, what goes out is what its reader reads.
#[tokio::test]
async fn a_row_is_shown_by_the_grants_for_read_whatever_others_give() {
    let rules = |rules: &mut RowRules<'_>| {
        drop(rules.can(Read, Post).fields((Post::votes, Post::title)));
        drop(rules.can(Delete, Post));
    };
    let shown = under(rules, || to_value(post().expose()).expect("a row")).await;
    assert_eq!(shown["title"], "Q3");
    assert_eq!(shown["summary"], Value::Null);
    let refused = under(
        |rules| drop(rules.can(Delete, Post)),
        || {
            let row = post().expose();
            assert!(row.judged().withheld());
            to_value(row)
                .expect_err("no grant for it reads")
                .to_string()
        },
    );
    assert_eq!(refused.await, "a row the caller may not read");
}

#[tokio::test]
async fn a_list_and_an_option_go_out_as_their_rows_do() {
    under(
        |rules| drop(rules.can(Read, Post).when(Post::id.eq(1))),
        || {
            let two = vec![post(), post()].expose();
            assert_eq!(to_value(&two).expect("two rows")[1]["title"], "Q3");
            let one = Some(post()).expose();
            assert_eq!(to_value(&one).expect("a row")["title"], "Q3");
            assert!(None::<Post>.expose().is_none());
        },
    )
    .await;
}

/// Goes by its key to its writer and to what follows it, and by its code to its copies.
#[entity]
#[expose(graphql)]
pub(crate) struct Piece {
    #[expose]
    id: i64,
    #[expose]
    title: String,
    writer_id: Option<i64>,
    /// Who wrote it.
    #[expose(embed)]
    writer: BelongsTo<Writer>,
    code: String,
    #[expose(embed)]
    #[relation(key = code, to = code)]
    copies: HasMany<Copy>,
    #[expose(embed)]
    next: HasOne<Sequel>,
}

#[entity]
#[expose(graphql)]
pub(crate) struct Writer {
    #[expose]
    id: i64,
    #[expose(nullable)]
    name: String,
}

#[entity]
#[expose(graphql)]
pub(crate) struct Copy {
    #[expose]
    id: i64,
    code: String,
}

#[entity]
#[expose(graphql)]
pub(crate) struct Sequel {
    #[expose]
    id: i64,
    piece_id: i64,
}

pub(crate) type ReadPiece = (Piece, Option<Writer>, Vec<Copy>, Option<Sequel>);

pub(crate) fn piece() -> ReadPiece {
    let writer = Writer {
        id: 1,
        name: "ada".into(),
    };
    let copy = |id| Copy {
        id,
        code: "a".into(),
    };
    let piece = Piece {
        id: 7,
        title: "Q3".into(),
        writer_id: Some(1),
        code: "a".into(),
    };
    let next = Sequel { id: 8, piece_id: 7 };
    (piece, Some(writer), vec![copy(20), copy(21)], Some(next))
}

/// Each embedded row is judged by the rules of its own entity.
#[tokio::test]
async fn what_a_row_embeds_is_there_where_its_reader_reads_it() {
    let rules = |rules: &mut RowRules<'_>| {
        rules.can(Read, (Piece, Copy, Sequel));
        drop(rules.can(Read, Writer).fields(Writer::id));
        drop(rules.cannot(Read, Copy).when(Copy::id.eq(20)));
        drop(rules.cannot(Read, Sequel).when(Sequel::id.eq(8)));
    };
    let shown = under(rules, || to_value(piece().expose()).expect("a row")).await;
    let expected = json!({
        "id": 7,
        "title": "Q3",
        "writer": { "id": 1, "name": null },
        "copies": [{ "id": 21 }],
        "next": null,
    });
    assert_eq!(shown, expected);
}

/// The column it goes by, which nothing exposes, would be told by what it reaches.
#[tokio::test]
async fn what_a_row_embeds_is_absent_where_the_column_it_goes_by_is_withheld() {
    let of = |rules: &mut RowRules<'_>| rules.can(Read, (Writer, Copy, Sequel));
    let shown = |rules: fn(&mut RowRules<'_>)| async move {
        let read = under(
            |to| {
                of(to);
                rules(to);
            },
            || to_value(piece().expose()).expect("a row"),
        );
        let row = read.await;
        let copies = row["copies"].as_array().expect("a list").len();
        let is = |key: &str| !row[key].is_null();
        (is("writer"), copies, is("next"))
    };
    let title = shown(|rules| drop(rules.can(Read, Piece).fields(Piece::title)));
    // The key is never withheld.
    assert_eq!(title.await, (false, 0, true));
    let writer = shown(|rules| {
        let columns = (Piece::title, Piece::writer_id);
        drop(rules.can(Read, Piece).fields(columns));
    });
    assert_eq!(writer.await, (true, 0, true));
    let code = shown(|rules| {
        drop(rules.can(Read, Piece).fields((Piece::title, Piece::code)));
    });
    assert_eq!(code.await, (false, 2, true));
}

/// The row that embeds others is refused as any other is, and none of them is told beside.
#[tokio::test]
async fn a_row_out_of_reach_goes_out_with_nothing_it_embeds() {
    let rules = |rules: &mut RowRules<'_>| rules.can(Read, (Writer, Copy, Sequel));
    let refused = under(rules, || {
        let row = piece().expose();
        assert!(row.judged().withheld() && row.writer.is_none() && row.copies.is_empty());
        to_value(row).map_err(|refused| refused.to_string())
    });
    assert_eq!(
        refused.await,
        Err("a row the caller may not read".to_owned())
    );
}

/// The pool of a unit reaching no database.
struct NoPool;

impl Executor for NoPool {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Pool(self)
    }
}

impl nest_rs_database::HeldPool for NoPool {
    fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
        unreachable!("no test opens a block on it")
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
        None
    }
}

#[tokio::test]
async fn a_row_answers_the_one_it_was_judged_for_and_no_other() {
    use nest_rs_database::__private::with_job_executor;

    let reads = |rules: &mut RowRules<'_>| drop(rules.can(Read, Post));
    let said = |row: &ExposedPost| to_value(row).map_err(|refused| refused.to_string());
    let another = Err("a row judged for another caller".to_owned());

    let kept = under(reads, || post().expose()).await;
    assert_eq!(said(&kept), another);
    assert_eq!(under(reads, || said(&kept)).await, another);

    let of_a_job = with_job_executor(Arc::new(NoPool), async {
        let row = post().expose();
        assert_eq!(
            keys(&said(&row).expect("a job's own")),
            ["id", "summary", "title", "votes"]
        );
        let whole = to_value(piece().expose()).expect("a job's own");
        assert_eq!(whole["writer"]["name"], "ada");
        assert_eq!(whole["copies"].as_array().map(Vec::len), Some(2));
        row
    });
    let of_a_job = of_a_job.await;
    assert_eq!(under(reads, || said(&of_a_job)).await, another);

    let of_no_one = Err("a row no ability judged".to_owned());
    assert_eq!(said(&post().expose()), of_no_one);
}

/// A reply says why it is refused, and nothing of the row.
#[tokio::test]
async fn a_grant_leaving_out_what_no_reply_answers_null_is_refused_where_it_is_built() {
    let built = |rules: &dyn Fn(&mut RowRules<'_>)| {
        let mut builder = nest_rs_authz::AbilityBuilder::new();
        rules(&mut RowRules::of(&mut builder));
        builder
            .build()
            .map(drop)
            .map_err(|refused| refused.to_string())
    };
    let sentence = |action: &str| {
        Err(format!(
            "malformed authorization rule: the grant for `{action}` on `Post` withholds \
             `vote_count` in `.fields`, which a reply cannot answer null — declare the column \
             `#[expose(nullable)]` on `votes`, or name it in `.fields`"
        ))
    };
    let leaves = built(&|rules| drop(rules.can(Read, Post).fields(Post::title)));
    assert_eq!(leaves, sentence("Read"));
    let leaves = built(&|rules| drop(rules.can(Manage, Post).fields(Post::title)));
    assert_eq!(leaves, sentence("Manage"));
    // A write's columns are what it may set, never what a reply says.
    let writes = built(&|rules| drop(rules.can(Update, Post).fields(Post::title)));
    assert_eq!(writes, Ok(()));
    let named = built(&|rules| drop(rules.can(Read, Post).fields((Post::votes, Post::title))));
    assert_eq!(named, Ok(()));
}

/// What an app reads of a row it exposed is typed as its column is, but what is a text on every
/// edge.
#[tokio::test]
async fn an_exposed_row_is_read_by_its_fields() {
    let row = sample().expose();
    let id: Uuid = row.id.into();
    assert_eq!(id, ID);
    let ids: Vec<WireId> = row.ids;
    assert_eq!(ids, [WireId::from(ID)]);
    let ip: WireIp = row.ip;
    assert_eq!(ip.to_string(), "2001:db8::7");
    assert_eq!(row.big, i64::MAX);
    assert_eq!(row.home.street, "1, High St");
}

/// A line prints what its reader may read, and of a row out of reach nothing.
#[tokio::test]
async fn a_row_out_of_reach_prints_none_of_its_values() {
    let printed = async |rules: fn(&mut RowRules<'_>)| {
        under(rules, || format!("{:?}", post().expose())).await
    };
    let read = printed(|rules| drop(rules.can(Read, Post).fields((Post::votes, Post::title))));
    let some = "ExposedPost { id: 1, title: Some(\"Q3\"), summary: None, votes: 3, .. }";
    assert_eq!(read.await, some);
    assert_eq!(printed(|_| {}).await, "ExposedPost { .. }");
    let by_nobody = format!("{:?}", post().expose());
    assert_eq!(by_nobody, "ExposedPost { .. }");
}
