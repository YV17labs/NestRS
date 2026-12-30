//! Covers `src/repo_insert.rs`: the row an insert writes for its caller, and what is refused of it
//! before anything is sent.

use std::collections::HashMap;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Manage, Read, Update};
use nest_rs_core::{Secret, error_message};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{Condition, Decimal, Statement, Value};
use nest_rs_orm::__private::{Repo, RepoError, RepoInsert, unqualified};
use nest_rs_orm_macros::{column_enum, column_group, column_type, entity, expression};
use nest_rs_testing::LogCapture;

use crate::blog::{
    Author, Comment, Failed, For, GROUPS, Lot, NewComment, NewLot, NewPost, Post, PostStatus,
    ability, coded, forbidden,
};
use crate::unserved;

fn new() -> NewPost {
    NewPost {
        slug: "a".into(),
        title: "A".into(),
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Ticket {
    id: i64,
    title: String,
    #[column(default = 1)]
    priority: i32,
}

/// One whose org is 7, `rules` being those of its people.
fn of_seven(rules: impl FnOnce(&mut RowRules<'_>)) -> For {
    For::Caller(ability(rules))
}

/// An insert of a post, whose org and author are its caller's to be granted.
type Insert = RepoInsert<Post>;

async fn sent(of: For, insert: Insert) -> Result<Statement, Failed> {
    unserved(of, async { insert.statement() }).await
}

/// What `statement` gives the org, the author and the status of its row, in the words of the
/// database, or that it leaves one to it.
fn filled(statement: &Statement) -> Vec<String> {
    let (into, past) = statement
        .text()
        .split_once(" VALUES (")
        .or_else(|| statement.text().split_once(" SELECT "))
        .expect("a row");
    let (given, _) = past
        .split_once(" HAVING ")
        .or_else(|| past.split_once(") RETURNING "))
        .expect("its answer");
    let (_, named) = into.split_once('(').expect("its columns");
    let named = named.trim_end_matches(')').split(", ");
    let given: HashMap<&str, &str> = named.zip(given.split(", ")).collect();
    let given = |column: &str| given.get(column).copied().unwrap_or("left");
    let told = |column: &str| match given(column).strip_prefix('$') {
        Some(bound) => {
            let (at, _) = bound.split_once("::").expect("its type");
            let at: usize = at.parse().expect("a place");
            match &statement.values()[at - 1] {
                Value::BigInt(id) => id.to_string(),
                Value::Label(_, label) => (*label).to_owned(),
                Value::Null(_) => "null".to_owned(),
                other => format!("{other:?}"),
            }
        }
        None => given(column).to_owned(),
    };
    [r#""org_id""#, r#""author_id""#, r#""status""#]
        .map(told)
        .to_vec()
}

#[tokio::test]
async fn a_row_is_filled_by_its_callers_grants_then_by_what_it_is_given() {
    let author = |rules: &mut RowRules<'_>| {
        let mut org = rules.tenant(7);
        org.can(Create, Post)
            .when(Post::author_id.eq(3))
            .when(Post::status.eq(PostStatus::Published));
    };
    let written = sent(of_seven(author), Repo::insert(new())).await;
    let written = written.expect("a statement");
    // What a grant asks of a column marked neither `granted` nor `tenant` is judged, and the
    // table's own default, which nobody said is `published`, stands.
    assert_eq!(filled(&written), ["7", "3", "left"]);
    let written = unqualified(written.text());
    let judged = written.rsplit_once(r#"t1."deleted_at", "#);
    assert_eq!(
        judged.expect("what it leaves").1,
        concat!(
            r#"((t1."org_id" = $8::int8 AND t1."author_id" = $9::int8 "#,
            r#"AND t1."status" = $10::text)) IS TRUE"#
        )
    );
    // What its caller says is never overwritten: what no grant leaves is refused unsent.
    let given = Repo::insert(new()).set(Post::org_id, 8);
    let given = given.set(Post::author_id, None);
    let given = given.set(Post::status, PostStatus::Draft);
    let refused = sent(of_seven(author), given).await.map(drop);
    let Err(Failed::Repo(RepoError::Forbidden { columns, .. })) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(columns, ["org_id", "author_id", "status"]);
    // A default stands where no grant holds its column, and what one asks through a key leaves the
    // key held.
    let whole = sent(
        of_seven(|rules| {
            let mut org = rules.tenant(7);
            org.can(Create, Post)
                .when(Post::author.has(Author::banned.eq(false)))
                .when(Post::author_id.eq(3));
        }),
        Repo::insert(new()),
    );
    assert_eq!(
        filled(&whole.await.expect("a statement")),
        ["7", "3", "left"]
    );
    // Nor does one fill a key, nor a column with a default of its own.
    let ticket = |granted: Condition<Ticket>| {
        let caller = of_seven(|rules| drop(rules.can(Create, Ticket).when(granted)));
        let new = || Repo::<Ticket>::insert(NewTicket { title: "A".into() });
        unserved(caller, async move { new().statement() })
    };
    let sent = ticket(Ticket::id.eq(9)).await.expect("a statement");
    let named = sent.text().contains(r#" ("title", "priority") VALUES"#);
    assert!(named, "{}", sent.text());
    let refused = ticket(Ticket::priority.eq(2)).await.map(drop);
    assert!(
        matches!(refused, Err(Failed::Repo(RepoError::Forbidden { .. }))),
        "its default is 1: {refused:?}"
    );
}

#[tokio::test]
async fn a_column_no_one_value_is_granted_of_is_refused_by_name_unless_it_is_said() {
    let logs = LogCapture::install();
    let two = |rules: &mut RowRules<'_>| {
        let mut org = rules.tenant(7);
        for author in [3, 4] {
            org.can(Create, Post).when(Post::author_id.eq(author));
        }
    };
    let several = |rules: &mut RowRules<'_>| {
        let mut org = rules.tenant(7);
        org.can(Create, Post).when(Post::author_id.is_in([3, 4]));
    };
    let any = |rules: &mut RowRules<'_>| drop(rules.tenant(7).can(Create, Post));
    for (lines, rules) in [two as fn(&mut RowRules<'_>), several, any]
        .into_iter()
        .enumerate()
    {
        let refused = unserved(of_seven(rules), async {
            Repo::insert(new()).await.map(drop)
        });
        let refused = refused.await.expect_err("nobody decides whose it is");
        let Failed::Repo(RepoError::Forbidden { columns, .. }) = &refused else {
            panic!("a refusal: {refused:?}");
        };
        assert_eq!(columns, &["author_id"]);
        let said = "access denied — a column the caller's grants leave undecided";
        let said = logs.find(ORM, said);
        assert_eq!(said.len(), lines + 1);
        assert_eq!(said[lines].field("columns").as_deref(), Some("author_id"));
        assert_eq!(said[lines].field("action").as_deref(), Some("create"));
        let decided = Repo::insert(new()).set(Post::author_id, 4);
        let decided = sent(of_seven(rules), decided).await.expect("a statement");
        assert_eq!(filled(&decided)[1], "4");
    }
}

/// What its caller leaves out of a group marked `granted` is a grant's to say, never a null: by each
/// verb that inserts, none of which asks the server.
#[tokio::test]
async fn a_member_of_a_granted_group_nobody_decides_is_refused_by_name() {
    for (place, [left_out, _]) in GROUPS.into_iter().enumerate() {
        let lot = || Repo::<Lot>::insert(NewLot { slug: "a".into() });
        let anyone = of_seven(|rules| drop(rules.can((Create, Read, Update), Lot)));
        let refused = unserved(anyone, async {
            assert_eq!(forbidden(coded(lot(), place).await), [left_out]);
            let read = coded(lot(), place).or_existing(Lot::slug).await;
            assert_eq!(forbidden(read), [left_out]);
            let updated = coded(lot(), place).or_update(Lot::slug).await;
            assert_eq!(forbidden(updated), [left_out]);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));

        let refused = unserved(For::Job, async {
            let lot = || Repo::<Lot>::unscoped().insert(NewLot { slug: "a".into() });
            let insert = coded(lot(), place).statement()?;
            let read = coded(lot(), place).or_existing(Lot::slug).statement()?;
            let updated = coded(lot(), place).or_update(Lot::slug).statement()?;
            for sent in [insert, read, updated] {
                let mut refused = sent.values().iter().filter_map(|value| match value {
                    Value::Refused(_, why) => Some(*why),
                    _ => None,
                });
                let why = refused.next().expect("one nobody decides");
                assert!(why.contains("say it with `.set`"), "{why}");
                assert_eq!(refused.next(), None);
            }
            Ok(())
        });
        refused.await.expect("statements none of which is sent");
    }
}

/// A column an input did not carry comes as a null of `New…`: its caller wrote nothing of it. One
/// `.set` says is written.
#[tokio::test]
async fn a_null_is_a_column_its_caller_writes_where_they_say_it() {
    let answers = || {
        of_seven(|rules| {
            let mut org = rules.tenant(7);
            drop(
                org.can(Create, Comment)
                    .fields((Comment::post_id, Comment::body)),
            );
        })
    };
    let answer = |reply_to| {
        Repo::<Comment>::insert(NewComment {
            post_id: 1,
            reply_to,
            pinned_by: None,
            body: "B".into(),
        })
    };
    for (insert, refused) in [
        (answer(None), None),
        (answer(Some(3)), Some("reply_to")),
        (answer(None).set(Comment::reply_to, None), Some("reply_to")),
        (
            answer(None).set_if_some(Comment::reply_to, None::<Option<i64>>),
            None,
        ),
    ] {
        let sent = unserved(answers(), async { insert.statement() }).await;
        let refused = refused.map(|column| format!("the caller's grants do not cover {column}"));
        let said = sent.err().map(|failed| match failed {
            Failed::Repo(said) => said.to_string(),
            other => panic!("a refusal: {other:?}"),
        });
        assert_eq!(said, refused);
    }
}

/// Left to the database, one that may be null would be so, and nobody told.
#[tokio::test]
async fn an_insert_nobody_is_granted_says_each_column_a_grant_would_fill() {
    let new = || Repo::<Post>::unscoped().insert(new()).set(Post::org_id, 8);
    for (insert, unsaid) in [(new(), true), (new().set(Post::author_id, None), false)] {
        let sent = unserved(For::Job, async { insert.statement() }).await;
        let sent = sent.expect("a statement");
        let refused = sent.values().iter().find_map(|value| match value {
            Value::Refused(_, why) => Some(*why),
            _ => None,
        });
        assert_eq!(refused.is_some(), unsaid);
        assert!(refused.is_none_or(|why| why.contains("say it with `.set`")));
    }
}

#[tokio::test]
async fn an_insert_its_caller_may_not_do_sends_nothing_and_its_unit_commits_nothing() {
    let logs = LogCapture::install();
    let denied = of_seven(|rules| {
        rules.tenant(7).can(Create, Post);
        rules.cannot(Create, Post);
    });
    let titled = of_seven(|rules| {
        let mut org = rules.tenant(7);
        let grant = org.can(Create, Post).when(Post::author_id.eq(3));
        drop(grant.fields(Post::title));
    });
    let row = (
        "the caller's grants do not cover the row",
        "access denied — no row of the entity is in the caller's scope",
    );
    let column = (
        "the caller's grants do not cover slug",
        "access denied — a column the caller's grants withhold",
    );
    for (of, (said, line)) in [
        (of_seven(|_| {}), row),
        (For::Nobody, row),
        (denied, row),
        (titled, column),
    ] {
        let past = logs.find(ORM, line).len();
        // Its caller swallows the refusal, and no server is there to have been asked.
        let kept = unserved(of, async {
            let refused = Repo::insert(new()).await.map(drop);
            assert_eq!(refused.expect_err("it is refused").to_string(), said);
            Ok(())
        });
        let kept = kept.await;
        assert!(matches!(kept, Err(Failed::Unit(_))), "{kept:?}");
        assert_eq!(logs.find(ORM, line).len(), past + 1, "{line}");
    }
    let job = unserved(For::Job, async { Repo::insert(new()).await }).await;
    let Err(Failed::Repo(refused @ RepoError::Other { .. })) = job.map(drop) else {
        panic!("a job works for no one");
    };
    assert!(
        refused.to_string().contains("`Repo::<Post>::unscoped()`"),
        "{refused}"
    );
}

#[column_type(String)]
struct Sku(String);

impl From<String> for Sku {
    fn from(held: String) -> Self {
        Self(held)
    }
}

#[column_enum]
enum Finish {
    Matt,
    HighGloss,
}

#[column_group]
struct Origin {
    #[column(length = 2)]
    country: String,
    city: String,
}

const SKU: u32 = 4 + 4;

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Product {
    id: i64,
    #[column(unique, length = 8)]
    name: String,
    #[column(precision = 4, scale = 2)]
    price: Decimal,
    #[column(length = SKU)]
    sku: Option<Sku>,
    #[column(length = 8)]
    token: Option<Secret<String>>,
    #[column(length = 8, default = Finish::Matt)]
    finish: Finish,
    made_in: Origin,
    sold_in: Option<Origin>,
    notes: Option<String>,
}

/// One of `country`.
fn origin(country: &str) -> Origin {
    Origin {
        country: country.into(),
        city: "a city of any length".into(),
    }
}

fn product(name: &str) -> NewProduct {
    NewProduct {
        name: name.into(),
        price: 1.into(),
        sku: None,
        token: None,
        made_in: origin("fr"),
        sold_in: None,
        notes: Some("a text of any length, which no word of its field bounds".into()),
    }
}

/// What `answer` is refused with: its table, its column and its sentence, which hold `value` nowhere.
fn too_large<T>(answer: Result<T, RepoError>, value: &str) -> (String, String, String) {
    let met = match answer.map(drop) {
        Err(met @ RepoError::Rejected(_)) => met,
        other => panic!("a refusal: {other:?}"),
    };
    for said in [met.to_string(), format!("{met:?}"), error_message(&met)] {
        assert!(!said.contains(value), "{said}");
    }
    let RepoError::Rejected(said) = &met else {
        unreachable!("it is one");
    };
    assert_eq!((said.sqlstate(), said.constraint()), ("", None));
    let named = |name: Option<&str>| name.expect("what it is of").to_owned();
    (named(said.table()), named(said.column()), said.to_string())
}

/// The database would round the one and cut the other, in silence.
#[tokio::test]
async fn what_does_not_fit_its_column_is_never_sent() {
    let new = |new| Repo::<Product>::unscoped().insert(new);
    let priced =
        |price: &str| new(product("a")).set(Product::price, price.parse::<Decimal>().expect("one"));
    let held = |held: &str| Some(held.to_owned());
    for (value, column, holds, fits) in [
        ("éàüöçèêë", "name", "varchar(8)", true),
        ("nine told", "name", "varchar(8)", false),
        ("éàüöçèêëé", "name", "varchar(8)", false),
        ("eight is ", "name", "varchar(8)", false),
        ("eight i\t", "name", "varchar(8)", true),
        ("abcdefgh", "sku", "varchar(8)", true),
        ("abcdefghi", "sku", "varchar(8)", false),
        ("s3cr3t-1", "token", "varchar(8)", true),
        ("s3cr3t-12", "token", "varchar(8)", false),
        ("matt", "finish", "varchar(8)", true),
        ("high_gloss", "finish", "varchar(8)", false),
        ("gb", "made_in_country", "varchar(2)", true),
        ("gbr", "made_in_country", "varchar(2)", false),
        ("gb", "sold_in_country", "varchar(2)", true),
        ("gbr", "sold_in_country", "varchar(2)", false),
        ("1.500", "price", "numeric(4,2)", true),
        ("99.99", "price", "numeric(4,2)", true),
        ("-99.99", "price", "numeric(4,2)", true),
        ("0", "price", "numeric(4,2)", true),
        ("0.0000", "price", "numeric(4,2)", true),
        ("-0.00", "price", "numeric(4,2)", true),
        ("0.01", "price", "numeric(4,2)", true),
        ("10", "price", "numeric(4,2)", true),
        ("1.005", "price", "numeric(4,2)", false),
        ("0.001", "price", "numeric(4,2)", false),
        ("100", "price", "numeric(4,2)", false),
        ("-100.0", "price", "numeric(4,2)", false),
        (
            "1234567890123456789012345678",
            "price",
            "numeric(4,2)",
            false,
        ),
    ] {
        let insert = || match column {
            "name" => new(product(value)),
            "sku" => new(product("a")).set(Product::sku, held(value).map(Sku)),
            "token" => new(product("a")).set(Product::token, held(value).map(Secret::from)),
            "finish" => new(product("a")).set(
                Product::finish,
                match value {
                    "matt" => Finish::Matt,
                    _ => Finish::HighGloss,
                },
            ),
            "made_in_country" => new(product("a")).set(Product::made_in, origin(value)),
            "sold_in_country" => new(product("a")).set(Product::sold_in, Some(origin(value))),
            _ => priced(value),
        };
        let asked = unserved(For::Job, async {
            if fits {
                return insert().statement().map(drop);
            }
            let (table, named, said) = too_large(insert().await, value);
            assert_eq!((&*table, &*named), ("product", column));
            let field = match column.split_once("_in_") {
                Some((group, member)) => format!("{group}_in.{member}"),
                None => column.to_owned(),
            };
            let of = format!("`Product.{field}` is {holds}, and what it is given does not fit");
            assert_eq!(said, of);
            Ok(())
        });
        match asked.await {
            Ok(()) => assert!(fits, "{value}"),
            Err(Failed::Unit(_)) => assert!(!fits, "{value}"),
            Err(other) => panic!("{value}: {other:?}"),
        }
    }
}

/// Every verb gives its columns a value by one of the two places that make a row whole.
#[tokio::test]
async fn every_verb_refuses_what_does_not_fit() {
    const LONG: &str = "nine told";
    let refused = unserved(For::Job, async {
        let all = Repo::<Product>::unscoped;
        let said = "`Product.name` is varchar(8), and what it is given does not fit";
        let named = |place: Option<usize>, met: (String, String, String)| {
            let place = place.map(|place| format!("rows[{place}]: "));
            assert_eq!(met.2, format!("{}{said}", place.unwrap_or_default()));
        };
        let update = all().update(9).set(Product::name, LONG).await;
        named(None, too_large(update, LONG));
        let update = all()
            .update_many(Product::id.gt(9))
            .set(Product::name, LONG);
        named(None, too_large(update.await, LONG));
        let met = all().insert(product(LONG)).or_existing(Product::name).await;
        named(None, too_large(met, LONG));
        let met = all().insert(product(LONG)).or_update(Product::name);
        named(None, too_large(met.set(Product::name, "b").await, LONG));
        let met = all().insert(product("a")).or_update(Product::name);
        named(None, too_large(met.set(Product::name, LONG).await, LONG));
        let rows = || [product("a"), product("b"), product(LONG)];
        named(Some(2), too_large(all().insert_many(rows()).await, LONG));
        let met = all().insert_many(rows()).or_existing(Product::name);
        named(Some(2), too_large(met.await, LONG));
        let met = all().insert_many(rows()).or_update(Product::name);
        named(
            Some(2),
            too_large(met.set(Product::notes, None).await, LONG),
        );
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}

/// What the server computes is the server's to judge.
#[tokio::test]
async fn what_the_database_computes_is_sent() {
    let sent = unserved(For::Job, async {
        let update = || Repo::<Product>::unscoped().update(9);
        update()
            .set(Product::price, Product::price * Decimal::from(100))
            .statement()?;
        let told = expression!("upper('nine told')" as String);
        update().set(Product::name, told).statement()?;
        Ok(())
    });
    sent.await.expect("statements");
}

/// A crate of one region, whose state no insert says and does not fit.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Pallet {
    id: i64,
    #[column(granted, length = 2)]
    region: String,
    #[column(length = 2, default = "new")]
    state: String,
    #[column(length = 8)]
    label: String,
}

#[tokio::test]
async fn what_fills_a_row_fits_too_and_a_right_is_told_before_a_size() {
    let insert = |label: &str| {
        let label = label.into();
        Repo::<Pallet>::insert(NewPallet { label })
    };
    let of = |region: &'static str| {
        For::Caller(ability(move |rules| {
            drop(rules.can(Manage, Pallet).when(Pallet::region.eq(region)));
        }))
    };
    for (region, value, column) in [("europe", "europe", "region"), ("eu", "new", "state")] {
        let refused = unserved(of(region), async {
            assert_eq!(too_large(insert("a").await, value).1, column);
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    // No column of it is theirs, then no row, by an insert and by an update.
    let withheld = For::Caller(ability(|rules| {
        let grant = rules.can(Manage, Pallet).when(Pallet::region.eq("eu"));
        drop(grant.fields(Pallet::state));
    }));
    let refused = unserved(withheld, async {
        assert_eq!(forbidden(insert("nine told").await), ["label"]);
        let update = Repo::<Pallet>::update(9).set(Pallet::label, "nine told");
        assert_eq!(forbidden(update.await), ["label"]);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    let refused = unserved(of("eu"), async {
        let elsewhere = insert("nine told").set(Pallet::region, "us");
        assert_eq!(forbidden(elsewhere.await), ["region"]);
        let update = || Repo::<Pallet>::update(9).set(Pallet::label, "nine told");
        assert_eq!(
            forbidden(update().set(Pallet::region, "us").await),
            ["region"]
        );
        assert_eq!(too_large(update().await, "nine told").1, "label");
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}
