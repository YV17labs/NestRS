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

/// Each name recorded, and by which file it was replaced, once applied.
async fn recorded(lab: &mut Lab) -> Vec<(String, Option<String>)> {
    lab.rows(
        "SELECT name, replaced_by FROM nestrs_migrations WHERE applied_at IS NOT NULL ORDER BY name",
    )
    .await
}

/// `names` as [`recorded`] reads them, once `by` replaced them.
fn replaced(names: &[&str], by: &str) -> Vec<(String, Option<String>)> {
    let names = names.iter();
    names
        .map(|name| ((*name).into(), Some(by.into())))
        .collect()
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
    assert!(printed.contains("applied=1 "), "{printed}");
    // It holds rows no record speaks of: whatever the process says, they are production's.
    assert!(
        lab.is("(SELECT count(*) FROM nestrs_migrations WHERE environment = 'production') = 13")
            .await
    );
    let mut held_now = replaced(&MADE_BY, SCHEMA);
    held_now.insert(0, (SCHEMA.into(), None));
    assert_eq!(recorded(&mut lab).await, held_now);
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
    let mut held = replaced(&["0_c", "1_a", "2_b"], "0_schema");
    held.insert(1, ("0_schema".into(), None));
    assert_eq!(recorded(&mut lab).await, held);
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
    // One is missing between two.
    lab.execute("DELETE FROM seaql_migrations WHERE version = 'm20260609_000000_create_post'")
        .await;
    let printed = migrate.run("up", 1);
    let why = format!(
        "this database holds {} and not {}, inside what {SCHEMA} replaces",
        MADE_BY[9], MADE_BY[2]
    );
    assert!(printed.contains(&why), "{printed}");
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

#[tokio::test]
async fn a_database_seaorm_took_further_is_refused() {
    let (mut lab, folder) = left_by_seaorm().await;
    let migrate = folder.on(lab.url());
    lab.execute("INSERT INTO seaql_migrations VALUES ('m20270101_000000_ahead', 1)")
        .await;
    for words in ["up", "up --dry-run"] {
        let printed = migrate.run(words, 1);
        let why = format!(
            "nothing was run\n      why        `seaql_migrations` lists m20270101_000000_ahead, \
             which {SCHEMA} does not replace and no file here knows: squash the list of the \
             release that applied it"
        );
        assert!(printed.contains(&why), "{words}: {printed}");
    }
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);

    // A file here that has it is one to run or to record, not a stranger.
    folder.write("m20270101_000000_ahead", &creates("1_a").1);
    let printed = migrate.run("up", 0);
    assert!(printed.contains(&said(SCHEMA, 12)), "{printed}");
}

#[tokio::test]
async fn a_release_before_runs_none_of_what_a_file_replaced() {
    let old = folder(&[creates("1_a"), creates("2_b")]);
    let two = standing_for(&["1_a", "2_b"], &["a", "b"]);
    let new = folder(&[("3_ab", two.clone()), creates("4_c")]);
    let again = standing_for(&["1_a", "2_b", "3_ab", "4_c"], &["a", "b", "c"]);
    let again = folder(&[("5_abc", again)]);
    let nothing_to_run = |migrate: &Migrate| {
        let printed = migrate.run("up", 0);
        assert!(printed.contains("applied=0 "), "{printed}");
        assert_eq!(migrate.run("up --dry-run", 0), "");
        printed
    };

    // Made by the file, or by what it replaces.
    for made_by in [&new, &old] {
        let mut lab = Lab::new().await;
        made_by.on(lab.url()).run("up", 0);
        let migrate = new.on(lab.url());
        migrate.run("up", 0);
        let mut held = replaced(&["1_a", "2_b"], "3_ab");
        held.extend([("3_ab".into(), None), ("4_c".into(), None)]);
        assert_eq!(recorded(&mut lab).await, held);
        assert!(!nothing_to_run(&migrate).contains("another release"));

        let before = old.on(lab.url());
        let printed = nothing_to_run(&before);
        assert!(printed.contains("names=\"3_ab, 4_c\""), "{printed}");
        let printed = before.run("status", 0);
        assert!(printed.contains(", replaced by 3_ab\n"), "{printed}");
        // Neither side counts one of them among what it undoes.
        let printed = before.run("down 2", 1);
        assert!(printed.contains("4_c was applied by another"), "{printed}");
        let printed = migrate.run("down 3", 1);
        let two = "down 3 asked, and 2 are applied";
        assert!(printed.contains(two), "{printed}");

        // Squashed once more, none of them is another release's.
        let last = again.on(lab.url());
        assert!(last.run("up", 0).contains(&said("5_abc", 4)));
        let mut held = replaced(&["1_a", "2_b", "3_ab", "4_c"], "5_abc");
        held.push(("5_abc".into(), None));
        assert_eq!(recorded(&mut lab).await, held);
        assert!(!nothing_to_run(&last).contains("another release"));
        assert!(!last.run("status", 0).contains("unknown"));
        nothing_to_run(&before);
        nothing_to_run(&migrate);
    }
    let lab = Lab::new().await;
    again.on(lab.url()).run("up", 0);
    nothing_to_run(&old.on(lab.url()));
    nothing_to_run(&new.on(lab.url()));
}

#[tokio::test]
async fn a_release_before_waits_for_the_file_cut_in_the_middle() {
    let mut lab = Lab::new().await;
    let broken = "-- outside a transaction\n-- replaces 1_a\n-- replaces 2_b\n\nSELECT 1/0;\n\
                  \n\n-- cannot be undone: it stands for others\n";
    let new = folder(&[("3_ab", broken.to_owned())]);
    new.on(lab.url()).run("up", 1);
    assert_eq!(recorded(&mut lab).await, []);

    // One that runs outside a transaction is taken again where it is its own that was cut.
    let outside = "-- outside a transaction\nCREATE TABLE a (n int);\n\n-- down\nDROP TABLE a;\n";
    let old = folder(&[("1_a", outside.to_owned()), creates("2_b")]);
    let printed = old.on(lab.url()).run("up", 1);
    let why = "nothing was run\n      why        3_ab, which replaces 1_a, was interrupted: run \
               the release that holds it";
    assert!(printed.contains(why), "{printed}");

    new.write("3_ab", &broken.replace("SELECT 1/0", "SELECT 1"));
    new.on(lab.url()).run("up", 0);
    let mut held = replaced(&["1_a", "2_b"], "3_ab");
    held.push(("3_ab".into(), None));
    assert_eq!(recorded(&mut lab).await, held);
}

#[tokio::test]
async fn a_seaorm_record_of_no_version_is_named() {
    let mut lab = Lab::new().await;
    let folder = folder(&[("2_a", standing_for(&["1_a"], &["a"]))]);
    let migrate = folder.on(lab.url());
    for made in [
        "CREATE TABLE seaql_migrations (name text); INSERT INTO seaql_migrations VALUES ('1_a')",
        "DROP TABLE seaql_migrations; CREATE TABLE seaql_migrations (version varchar);
         INSERT INTO seaql_migrations VALUES ('1_a'), (NULL)",
    ] {
        lab.execute(made).await;
        let printed = migrate.run("up", 1);
        let why = "nothing was run\n      why        `seaql_migrations` holds a row of no \
                   `version`: it is not as SeaORM keeps it";
        assert!(printed.contains(why), "{printed}");
    }
}

#[tokio::test]
async fn once_recorded_it_reads_seaorm_no_more() {
    let (mut lab, folder) = left_by_seaorm().await;
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    // Another role's, or one it cannot read, refuses who reads it.
    lab.execute("ALTER TABLE seaql_migrations DROP COLUMN version")
        .await;
    for words in ["up", "status", "up --dry-run"] {
        migrate.run(words, 0);
    }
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
    lab.execute("UPDATE nestrs_migrations SET applied_at = '2026-12-30 06:28Z'")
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
