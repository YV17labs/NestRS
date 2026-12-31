//! Covers `src/testing.rs`: a database of a test's own is a clone of its list's template,
//! which tests in processes of their own make once.

use std::collections::BTreeSet;
use std::io::{BufRead as _, BufReader, Read as _};

use nest_rs_config::var_name;
use nest_rs_core::module;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{DatabaseConfig, DatabaseModule, DatabasePool, Statement};
use nest_rs_orm::__private::{ScratchDatabase, TestAppBuilderExt as _, TestDatabase};
use nest_rs_testing::{HeadlessApp, LogCapture, url_on};
use sqlx::{Executor as _, PgConnection};

use crate::child::{Folder, Running, compiled, given_list};
use crate::lab::{Lab, Role, database_of, exists, on_its_own, run, server, session};
use crate::seed::{RepeatingModule, ShopModule, shop};

/// Pinned to a server that is not there: the test's own is opened in its place.
#[module(imports = [DatabaseModule::for_root(DatabaseConfig {
    url: "postgres://nobody@127.0.0.1:1/nowhere?sslmode=disable".into(),
    ..DatabaseConfig::default()
})])]
struct AppModule;

/// An app whose entity stands in no table of its list.
mod blog {
    use nest_rs_core::module;
    use nest_rs_database::__private::DatabaseModule;
    use nest_rs_orm_macros::entity;

    #[module(imports = [DatabaseModule])]
    pub(super) struct BlogModule;

    #[entity]
    pub(super) struct Post {
        id: i64,
    }
}

const WRITE: Statement = Statement::write(
    "INSERT",
    Some("made"),
    "INSERT INTO made VALUES ('the app')",
);

/// An app's test, where another one starts it: its app writes a row, it says on which
/// database, and it ends once its input does.
#[tokio::test]
async fn an_app() {
    let Some(list) = given_list() else {
        return;
    };
    let app = HeadlessApp::builder()
        .module::<AppModule>()
        .database(list)
        .build_headless()
        .await
        .expect("it boots");
    let pool = app.container().get::<DatabasePool>().expect("the pool");
    let mut lease = pool.lease().await.expect("a connection");
    lease.run(&WRITE).await.expect("the write");
    drop((lease, pool));
    let config = app.container().get::<DatabaseConfig>().expect("seeded");
    println!("\n{}", database_of(config.url.expose_secret()));
    let ended = std::io::stdin().read_to_end(&mut Vec::new());
    ended.expect("its input ends");
    app.close().await;
}

/// As [`an_app`], for one whose test gives it a config of its own, on the suite's own database.
#[tokio::test]
async fn an_app_given_a_config() {
    let Some(list) = given_list() else {
        return;
    };
    let builder = || HeadlessApp::builder().module::<AppModule>();
    for builder in [
        builder().provide(server()),
        builder().override_value(server()),
    ] {
        let app = builder.database(list).build_headless().await;
        let app = app.expect("it boots");
        let config = app.container().get::<DatabaseConfig>().expect("seeded");
        parts(&database_of(config.url.expose_secret()));
        app.close().await;
    }
}

/// As [`an_app`], for one whose entity its list does not make: it says what refused its boot.
#[tokio::test]
async fn an_app_of_an_entity() {
    let Some(list) = given_list() else {
        return;
    };
    let app = HeadlessApp::builder().module::<blog::BlogModule>();
    let refused = app.database(list).build_headless().await.err();
    println!("\n{}", refused.expect("a refusal").root_cause());
}

/// The database `app` runs on, once it says so.
fn database(app: &mut Running) -> String {
    let printed = BufReader::new(app.0.stdout.as_mut().expect("its output"));
    let mut lines = printed.lines().map(|line| line.expect("UTF-8"));
    let said = lines.find(|line| line.starts_with("nestrs_scratch_"));
    said.expect("it booted")
}

fn end(mut app: Running) {
    drop(app.0.stdin.take());
    assert!(app.0.wait().expect("its status").success());
}

/// The template `clone` was copied from, and its number.
fn parts(clone: &str) -> (&str, &str) {
    let ours = clone.starts_with("nestrs_scratch_");
    let parts = clone.rsplit_once('_').filter(|_| ours);
    parts.unwrap_or_else(|| panic!("{clone} is a clone"))
}

/// A file whose migration waits, once it made a table, for the lock 1 of the database `gate`.
fn waits_for(gate: &str) -> String {
    format!(
        "CREATE TABLE made (by text);\n\
         DO $$ BEGIN WHILE EXISTS (SELECT FROM pg_locks l JOIN pg_database d ON d.oid = l.database \
         WHERE l.locktype = 'advisory' AND l.classid = 0 AND l.objid = 1 AND d.datname = '{gate}') \
         LOOP PERFORM pg_sleep(0.02); END LOOP; END $$;\n\
         CREATE TABLE whole ();\n\n-- down\nDROP TABLE made, whole;\n"
    )
}

/// Such a migration, as it runs: a session keeps its last query, and one made this database.
fn waiting_for(gate: &str) -> String {
    format!(
        "SELECT pid FROM pg_stat_activity \
         WHERE datname <> '{gate}' AND state = 'active' AND query LIKE '%{gate}%'"
    )
}

/// A database whose name is almost one of ours, dropped however the test ends.
struct Neighbour<'a> {
    name: String,
    lab: &'a str,
}

impl Drop for Neighbour<'_> {
    fn drop(&mut self) {
        let gone = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.name);
        on_its_own(self.lab.to_owned(), gone);
    }
}

#[test]
fn an_app_runs_on_its_clone_whatever_config_its_test_gives_it() {
    let empty = Folder::new(&[]);
    let app = empty.on(server().url.expose_secret());
    end(app.start_test("testing::an_app_given_a_config"));
}

#[test]
fn a_suite_is_told_of_an_entity_its_migrations_do_not_make() {
    let empty = Folder::new(&[]);
    let app = empty.on(server().url.expose_secret());
    let mut app = app.start_test("testing::an_app_of_an_entity");
    let mut printed = String::new();
    let output = app.0.stdout.as_mut().expect("its output");
    output.read_to_string(&mut printed).expect("UTF-8");
    let refusal = "holds none of this app's tables in schema public; run `migrate up`\n";
    assert!(printed.contains(refusal), "{printed}");
}

#[tokio::test]
async fn tests_at_once_run_on_clones_of_one_template_that_go_with_them() {
    let mut lab = Lab::new().await;
    let made = format!(
        "CREATE TABLE made AS SELECT gen_random_uuid()::text AS by; -- for {}\n\n\
         -- down\nDROP TABLE made;\n",
        lab.named()
    );
    let made_by = "-- outside a transaction\nCREATE INDEX CONCURRENTLY made_by ON made (by);\n\n\
                   -- down\nDROP INDEX CONCURRENTLY made_by;\n";
    let list = Folder::new(&[("1_made", &made), ("2_made_by", made_by)]);
    let test = list.on(lab.url());
    let mut apps = [(); 4].map(|()| test.start_test("testing::an_app"));
    let clones = apps.each_mut().map(database);

    let mut makings = BTreeSet::new();
    let mut open = Vec::new();
    for clone in &clones {
        let mut session = session(&url_on(lab.url(), clone)).await;
        let held = "SELECT by FROM made, pg_index WHERE indexrelid = 'made_by'::regclass \
                    AND indisvalid ORDER BY by = 'the app'";
        let held: Result<Vec<(String,)>, _> = sqlx::query_as(held).fetch_all(&mut session).await;
        let held = held.expect("whole");
        let [(making,), (app,)] = &held[..] else {
            panic!("the template's row, then its own app's: {held:?}");
        };
        assert_eq!(app, "the app");
        makings.insert(making.clone());
        open.push(session);
    }
    assert_eq!(makings.len(), 1, "made once");
    let (template, _) = parts(&clones[0]);
    let closed = format!("(SELECT NOT datallowconn FROM pg_database WHERE datname = '{template}')");
    assert!(lab.is(&closed).await);

    apps.into_iter().for_each(end);
    for clone in &clones {
        assert!(!lab.is(&exists(clone)).await, "a session was still on it");
    }
    lab.execute(&format!("DROP DATABASE {template}")).await;
}

#[tokio::test]
async fn a_template_whose_maker_was_killed_is_made_again_whole() {
    let mut lab = Lab::new().await;
    lab.execute("SELECT pg_advisory_lock(1)").await;
    let gate = database_of(lab.url());
    let list = Folder::new(&[("1_made", &waits_for(&gate))]);
    let test = list.on(lab.url());
    let making = waiting_for(&gate);
    let maker = test.start_test("testing::an_app");
    lab.until_true(&format!("EXISTS ({making})")).await;
    let killed: Vec<(i32,)> = lab.rows(&making).await;
    maker.signal("KILL");
    drop(maker);
    let mut next = test.start_test("testing::an_app");
    // The server still runs what the killed one sent: the gate opens for the next alone.
    lab.until_true(&format!("EXISTS ({making} AND pid <> {})", killed[0].0))
        .await;
    // One of another list that ends meanwhile leaves the half-made one to its maker.
    drop(
        TestDatabase::create_with(server(), &[])
            .await
            .expect("another"),
    );
    lab.execute("SELECT pg_advisory_unlock(1)").await;

    let clone = database(&mut next);
    let mut session = session(&url_on(lab.url(), &clone)).await;
    session.execute("SELECT FROM whole").await.expect("whole");
    end(next);
    let (template, _) = parts(&clone);
    lab.execute(&format!("DROP DATABASE {template}")).await;
}

#[tokio::test]
async fn runs_that_name_two_databases_of_a_server_agree_on_one_template() {
    let mut lab = Lab::new().await;
    let other = Lab::new().await;
    lab.execute("SELECT pg_advisory_lock(1)").await;
    let gate = database_of(lab.url());
    let list = Folder::new(&[("1_made", &waits_for(&gate))]);
    let mut apps = [&lab, &other].map(|lab| list.on(lab.url()).start_test("testing::an_app"));
    // Neither sees the other's lock, so both make it, and neither has named it yet.
    let both = format!("(SELECT count(*) = 2 FROM ({}) maker)", waiting_for(&gate));
    lab.until_true(&both).await;
    lab.execute("SELECT pg_advisory_unlock(1)").await;

    let clones = apps.each_mut().map(database);
    for clone in &clones {
        let mut session = session(&url_on(lab.url(), clone)).await;
        session.execute("SELECT FROM whole").await.expect("whole");
    }
    let (template, _) = parts(&clones[0]);
    assert_eq!(parts(&clones[1]).0, template);
    let closed = format!("(SELECT NOT datallowconn FROM pg_database WHERE datname = '{template}')");
    assert!(lab.is(&closed).await);
    apps.into_iter().for_each(end);
    for clone in &clones {
        assert!(!lab.is(&exists(clone)).await, "it went with its app");
    }
    lab.execute(&format!("DROP DATABASE {template}")).await;
}

#[tokio::test]
async fn a_database_is_made_from_the_one_its_url_names() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "CREATEDB").await;
    let server = DatabaseConfig {
        url: role.url().into(),
        ..server()
    };
    let made = ScratchDatabase::alone(server, &[]).await;
    let made = made.expect("a database");
    let on = format!(
        "SELECT DISTINCT datname::text FROM pg_stat_activity WHERE usename = '{}'",
        role.name
    );
    let on: Vec<(String,)> = lab.rows(&on).await;
    drop(made);
    assert_eq!(on, [(database_of(lab.url()),)], "a role may have no other");
}

#[tokio::test]
async fn a_url_whose_database_is_not_made_yet_names_its_server() {
    let missing = DatabaseConfig {
        url: url_on(server().url.expose_secret(), "nestrs_not_made_yet").into(),
        ..server()
    };
    let made = TestDatabase::create_with(missing, &[]).await;
    session(made.expect("a clone").url()).await;
}

#[tokio::test]
async fn a_test_that_ends_drops_what_no_test_holds_and_nothing_else() {
    let mut lab = Lab::new().await;
    let mine = database_of(lab.url());
    let (template, number) = parts(&mine);
    let left = [
        format!("nestrs_scratch_{number}_20200101"),
        format!("{template}_{}", number.chars().rev().collect::<String>()),
    ];
    let url = lab.url().to_owned();
    let other = Neighbour {
        name: format!("{mine}_new"),
        lab: &url,
    };
    for database in left.iter().chain([&other.name]) {
        lab.execute(&format!("CREATE DATABASE {database}")).await;
    }

    // One that names another database of the server than those that hold theirs.
    let elsewhere = DatabaseConfig {
        url: lab.url().into(),
        ..server()
    };
    drop(
        TestDatabase::create_with(elsewhere, &[])
            .await
            .expect("one more"),
    );

    for database in &left {
        // Another test that ends may be the one dropping it.
        lab.until_true(&format!("NOT {}", exists(database))).await;
    }
    for database in [&mine, template, &other.name] {
        assert!(lab.is(&exists(database)).await, "{database}");
    }
}

/// Each is held as soon as it is made: another test that ends would drop it.
async fn leave_held(lab: &mut Lab, held: &mut PgConnection, left: &[String]) {
    for database in left {
        lab.execute(&format!("CREATE DATABASE {database}")).await;
        run(held, &format!("COMMENT ON DATABASE {database} IS 'held'")).await;
    }
}

/// Dropping what others left may take the server longer than a test waits.
#[tokio::test]
async fn a_test_that_ends_drops_its_own_before_what_others_left() {
    let mut lab = Lab::new().await;
    let mine = database_of(lab.url());
    let (_, number) = parts(&mine);
    let left = [1, 2, 3, 4].map(|day| format!("nestrs_scratch_{number}_2020010{day}"));
    // The server lists them in no order: some of them on each side of its own.
    let (before, after) = left.split_at(2);
    let mut held = lab.session().await;
    run(&mut held, "BEGIN").await;
    leave_held(&mut lab, &mut held, before).await;
    let made = TestDatabase::create_with(server(), &[]).await;
    let made = made.expect("one more");
    let own = database_of(made.url());
    leave_held(&mut lab, &mut held, after).await;
    let dropping = std::thread::spawn(move || drop(made));
    lab.until_true(&format!("NOT {}", exists(&own))).await;
    run(&mut held, "ROLLBACK").await;
    dropping.join().expect("dropped");
    for database in &left {
        lab.until_true(&format!("NOT {}", exists(database))).await;
    }
}

#[tokio::test]
async fn a_list_that_fails_says_where_to_every_test_that_asks() {
    let logs = LogCapture::install_global();
    let mut lab = Lab::new().await;
    let mine = database_of(lab.url());
    // Read from any database of the server, and gone with the one it is about.
    let post = format!(
        "CREATE TABLE post (n int);\n\
         DO $$ BEGIN EXECUTE format('COMMENT ON DATABASE %I IS ''{mine}''', current_database()); \
         END $$;\n\n-- down\nDROP TABLE post;\n"
    );
    let again = "ALTER TABLE post\n    ADD COLUMN n int;\n\n-- down\nSELECT 1;\n";
    let list = Folder::new(&[("1_post", &post), ("2_post_n", again)]);
    for _ in 0..2 {
        let refused = TestDatabase::create_with(server(), compiled(list.path())).await;
        let refused = format!("{:#}", refused.err().expect("a column added twice"));
        assert!(refused.contains("sql/2_post_n.sql:1"), "{refused}");
        assert!(refused.contains("42701 duplicate_column"), "{refused}");
    }
    logs.expect_none(ORM, "migration applied");
    let half_made = format!("EXISTS (SELECT FROM pg_shdescription WHERE description = '{mine}')");
    assert!(!lab.is(&half_made).await, "it stays on the server");
}

#[tokio::test]
async fn a_test_hears_its_own_lines_whoever_made_its_template() {
    const SAYS: &str = "DO $$ BEGIN RAISE WARNING 'said'; END $$;";
    let logs = LogCapture::install_global();
    let mut lab = Lab::new().await;
    // A list no other test has, so its template is made here.
    let says = format!(
        "{SAYS} -- {}\n\n-- down\nSELECT 1;\n",
        database_of(lab.url())
    );
    let list = Folder::new(&[("1_says", &says)]);
    let database = TestDatabase::create_with(server(), compiled(list.path())).await;
    let clone = database_of(database.expect("a clone").url());
    lab.execute(SAYS).await;
    let (template, _) = parts(&clone);
    lab.execute(&format!("DROP DATABASE {template}")).await;
    let heard = logs.find("sqlx::postgres::notice", "said");
    assert_eq!(heard.len(), 1, "its own, and never the runner's: {heard:?}");
}

#[tokio::test]
async fn a_template_another_role_made_is_cloned_by_no_test() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "CREATEDB").await;
    let post = format!(
        "CREATE TABLE post (); -- {}\n\n-- down\nDROP TABLE post;\n",
        database_of(lab.url())
    );
    let list = Folder::new(&[("1_post", &post)]);
    let list = compiled(list.path());
    let clone = TestDatabase::create_with(server(), list).await;
    let clone = database_of(clone.expect("a clone").url());
    let (template, _) = parts(&clone);
    lab.execute(&format!("DROP DATABASE {template}")).await;
    let theirs = Neighbour {
        name: template.to_owned(),
        lab: lab.url(),
    };
    let mut other = session(&url_on(&role.url(), "postgres")).await;
    run(&mut other, &format!("CREATE DATABASE {template}")).await;

    let refused = TestDatabase::create_with(server(), list).await;
    let refused = format!("{:#}", refused.err().expect("another role's"));
    let alone = ScratchDatabase::alone(server(), list).await;
    let alone = alone.err().expect("another role's").to_string();
    for said in [&*theirs.name, &*role.name, "drop it"] {
        assert!(refused.contains(said), "{refused}");
        assert!(alone.contains(said), "{alone}");
    }
}

#[tokio::test]
async fn a_role_that_may_create_no_database_is_told_so() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "").await;
    let server = DatabaseConfig {
        url: role.url().into(),
        ..server()
    };
    let refused = TestDatabase::create_with(server, &[]).await;
    let refused = format!("{:#}", refused.err().expect("a role without it"));
    assert!(refused.contains("needs `CREATEDB`"), "{refused}");
    assert!(refused.contains(&var_name("database", "URL")), "{refused}");
}

/// The database this process's variables name, if any, holds none of these tables.
#[tokio::test]
async fn a_test_seeds_its_own_database_twice() {
    let logs = LogCapture::install();
    let database = TestDatabase::create_with(server(), shop()).await;
    let database = database.expect("a database of the test's own");
    let wrote = database.seed::<ShopModule>().await;
    assert_eq!(wrote.expect("each seeder"), 4);
    let mut own = session(database.url()).await;
    let held = sqlx::query_as("SELECT code FROM country ORDER BY id");
    let held: Vec<(String,)> = held.fetch_all(&mut own).await.expect("its rows");
    assert_eq!(held, [("it".to_owned(),), ("fr".to_owned(),)]);
    let wrote = database.seed::<ShopModule>().await;
    assert_eq!(wrote.expect("each seeder"), 0);
    let ran = logs.find(ORM, "seeded");
    assert_eq!(ran.len(), 6, "three, twice: {ran:?}");

    let failed = database.seed::<RepeatingModule>().await;
    let failed = failed.expect_err("a country twice").to_string();
    for said in ["seeder failed", "repeating", "`Country.code`"] {
        assert!(failed.contains(said), "{said}: {failed}");
    }
}
