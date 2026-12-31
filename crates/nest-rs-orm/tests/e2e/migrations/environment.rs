//! Covers `src/migrations/environment.rs`: whose a database is, and what destroys it must
//! name.

use std::time::Duration;

use sqlx::Executor as _;

use crate::child::Folder;
use crate::lab::{Lab, last_event};

const POST: &str = "CREATE TABLE post (n int);\n\n-- down\nDROP TABLE post;\n";
const SLUG: &str =
    "ALTER TABLE post ADD COLUMN slug text;\n\n-- down\nALTER TABLE post DROP COLUMN slug;\n";

impl Lab {
    /// Each environment recorded, once.
    async fn whose(&mut self) -> Vec<String> {
        let found: Vec<(String,)> = self
            .rows("SELECT DISTINCT environment FROM nestrs_migrations ORDER BY environment")
            .await;
        found.into_iter().map(|(one,)| one).collect()
    }
}

#[tokio::test]
async fn a_developers_own_database_asks_nothing() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    migrate.run("fresh", 0);
    migrate.run("up", 0);
    lab.execute("INSERT INTO post VALUES (1)").await;
    migrate.run("fresh", 0);
    assert!(lab.is("NOT EXISTS (SELECT FROM post)").await);
    lab.execute("INSERT INTO post VALUES (1)").await;
    migrate.run("refresh", 0);
    assert!(lab.is("NOT EXISTS (SELECT FROM post)").await);
    assert_eq!(lab.whose().await, ["development"]);
    migrate.run("reset", 0);
    assert!(lab.is("to_regclass('post') IS NULL").await);
}

#[tokio::test]
async fn productions_database_is_destroyed_from_a_developers_shell_by_naming_it_alone() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    let production = migrate.within("production");
    production.run("up", 0);
    for words in [
        "fresh",
        "refresh",
        "reset",
        "fresh --in development",
        "down",
        "down 1 --in development",
    ] {
        let printed = migrate.run(words, 1);
        assert!(printed.contains("nothing was run"), "{words}: {printed}");
        assert!(lab.is("to_regclass('post') IS NOT NULL").await, "{words}");
    }
    let end = last_event(&migrate.clone().json().run("fresh", 1));
    assert_eq!(end["why"], "fresh drops every table");
    assert_eq!(
        end["because"],
        "its migrations were applied in production, and this process is in development"
    );
    assert_eq!(end["to_go_on"], "migrate fresh --in production");
    assert_eq!(end["database"], lab.named());
    let end = last_event(&migrate.clone().json().run("down", 1));
    assert_eq!(end["why"], "down undoes 1_post");
    assert_eq!(end["to_go_on"], "migrate down --in production");

    // An `up` from that shell makes nothing of it development's.
    migrate.run("up", 0);
    assert_eq!(lab.whose().await, ["production"]);
    migrate.run("fresh", 1);

    production.run("fresh", 1);
    production.run("fresh --in staging", 1);
    production.run("fresh --in production", 0);
    // What it applied itself it undoes, and a line copied from elsewhere fails.
    production.run("down --in staging", 1);
    production.run("down", 0);
}

#[tokio::test]
async fn a_deployed_up_claims_what_a_developer_applied_and_never_the_reverse() {
    const CLAIMED: &str = "applied in development or test: recorded as this environment's";
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    migrate.within("test").run("up", 0);
    assert_eq!(lab.whose().await, ["development"]);
    let staging = migrate.within("staging");
    let printed = staging.run("up", 0);
    assert!(
        printed.contains(CLAIMED) && printed.contains("claimed=1"),
        "{printed}"
    );
    assert_eq!(lab.whose().await, ["staging"], "with nothing to apply");
    let printed = staging.run("up", 0);
    assert!(
        !printed.contains(CLAIMED),
        "nothing left to claim: {printed}"
    );
    migrate.run("fresh", 1);
    migrate.run("up", 0);
    migrate.within("production").run("up", 0);
    assert_eq!(lab.whose().await, ["staging"], "deployed already");
}

#[tokio::test]
async fn a_deployed_up_that_runs_nothing_writes_nothing() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url()).json();
    let staging = migrate.within("staging");
    staging.run("up --to mistyped", 1);
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);

    migrate.run("up", 0);
    staging.run("up --to mistyped", 1);
    assert_eq!(lab.whose().await, ["development"], "a name not known");

    // The signal is heard once it holds the lock.
    let mut holder = lab.session().await;
    let held = holder.execute("BEGIN; LOCK TABLE nestrs_migrations");
    held.await.expect("held");
    let running = staging.start("up");
    lab.until(1, "wait_event_type = 'Lock'").await;
    running.signal("TERM");
    tokio::time::sleep(Duration::from_millis(300)).await;
    holder.execute("ROLLBACK").await.expect("let go");
    let end = last_event(&running.exits(143));
    assert_eq!(end["outcome"], "nothing was run");
    assert_eq!(lab.whose().await, ["development"], "stopped");

    folder.write("1_post", &POST.replace("int", "bigint"));
    staging.run("up", 1);
    assert_eq!(lab.whose().await, ["development"], "a file changed");
}

#[tokio::test]
async fn a_copy_of_production_is_worked_on_freely_and_emptied_by_naming_it() {
    for (process, both) in [
        ("development", ["development", "production"]),
        ("staging", ["production", "staging"]),
    ] {
        let mut copy = Lab::new().await;
        let folder = Folder::new(&[("1_post", POST)]);
        let migrate = folder.on(copy.url()).within(process);
        migrate.within("production").run("up", 0);
        copy.execute("INSERT INTO post VALUES (1), (2)").await;

        folder.write("2_slug", SLUG);
        for words in ["up", "down", "up"] {
            migrate.run(words, 0);
        }
        assert_eq!(copy.whose().await, both);
        assert!(copy.is("(SELECT count(*) FROM post) = 2").await);
        migrate.run("down 2", 1);
        migrate.run("fresh", 1);
        migrate.run("fresh --in production", 0);
        assert_eq!(copy.whose().await, [process]);
    }
}

#[tokio::test]
async fn tables_no_record_speaks_of_are_productions() {
    let mut lab = Lab::new().await;
    lab.execute("CREATE TABLE invoice (n int)").await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    let end = last_event(&migrate.clone().json().run("fresh", 1));
    assert_eq!(
        end["because"],
        "no record says whose its tables are, and this process is in development"
    );
    migrate.run("up", 0);
    assert_eq!(lab.whose().await, ["production"]);
    let printed = migrate.run("fresh", 1);
    assert!(
        printed.contains("migrate fresh --in production"),
        "{printed}"
    );
    assert!(lab.is("to_regclass('invoice') IS NOT NULL").await);
}

#[tokio::test]
async fn rows_held_elsewhere_than_in_a_table_are_productions_too() {
    for held in [
        "CREATE MATERIALIZED VIEW total AS SELECT 1 AS n",
        "CREATE FOREIGN DATA WRAPPER w; CREATE SERVER s FOREIGN DATA WRAPPER w; \
         CREATE FOREIGN TABLE far (n int) SERVER s",
    ] {
        let mut lab = Lab::new().await;
        lab.execute(held).await;
        let folder = Folder::new(&[("1_post", POST)]);
        let printed = folder.on(lab.url()).run("fresh", 1);
        assert!(
            printed.contains("migrate fresh --in production"),
            "{held}: {printed}"
        );
    }
}

#[tokio::test]
async fn a_refresh_lowers_no_environment() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    migrate.within("production").run("up", 0);
    lab.execute("CREATE TABLE invoice (n int)").await;
    migrate.run("refresh --in production", 0);
    assert_eq!(lab.whose().await, ["production"]);
    migrate.run("fresh", 1);
    assert!(lab.is("to_regclass('invoice') IS NOT NULL").await);
}

#[tokio::test]
async fn a_record_in_another_schema_is_read_before_a_fresh() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE SCHEMA me; DO $$ BEGIN \
         EXECUTE format('ALTER DATABASE %I SET search_path = me', current_database()); END $$",
    )
    .await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    migrate.run("fresh", 0);
    lab.execute("CREATE TABLE orders (n int); CREATE TABLE nestrs_migrations (environment text)")
        .await;
    let printed = migrate.run("fresh", 1);
    assert!(
        printed.contains("migrate fresh --in production"),
        "{printed}"
    );
    assert!(lab.is("to_regclass('orders') IS NOT NULL").await);
    lab.execute("INSERT INTO nestrs_migrations VALUES ('staging')")
        .await;
    let printed = migrate.run("fresh", 1);
    assert!(printed.contains("migrate fresh --in staging"), "{printed}");
    lab.execute("UPDATE nestrs_migrations SET environment = 'development'")
        .await;
    migrate.run("fresh", 0);
    assert!(lab.is("to_regclass('orders') IS NULL").await);
}

#[tokio::test]
async fn a_developers_refresh_beside_a_table_made_by_hand_stays_developments() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    lab.execute("CREATE TABLE draft (n int)").await;
    migrate.run("refresh", 0);
    assert_eq!(lab.whose().await, ["development"]);
    migrate.run("fresh", 0);
    assert!(lab.is("to_regclass('draft') IS NULL").await);
}

#[tokio::test]
async fn an_interrupted_one_finished_from_a_developers_shell_stays_productions() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[(
        "1_post",
        "-- outside a transaction\nCREATE TABLE post (n int);\n\n-- down\nDROP TABLE post;\n",
    )]);
    let migrate = folder.on(lab.url());
    migrate.within("production").run("up", 0);
    lab.execute("UPDATE nestrs_migrations SET applied_at = NULL")
        .await;
    migrate.run("up", 0);
    assert_eq!(lab.whose().await, ["production"]);
    migrate.run("fresh", 1);
}

#[tokio::test]
async fn what_undoes_every_migration_names_the_command_that_needs_none() {
    let lab = Lab::new().await;
    let folder = Folder::new(&[(
        "1_post",
        "CREATE TABLE post (n int);\n\n-- cannot be undone: it began here\n",
    )]);
    let migrate = folder.on(lab.url()).json();
    migrate.run("up", 0);
    for words in ["reset", "refresh"] {
        assert_eq!(
            last_event(&migrate.run(words, 1))["why"],
            "1_post cannot be undone: it began here; `migrate fresh` drops every table and starts \
             again"
        );
    }
    migrate.run("fresh", 0);
}
