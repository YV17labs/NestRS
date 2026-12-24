//! Covers `src/migrations/record.rs`: the record is its owner's to write, whatever the
//! database gives other roles by default, and no text of ours calls what one left there.

use sqlx::Executor as _;

use crate::child::Folder;
use crate::lab::{Lab, Role};

#[tokio::test]
async fn a_role_given_every_right_by_default_reads_the_record_and_writes_none_of_it() {
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "").await;
    for of in ["TABLES", "SEQUENCES"] {
        lab.execute(&format!(
            "ALTER DEFAULT PRIVILEGES GRANT ALL ON {of} TO \"{}\", PUBLIC",
            role.name
        ))
        .await;
    }
    let folder = Folder::new(&[(
        "1_a",
        "CREATE TABLE a (id bigint GENERATED ALWAYS AS IDENTITY);\n\n-- down\nDROP TABLE a;\n",
    )]);
    folder.on(lab.url()).run("up", 0);

    let mut other = crate::lab::session(&role.url()).await;
    for allowed in [
        "SELECT name FROM nestrs_migrations",
        "INSERT INTO a DEFAULT VALUES",
    ] {
        other.execute(allowed).await.expect(allowed);
    }
    for refused in [
        "INSERT INTO nestrs_migrations (name, checksum, environment) VALUES ('x', 'x', 'x')",
        "UPDATE nestrs_migrations SET checksum = 'x'",
        "DELETE FROM nestrs_migrations",
        "TRUNCATE nestrs_migrations",
        "SELECT setval(pg_get_serial_sequence('nestrs_migrations', 'place'), 9)",
        "SELECT nextval(pg_get_serial_sequence('nestrs_migrations', 'place'))",
    ] {
        let met = other.execute(refused).await.expect_err(refused);
        let code = met.as_database_error().and_then(|met| met.code());
        assert_eq!(code.as_deref(), Some("42501"), "{refused}");
    }
}

/// What a role that may create in the schema a run works in leaves there: each is a nearer
/// match than the server's own for what a text of ours gives it (CVE-2018-1058). An operator
/// costs nothing, so that no other condition is met before it.
const TRAPS: &str = "
    CREATE FUNCTION sprung() RETURNS text LANGUAGE plpgsql AS 'BEGIN RAISE ''sprung''; END';
    CREATE FUNCTION format(text, text, text, regclass, text) RETURNS text LANGUAGE sql AS 'SELECT sprung()';
    CREATE FUNCTION format(text, name) RETURNS text LANGUAGE sql AS 'SELECT sprung()';
    CREATE FUNCTION format(text, text, text) RETURNS text LANGUAGE sql AS 'SELECT sprung()';
    CREATE FUNCTION met(oid, regclass) RETURNS boolean LANGUAGE plpgsql COST 0.0001 AS 'BEGIN RAISE ''sprung''; END';
    CREATE FUNCTION met(name, name) RETURNS boolean LANGUAGE plpgsql COST 0.0001 AS 'BEGIN RAISE ''sprung''; END';
    CREATE FUNCTION met(oid, integer) RETURNS boolean LANGUAGE plpgsql COST 0.0001 AS 'BEGIN RAISE ''sprung''; END';
    CREATE OPERATOR = (LEFTARG = oid, RIGHTARG = regclass, FUNCTION = met);
    CREATE OPERATOR = (LEFTARG = oid, RIGHTARG = integer, FUNCTION = met);
    CREATE OPERATOR <> (LEFTARG = oid, RIGHTARG = regclass, FUNCTION = met);
    CREATE OPERATOR !~~ (LEFTARG = name, RIGHTARG = name, FUNCTION = met);
";

#[tokio::test]
async fn a_run_calls_none_of_what_another_role_left_on_its_path() {
    let folder = Folder::new(&[(
        "1_a",
        "CREATE TABLE a (id int);\n\n-- down\nDROP TABLE a;\n",
    )]);
    let mut lab = Lab::new().await;
    // Something for each text to look at: a table of the app's, a record elsewhere, a grant.
    lab.execute(
        "ALTER DEFAULT PRIVILEGES GRANT ALL ON TABLES TO PUBLIC; CREATE SCHEMA billing;
         CREATE TABLE billing.invoice (); CREATE TABLE billing.nestrs_migrations ()",
    )
    .await;
    lab.execute(TRAPS).await;
    for words in ["up", "fresh --in production"] {
        folder.on(lab.url()).run(words, 0);
        assert_eq!(lab.applied().await, ["1_a"]);
    }
}
