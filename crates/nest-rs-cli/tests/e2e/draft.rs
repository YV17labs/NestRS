//! `nestrs g migration` over a workspace whose migrations are files of SQL: what it drafts from the
//! entities is applied, and a field added to one is drafted after it.

use nest_rs_seaorm::sea_orm::{ConnectionTrait, Statement};

use crate::app::{App, database};

const POST: &str = "\
#![allow(dead_code)]

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    id: i64,
    title: String,
}
";

#[tokio::test]
async fn a_schema_is_drafted_applied_and_drafted_again_as_its_entities_change() {
    let app = App::new("draft", POST, &[]);
    let database = database().await;
    let connection = database.connection();
    let columns = async || {
        let query = "SELECT string_agg(column_name, ', ' ORDER BY ordinal_position) \
                     FROM information_schema.columns WHERE table_name = 'post'";
        let query = Statement::from_string(connection.get_database_backend(), query);
        let row = connection.query_one_raw(query).await.expect("it is read");
        let row = row.expect("one row");
        row.try_get_by_index::<Option<String>>(0).expect("a text")
    };
    let draft = |name| app.g_migration(&[name], database.url());

    let said = draft("create_post");
    assert!(
        said.starts_with("Post: no table \"post\" in schema public; created\n"),
        "{said}"
    );
    // The workspace's own database is only what the scratch one is made beside.
    assert_eq!(columns().await, None);
    app.up(database.url());
    assert_eq!(columns().await.as_deref(), Some("id, title"));

    let entity = POST.replace("String,\n", "String,\n    slug: Option<String>,\n");
    app.write("crates/features/src/lib.rs", &entity);
    let missing = "Post.slug: no column \"slug\"; added as text, may be null\n\
                   ERROR a migration is missing\n      to write   nestrs g migration <name>\n";
    let before = app.migrations();
    let (said, _) = app.g_migration_ends(&["--check"], database.url(), 1);
    assert_eq!(said, missing);
    assert_eq!(app.migrations(), before);
    let said = draft("add_slug");
    assert!(
        said.starts_with("Post.slug: no column \"slug\"; added as text, may be null\n"),
        "{said}"
    );
    app.up(database.url());
    assert_eq!(columns().await.as_deref(), Some("id, title, slug"));

    let said = draft("nothing");
    assert!(said.starts_with("Nothing to draft."), "{said}");
    assert_eq!(app.g_migration(&["--check"], database.url()), said);

    // Written in place of the two the database holds, it is their history.
    app.g_migration(&["start", "--squash"], database.url());
    let squashed = app.migrations();
    assert_ne!(squashed, before);
    for words in [
        &["start", "--remove"][..],
        &["start", "--remove", "--dry-run"],
    ] {
        let (_, said) = app.g_migration_ends(words, database.url(), 1);
        assert!(
            said.contains("_start` stands for the migrations it replaced"),
            "{said}"
        );
        assert_eq!(app.migrations(), squashed);
    }
}

#[tokio::test]
async fn a_draft_is_taken_back_where_the_database_holds_none_of_it() {
    let app = App::new("taken", POST, &[]);
    let database = database().await;
    let url = database.url();
    let bare = app.migrations();
    app.g_migration(&["create_post"], url);
    let before = app.migrations();

    // The app does not compile with either: a line is left to write.
    app.g_migration(&["by_hand", "--empty"], url);
    app.g_migration(&["by_hand", "--remove"], url);
    assert_eq!(app.migrations(), before);
    let ranked = POST.replace("String,\n", "String,\n    rank: i64,\n");
    app.write("crates/features/src/lib.rs", &ranked);
    app.g_migration(&["add_rank"], url);
    let unfinished = app.migrations();
    // Named as it was printed: its day, its place, its name.
    let mut names = unfinished
        .keys()
        .filter_map(|path| path.file_stem()?.to_str());
    let first = names.find(|name| name.ends_with("_add_rank"));
    let said = app.g_migration(&[first.expect("its file"), "--remove"], url);
    assert!(
        said.contains("\n-- to write: the rank of each row"),
        "{said}"
    );
    assert_eq!(app.migrations(), before);

    let entity = POST.replace(
        "    title: String,\n",
        "    #[column(index)]\n    title: String,\n    #[column(index)]\n    slug: Option<String>,\n",
    );
    app.write("crates/features/src/lib.rs", &entity);
    app.g_migration(&["add_slug"], url);
    let drafted = app.migrations();
    assert_eq!(drafted.len(), before.len() + 3, "{drafted:#?}");

    // The server does not answer: what it holds is not known.
    let nowhere = "postgres://nestrs:nestrs@127.0.0.1:1/app";
    let (said, _) = app.g_migration_ends(&["add_slug", "--remove"], nowhere, 1);
    assert!(said.contains("ERROR"), "{said}");
    app.up(url);
    let (_, said) = app.g_migration_ends(&["add_slug", "--remove"], url, 1);
    let why = "nothing was removed: the database of `development` holds 3 of these. Undo them \
               first: nestrs run db down 3\n";
    assert!(said.ends_with(why), "{said}");
    assert_eq!(app.migrations(), drafted);

    // It held a table no record tells of before the first `up`: whose it is must be named.
    let down = |steps| app.migrate(&["down", steps, "--in", "production"], url);
    down("3");
    app.g_migration(&["add_slug", "--remove"], url);
    assert_eq!(app.migrations(), before);
    down("1");
    app.g_migration(&["create_post", "--remove"], url);
    assert_eq!(app.migrations(), bare);
}
