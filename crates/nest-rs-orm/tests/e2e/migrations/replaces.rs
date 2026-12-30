//! Covers `src/migrations/plan.rs` and `record.rs`: a migration that stands for others is recorded
//! where a database holds them all, runs where it holds none, and is refused in between.

use crate::child::{Folder, Migrate};
use crate::lab::{Lab, Role, run, session};

/// What the demo's last release over SeaORM left, rows included.
const SEAORM: &str = include_str!("seaorm.sql");

/// The migrations it was made by, in their order.
const MADE_BY: [&str; 12] = [
    "m20260526_000000_create_org",
    "m20260526_000001_create_user",
    "m20260609_000000_create_post",
    "m20260610_000000_add_post_org_author",
    "m20260714_000000_create_user_identity",
    "m20260718_000000_add_post_status",
    "m20260718_000001_create_notification",
    "m20260721_000000_create_post_publication",
    "m20261009_000001_nestrs_outbox",
    "m20261015_000000_unique_among_live_rows",
    "m20261030_000000_internal_keys_default_to_uuidv7",
    "m20261229_000000_add_user_locale",
];

const SCHEMA: &str = "20261230_000000_schema";
const AFTER: (&str, &str) = (
    "20261231_000000_after",
    "CREATE TABLE after (n int);\n\n-- down\nDROP TABLE after;\n",
);

/// A file that stands for `names`, and fails on a database that holds them: it creates `tables`.
fn standing_for(names: &[&str], tables: &[&str]) -> String {
    let names: String = names
        .iter()
        .map(|name| format!("-- replaces {name}\n"))
        .collect();
    let tables: String = tables
        .iter()
        .map(|table| format!("CREATE TABLE {table} (n int);\n"))
        .collect();
    format!("{names}\n{tables}\n-- cannot be undone: it stands for others\n")
}

/// `name`, which creates the table of its last letter.
fn creates(name: &str) -> (&str, String) {
    let table = &name[name.len() - 1..];
    let sql = format!("CREATE TABLE {table} (n int);\n\n-- down\nDROP TABLE {table};\n");
    (name, sql)
}

fn folder(files: &[(&str, String)]) -> Folder {
    let files: Vec<_> = files.iter().map(|(name, sql)| (*name, &**sql)).collect();
    Folder::new(&files)
}

/// A database as SeaORM left it, and the list that takes it over.
async fn left_by_seaorm() -> (Lab, Folder) {
    let lab = Lab::new().await;
    // A session of its own: a dump empties the path of the one it is read by.
    run(&mut lab.session().await, SEAORM).await;
    let schema = standing_for(&MADE_BY, &["org"]);
    (lab, folder(&[(SCHEMA, schema)]))
}

/// Each table but the record, with every row of it.
async fn rows(lab: &mut Lab) -> Vec<(String, String)> {
    lab.rows(
        "SELECT relname::text, query_to_xml(format('SELECT * FROM %I ORDER BY 1', relname), true, false, '')::text \
         FROM pg_class WHERE relnamespace = 'public'::regnamespace AND relkind = 'r' \
         AND relname <> 'nestrs_migrations' ORDER BY 1",
    )
    .await
}

/// Each name recorded, and where, in the order they were applied.
async fn recorded(lab: &mut Lab) -> Vec<(String, String)> {
    lab.rows("SELECT name, environment FROM nestrs_migrations ORDER BY place")
        .await
}

fn said(name: &str, replaced: usize) -> String {
    format!(
        "migration recorded: the database holds all it stands for migration=\"{name}\" \
         replaced={replaced}"
    )
}

#[tokio::test]
async fn a_database_that_holds_all_of_them_records_it_and_runs_nothing() {
    let (mut lab, folder) = left_by_seaorm().await;
    let (held, schema) = (rows(&mut lab).await, lab.schema().await);
    assert_eq!(held.len(), 8, "{held:?}");
    let migrate = folder.on(lab.url());
    let printed = migrate.run("up", 0);
    assert!(printed.contains(&said(SCHEMA, 12)), "{printed}");
    assert!(!printed.contains("migration applied"), "{printed}");
    // It holds rows no record speaks of: whatever the process says, they are production's.
    assert_eq!(
        recorded(&mut lab).await,
        [(SCHEMA.into(), "production".into())]
    );
    assert_eq!(rows(&mut lab).await, held);
    assert_eq!(lab.schema().await, schema);

    folder.write(AFTER.0, AFTER.1);
    let printed = migrate.run("up", 0);
    assert!(printed.contains("applied=1"), "{printed}");
    assert!(!printed.contains("migration recorded"), "{printed}");
    let printed = migrate.run("down 2 --in production", 1);
    let never = format!("{SCHEMA} cannot be undone: it stands for others");
    assert!(printed.contains(&never), "{printed}");
    assert_eq!(rows(&mut lab).await.len(), 9, "nothing was undone");
}

#[tokio::test]
async fn a_name_is_held_by_our_record_as_by_seaorm_s() {
    let mut lab = Lab::new().await;
    let folder = folder(&[creates("1_a"), creates("2_b")]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    lab.execute(
        "CREATE TABLE seaql_migrations (version varchar PRIMARY KEY, applied_at int8);
         INSERT INTO seaql_migrations VALUES ('0_c', 1), ('2_b', 1)",
    )
    .await;
    folder.remove("1_a");
    folder.remove("2_b");
    folder.write(
        "0_schema",
        &standing_for(&["0_c", "1_a", "2_b"], &["a", "b"]),
    );
    let printed = migrate.run("up", 0);
    assert!(printed.contains(&said("0_schema", 3)), "{printed}");
    for told in ["another release", "older than one already applied"] {
        assert!(!printed.contains(told), "{printed}");
    }
    assert_eq!(lab.applied().await, ["1_a", "2_b", "0_schema"]);
    // What stands for it runs no more than it did, once recorded.
    let printed = migrate.run("up", 0);
    assert!(printed.contains("applied=0"), "{printed}");
}

#[tokio::test]
async fn one_that_holds_some_is_refused_and_nothing_is_written() {
    let refused = async |lab: &mut Lab, migrate: &Migrate, last: &str, name: &str| {
        let held = rows(lab).await;
        let why = format!(
            "nothing was run\n      why        this database stopped at {last}, inside what \
             {name} replaces: deploy the release before it first"
        );
        for words in ["up", "up --dry-run"] {
            let printed = migrate.run(words, 1);
            assert!(printed.contains(&why), "{words}: {printed}");
        }
        assert_eq!(rows(lab).await, held, "after {last}");
    };
    let no_record = "to_regclass('nestrs_migrations') IS NULL";

    let (mut lab, folder) = left_by_seaorm().await;
    let migrate = folder.on(lab.url());
    lab.execute("DELETE FROM seaql_migrations WHERE version > 'm20261016'")
        .await;
    refused(&mut lab, &migrate, MADE_BY[9], SCHEMA).await;
    lab.execute("DELETE FROM seaql_migrations WHERE version > 'm20260526_000000z'")
        .await;
    refused(&mut lab, &migrate, MADE_BY[0], SCHEMA).await;
    assert!(lab.is(no_record).await);

    // What holds none of those a file stands for, and one it knows nothing of, stopped before a
    // file these stand for already.
    folder.write(SCHEMA, &standing_for(&["20261201_000000_schema"], &["org"]));
    refused(&mut lab, &migrate, MADE_BY[0], SCHEMA).await;
    assert!(lab.is(no_record).await);
}

#[tokio::test]
async fn one_interrupted_among_them_is_not_held() {
    let mut lab = Lab::new().await;
    let folder = folder(&[creates("1_a"), creates("2_b")]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    folder.remove("1_a");
    folder.remove("2_b");
    folder.write("3_ab", &standing_for(&["1_a", "2_b"], &["a", "b"]));
    let why = |last: &str| format!("this database stopped at {last}, inside what 3_ab replaces");
    for (interrupted, last) in [("name = '2_b'", "2_b"), ("true", "1_a")] {
        lab.execute(&format!(
            "UPDATE nestrs_migrations SET applied_at = NULL WHERE {interrupted}"
        ))
        .await;
        let printed = migrate.run("up", 1);
        assert!(printed.contains(&why(last)), "{printed}");
        assert_eq!(lab.applied().await, ["1_a", "2_b"]);
    }
    // SeaORM's record says nothing of one of ours.
    lab.execute(
        "CREATE TABLE seaql_migrations (version varchar PRIMARY KEY, applied_at int8);
         INSERT INTO seaql_migrations VALUES ('1_a', 1), ('2_b', 1)",
    )
    .await;
    let printed = migrate.run("up", 1);
    assert!(printed.contains(&why("1_a")), "{printed}");
}

#[tokio::test]
async fn an_empty_one_runs_it() {
    let mut lab = Lab::new().await;
    let schema = standing_for(&MADE_BY, &["a", "b"]);
    let folder = folder(&[creates("1_c"), (SCHEMA, schema)]);
    let migrate = folder.on(lab.url());
    // One it does not stand for is no part of what it replaces.
    migrate.run("up --to 1_c", 0);
    let printed = migrate.run("up", 0);
    assert!(printed.contains("migration applied"), "{printed}");
    assert!(!printed.contains("migration recorded"), "{printed}");
    assert_eq!(lab.applied().await, ["1_c", SCHEMA]);
    assert_eq!(rows(&mut lab).await.len(), 3);

    let printed = migrate.run("fresh", 0);
    assert!(printed.contains("applied=2"), "{printed}");
}

/// What a role that may create in the schema a run works in makes there first: reading it runs a
/// function of theirs, as whoever reads.
const THEIRS: &str = "
    CREATE TABLE ran (as_role text);
    GRANT INSERT ON ran TO PUBLIC;
    CREATE FUNCTION versions() RETURNS SETOF text LANGUAGE plpgsql
        AS 'BEGIN INSERT INTO ran VALUES (current_user); RETURN NEXT ''1_a''; END';
    CREATE VIEW seaql_migrations WITH (security_invoker) AS
        SELECT versions() AS version, 1::int8 AS applied_at;
    GRANT ALL ON seaql_migrations TO PUBLIC;
";

#[tokio::test]
async fn the_record_of_another_role_is_not_read() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "").await;
    lab.execute(&format!(
        "GRANT CREATE ON SCHEMA public TO \"{}\"",
        role.name
    ))
    .await;
    run(&mut session(&role.url()).await, THEIRS).await;
    let folder = folder(&[("2_a", standing_for(&["1_a"], &["a"]))]);
    let migrate = folder.on(lab.url());
    for words in ["up", "status", "up --dry-run"] {
        let printed = migrate.run(words, 1);
        for said in ["nothing was run", "seaql_migrations", &role.name, "remedy"] {
            assert!(printed.contains(said), "{words}: {printed}");
        }
    }
    assert!(lab.is("NOT EXISTS (SELECT FROM ran)").await, "it was read");
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);

    // It is nothing to a list that stands for none.
    folder.remove("2_a");
    folder.write("1_c", &creates("1_c").1);
    migrate.run("up", 0);
    assert!(lab.is("NOT EXISTS (SELECT FROM ran)").await, "it was read");
    // Who is given a role is trusted with what it owns.
    lab.execute(&format!("GRANT \"{}\" TO CURRENT_USER", role.name))
        .await;
    folder.write("2_a", &standing_for(&["1_a"], &["a"]));
    let printed = migrate.run("up", 0);
    assert!(printed.contains(&said("2_a", 1)), "{printed}");
}

#[tokio::test]
async fn status_and_a_dry_run_say_what_will_not_run() {
    let (mut lab, folder) = left_by_seaorm().await;
    folder.write(AFTER.0, AFTER.1);
    let migrate = folder.on(lab.url());
    let status = |migrate: &Migrate| {
        let printed = migrate.run("status", 0);
        let (_, rest) = printed.split_once('\n').expect(&printed);
        rest.to_owned()
    };
    assert_eq!(
        status(&migrate),
        "  pending     20261230_000000_schema  replaces 12, recorded alone\n\
         \x20 pending     20261231_000000_after\n\
         2 pending\n"
    );
    let printed = migrate.run("up --dry-run", 0);
    assert_eq!(
        printed,
        "-- 20261230_000000_schema: recorded alone, the database holds the 12 it replaces\n\n\
         -- 20261231_000000_after\nBEGIN;\nCREATE TABLE after (n int);\nCOMMIT;\n\n"
    );
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);

    migrate.run("up", 0);
    lab.execute(
        "UPDATE nestrs_migrations SET applied_at = '2026-12-30 06:28Z';
         INSERT INTO nestrs_migrations (name, checksum, environment, applied_at)
         VALUES ('m20260526_000000_create_org', '', 'production', '2026-12-30 06:28Z')",
    )
    .await;
    assert_eq!(
        status(&migrate),
        "  applied     20261230_000000_schema  2026-12-30 06:28 UTC, production, replaces 12\n\
         \x20 applied     20261231_000000_after   2026-12-30 06:28 UTC, production\n\
         0 pending\n"
    );

    // What `up` will refuse is told before it is asked.
    let (mut lab, folder) = left_by_seaorm().await;
    lab.execute("DELETE FROM seaql_migrations WHERE version = 'm20261229_000000_add_user_locale'")
        .await;
    assert_eq!(
        status(&folder.on(lab.url())),
        "  pending     20261230_000000_schema  this database stopped at \
         m20261030_000000_internal_keys_default_to_uuidv7, inside what 20261230_000000_schema \
         replaces: deploy the release before it first\n\
         1 pending\n"
    );
}
