//! The statement an insert writes: what its struct gives, and what fills each other column.

use nest_rs_core::Secret;
use nest_rs_database::__private::{Column, Entity, Statement, Timestamp, Value};
use nest_rs_orm::__private::{Repo, RepoInsert};
use nest_rs_orm_macros::{column_enum, column_group, column_type, entity};
use uuid::Uuid;

#[column_enum(type = "post_status")]
enum Status {
    Draft,
    Published,
}

#[column_group]
struct Address {
    street: String,
    floor: Option<i32>,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "blog.post")]
struct Post {
    id: Uuid,
    title: String,
    #[column(granted)]
    org_id: Uuid,
    #[column(default = Status::Draft)]
    status: Status,
    #[column(default)]
    views: i64,
    #[column(name = "ref")]
    r#type: Option<i16>,
    billing: Option<Address>,
    token: Secret<String>,
    #[column(generated)]
    folded: Option<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
    deleted_at: Option<Timestamp>,
}

const COLUMNS: &str = "id title org_id status views ref billing_street billing_floor token folded \
                       created_at updated_at deleted_at";

/// The statement an insert sends.
trait Sent {
    fn sent(self) -> Statement;
}

impl<E: Entity> Sent for RepoInsert<E, ()> {
    fn sent(self) -> Statement {
        self.statement().expect("nobody's rules are read")
    }
}

fn new() -> NewPost {
    NewPost {
        title: "A".into(),
        r#type: None,
        billing: None,
        token: Secret::from("k3y".to_owned()),
    }
}

/// What `statement` gives the columns, in their order, its casts left out: `None` of one it leaves
/// to the database.
fn given(statement: &Statement) -> Vec<Option<Value>> {
    let text = statement.text();
    let named = text.strip_prefix(r#"INSERT INTO "blog"."post" AS t1 ("#);
    let (named, answered) = named
        .and_then(|past| past.split_once(") VALUES ("))
        .expect("an insert");
    let (_, answered) = answered.split_once(") RETURNING ").expect("its row");
    assert!(answered.starts_with(r#"t1."id", t1."title""#), "{answered}");
    let mut named = named.split(", ").peekable();
    let mut values = statement.values().iter().cloned();
    let one = |column: &str| {
        named.next_if(|named| named.trim_matches('"') == column)?;
        Some(values.next().expect("a value"))
    };
    let given = COLUMNS.split(' ').map(one).collect();
    assert_eq!(named.next(), None);
    given
}

#[test]
fn a_column_nothing_says_is_filled_and_the_last_word_said_of_one_stands() {
    let filled = Repo::unscoped().insert(new()).sent();
    let [id, title, org_id, status, views, rest @ ..] = &given(&filled)[..] else {
        panic!("thirteen columns");
    };
    let Some(Value::Uuid(id)) = id else {
        panic!("a key: {id:?}");
    };
    assert_eq!(id.get_version_num(), 7);
    assert!(
        filled
            .text()
            .contains(r#"$4::pg_catalog.text::"post_status""#)
    );
    assert_eq!(views, &None, "the database's to give");
    assert!(matches!(org_id, Some(Value::Refused(_, why)) if why.contains("say it with `.set`")));
    assert!(matches!(title, Some(Value::Text(title)) if title == "A"));
    assert!(matches!(status, Some(Value::Label(_, "draft"))));
    let [
        kind,
        street,
        floor,
        token,
        folded,
        created,
        updated,
        deleted,
    ] = rest
    else {
        panic!("eight more");
    };
    for null in [kind, street, floor] {
        assert!(matches!(null, Some(Value::Null(_))), "{null:?}");
    }
    assert!(matches!(token, Some(Value::Text(token)) if token == "k3y"));
    assert_eq!((folded, deleted), (&None, &None));
    assert!(matches!(created, Some(Value::Timestamp(_))));
    assert_eq!(created, updated, "one instant");

    let (key, long_ago) = (Uuid::nil(), "2020-01-01T00:00:00Z".parse::<Timestamp>());
    let long_ago = long_ago.expect("an instant");
    let said = Repo::unscoped()
        .insert(new())
        .set(Post::id, key)
        .set(Post::org_id, key)
        .set(Post::status, Status::Published)
        .set(Post::title, "B")
        .set(Post::title, "C")
        .set_if_some(Post::title, None::<String>)
        .set_if_some(Post::views, Some(7))
        .set(Post::created_at, long_ago)
        .set(Post::deleted_at, long_ago)
        .set(Post::r#type, 3)
        .set(
            Post::billing,
            Address {
                street: "Rue Bleue".into(),
                floor: None,
            },
        )
        .sent();
    let said = given(&said);
    assert_eq!(said[0], Some(Value::Uuid(key)));
    assert_eq!(said[1], Some(Value::Text("C".into())));
    assert_eq!(said[2], Some(Value::Uuid(key)));
    assert!(matches!(said[3], Some(Value::Label(_, "published"))));
    assert_eq!(said[4], Some(Value::BigInt(7)));
    assert_eq!(said[5], Some(Value::SmallInt(3)));
    assert_eq!(said[6], Some(Value::Text("Rue Bleue".into())));
    assert_eq!(said[10], Some(Value::Timestamp(long_ago)));
    assert_ne!(said[11], said[10], "the row is written now");
    assert_eq!(said[12], Some(Value::Timestamp(long_ago)));
}

/// Several columns, and one value: a member said of it says the rest, the floor it lacks among them.
#[test]
fn a_group_is_said_whole_or_not_at_all() {
    let set = |insert: RepoInsert<Post, ()>| {
        let met = insert.or_update(Post::id).statement();
        let met = met.expect("nobody's rules are read");
        let set = |column| met.text().contains(&format!("\"{column}\" = excluded"));
        ["billing_street", "billing_floor"].map(set)
    };
    let left = || Repo::unscoped().insert(new());
    let whole = Address {
        street: "Rue Bleue".into(),
        floor: None,
    };
    let given = Repo::unscoped().insert(NewPost {
        billing: Some(whole.clone()),
        ..new()
    });
    assert_eq!(set(left()), [false; 2]);
    assert_eq!(set(given), [true; 2]);
    assert_eq!(set(left().set(Post::billing, whole)), [true; 2]);
    assert_eq!(
        set(left().set(Post::billing.street, "Rue Bleue")),
        [true; 2]
    );
}

#[entity]
struct Country {
    #[column(key)]
    code: String,
    /// No key, since another is marked.
    id: i64,
    /// A name of the macro's own.
    changes: i32,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Counter {
    id: i32,
    #[column(default)]
    votes: i32,
}

#[test]
fn a_key_is_the_insert_s_or_the_database_s_and_one_marked_is_the_app_s() {
    let country = NewCountry {
        code: "FR".into(),
        id: 33,
        changes: 2,
    };
    let written = Repo::unscoped().insert(country).sent();
    let row = [Value::Text("FR".into()), Value::BigInt(33), Value::Int(2)];
    assert_eq!(written.values(), row);
    let _: Column<Country, i64> = Country::id;

    let counted = Repo::unscoped().insert(NewCounter {}).sent();
    let alone = r#"INSERT INTO "counter" AS t1 DEFAULT VALUES RETURNING "#;
    assert!(counted.text().starts_with(alone), "{}", counted.text());
}

/// Under this name `#[column_type]` leaves to the app which one is an id.
type AnyId = Uuid;

#[column_type(AnyId)]
struct TicketId(Uuid);

impl TryFrom<AnyId> for TicketId {
    type Error = &'static str;

    fn try_from(id: AnyId) -> Result<Self, Self::Error> {
        match id.get_version_num() {
            4 => Ok(Self(id)),
            _ => Err("a ticket's id tells nothing of its order"),
        }
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Ticket {
    id: TicketId,
}

#[test]
fn a_key_whose_type_refuses_the_one_minted_is_not_left_to_the_database() {
    let ticket = Repo::unscoped().insert(NewTicket {}).sent();
    assert!(matches!(ticket.values(), [Value::Refused(_, why)] if why.contains("column(key)")));
    let id = TicketId::try_from(Uuid::from_u128(4 << 76)).expect("a v4");
    let given = Repo::unscoped().insert(NewTicket {}).set(Ticket::id, id);
    assert!(matches!(given.sent().values(), [Value::Uuid(_)]));
}

/// An entity a macro writes, whose tokens are of two places.
macro_rules! tally {
    ($name:ident, $votes:tt) => {
        #[expect(dead_code, reason = "its statement is read, never a row")]
        #[entity]
        struct $name {
            id: i64,
            #[column(default = $votes)]
            votes: i32,
        }
    };
}

const SEVEN: i32 = 7;
tally!(Tally, SEVEN);

#[test]
fn a_default_a_macro_is_handed_fills_its_column() {
    let tally = Repo::unscoped().insert(NewTally {}).sent();
    assert_eq!(tally.values(), [Value::Int(7)]);
}

#[test]
fn a_row_is_copied_into_a_new_one() {
    let row = Post {
        id: Uuid::nil(),
        title: "A".into(),
        org_id: Uuid::nil(),
        status: Status::Published,
        views: 7,
        r#type: Some(3),
        billing: None,
        token: Secret::from("k3y".to_owned()),
        folded: None,
        created_at: Timestamp::now(),
        updated_at: Timestamp::now(),
        deleted_at: None,
    };
    let copy = NewPost {
        title: "Copy".into(),
        ..row.into()
    };
    let copied = given(&Repo::unscoped().insert(copy).sent());
    assert_ne!(
        copied[0],
        Some(Value::Uuid(Uuid::nil())),
        "a key of its own"
    );
    assert_eq!(copied[1], Some(Value::Text("Copy".into())));
    assert!(matches!(copied[3], Some(Value::Label(_, "draft"))));
    assert_eq!(copied[5], Some(Value::SmallInt(3)));
}
