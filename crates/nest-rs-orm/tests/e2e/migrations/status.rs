//! Covers `src/migrations/status.rs`: what `status` and `--dry-run` print, and that they
//! touch nothing.

use std::time::Duration;

use nest_rs_codegen::__private::read_sql;
use nest_rs_orm::__private::Waits;

use crate::child::Folder;
use crate::lab::Lab;

const POST: &str =
    "CREATE TABLE post (id int, title text)\n-- no semicolon\n\n-- down\nDROP TABLE post";
const INDEX: &str = "-- outside a transaction\nCREATE INDEX CONCURRENTLY post_title ON post (title)\n\n-- down\nDROP INDEX CONCURRENTLY post_title";

#[tokio::test]
async fn neither_waits_for_the_lock_nor_writes_anything() {
    let mut lab = Lab::new().await;
    lab.hold_the_lock().await;
    let folder = Folder::new(&[("1_post", POST), ("2_index", INDEX)]);
    let migrate = folder.on(lab.url()).waits(Waits {
        lock: Duration::ZERO,
        ..Waits::default()
    });
    let printed = migrate.run("status", 0);
    let (first, rest) = printed.split_once('\n').expect(&printed);
    assert_eq!(first, format!("{}, as nestrs", lab.named()));
    assert_eq!(
        rest,
        "  pending     1_post\n  pending     2_index  outside a transaction\n2 pending\n"
    );
    let printed = migrate.run("up --dry-run", 0);
    assert!(printed.starts_with("-- 1_post\nBEGIN;\n"), "{printed}");
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);
}

#[tokio::test]
async fn status_says_where_each_migration_stands() {
    let mut lab = Lab::new().await;
    let table =
        |name: &str| format!("CREATE TABLE {name} (n int);\n\n-- down\nDROP TABLE {name};\n");
    let (a, b) = (table("a"), table("b"));
    let folder = Folder::new(&[
        ("1_post", POST),
        ("2_index", INDEX),
        ("3_a", &a),
        ("5_b", &b),
    ]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    lab.execute(
        "UPDATE nestrs_migrations SET applied_at = NULL WHERE name = '2_index';\n\
         UPDATE nestrs_migrations SET began_at = '2026-12-24 09:14Z', applied_at = applied_at + ('2026-12-24 09:14Z' - applied_at)",
    )
    .await;
    folder.write("3_a", &table("other"));
    folder.write("4_tag", &table("tag"));
    folder.remove("5_b");
    folder.write("6_rank", "-- to write: the rank\n");
    let printed = migrate.run("status", 0);
    let (_, rest) = printed.split_once('\n').expect(&printed);
    assert_eq!(
        rest,
        "  applied     1_post   2026-12-24 09:14 UTC, development\n\
         \x20 interrupted 2_index  began 2026-12-24 09:14 UTC\n\
         \x20 changed     3_a      2026-12-24 09:14 UTC, development\n\
         \x20 pending     4_tag\n\
         \x20 unknown     5_b      2026-12-24 09:14 UTC, development\n\
         \x20 pending     6_rank   a line is left to write\n\
         3 pending\n"
    );
}

#[tokio::test]
async fn a_dry_run_prints_sql_that_does_what_the_run_does() {
    let (mut run, mut printed) = (Lab::new().await, Lab::new().await);
    let folder = Folder::new(&[("1_post", POST), ("2_index", INDEX)]);
    let migrate = folder.on(run.url());
    let empty = run.schema().await;

    let up = migrate.run("up --dry-run", 0);
    one_by_one(&mut printed, &up).await;
    migrate.run("up", 0);
    assert_eq!(printed.schema().await, run.schema().await);
    assert_ne!(printed.schema().await, empty);

    run.execute("UPDATE nestrs_migrations SET applied_at = NULL WHERE name = '2_index'")
        .await;
    let again = migrate.run("up --dry-run", 0);
    one_by_one(&mut printed, &again).await;
    assert_eq!(printed.schema().await, run.schema().await);

    let down = migrate.run("down 2 --dry-run", 0);
    one_by_one(&mut printed, &down).await;
    assert_eq!(printed.schema().await, empty);
}

/// `sql` as `psql` sends it.
async fn one_by_one(lab: &mut Lab, sql: &str) {
    let (statements, _comments) = read_sql(sql);
    for one in statements {
        lab.execute(&sql[one.start..one.end]).await;
    }
}
