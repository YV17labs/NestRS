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
    let said = app.g_migration_ends(&["--check"], database.url(), 1);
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
}
