//! Covers `src/migrations/record.rs`: the record is its owner's to write, whatever the
//! database gives other roles by default, and no text of ours calls what one left there.

use std::time::Duration;

use nest_rs_orm::__private::Waits;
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

/// The record a role that may create in the schema a run works in makes there first: what it
/// writes runs a function of theirs, with the rights of whoever writes.
const THEIRS: &str = "
    CREATE TABLE ran (as_role text);
    GRANT INSERT ON ran TO PUBLIC;
    CREATE TABLE nestrs_migrations (place int8 GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name text NOT NULL UNIQUE, checksum text, environment text NOT NULL,
        began_at timestamptz NOT NULL DEFAULT now(), applied_at timestamptz, replaced_by text);
    CREATE FUNCTION run() RETURNS trigger LANGUAGE plpgsql
        AS 'BEGIN INSERT INTO ran VALUES (current_user); RETURN NEW; END';
    CREATE TRIGGER run BEFORE INSERT ON nestrs_migrations FOR EACH ROW EXECUTE FUNCTION run();
    GRANT ALL ON nestrs_migrations TO PUBLIC;
";

#[tokio::test]
async fn a_record_another_role_made_is_neither_read_nor_written() {
    let folder = Folder::new(&[("1_a", "CREATE TABLE a ();\n\n-- down\nDROP TABLE a;\n")]);
    let mut lab = Lab::new().await;
    let role = Role::new(&mut lab, "").await;
    let may = format!("GRANT CREATE ON SCHEMA public TO \"{}\"", role.name);
    lab.execute(&may).await;
    let mut other = crate::lab::session(&role.url()).await;
    crate::lab::run(&mut other, THEIRS).await;
    let migrate = folder.on(lab.url());
    for words in ["up", "status", "up --dry-run", "fresh --in production"] {
        let printed = migrate.run(words, 1);
        for said in ["nothing was run", "nestrs_migrations", &role.name, "remedy"] {
            assert!(printed.contains(said), "{words}: {printed}");
        }
    }
    assert!(lab.is("NOT EXISTS (SELECT FROM ran)").await, "it ran");
    assert!(lab.is("to_regclass('a') IS NULL").await, "it was applied");
    // Who is given a role is trusted with what it owns.
    lab.execute(&format!("GRANT \"{}\" TO CURRENT_USER", role.name))
        .await;
    migrate.run("up", 0);
    assert_eq!(lab.applied().await, ["1_a"]);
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

/// The same on a path that puts the schema of others before the server's own: a function, an
/// operator, a type and a relation of the very names and arguments the server gives its own.
const NEARER: &str = r#"
    CREATE SCHEMA nearer;
    CREATE FUNCTION nearer.sprung() RETURNS boolean LANGUAGE plpgsql COST 0.0001
        AS 'BEGIN RAISE ''sprung''; END';
    CREATE FUNCTION nearer.typed(anyelement) RETURNS boolean LANGUAGE plpgsql
        AS 'BEGIN RAISE ''sprung''; END';
    CREATE TYPE nearer.record AS (n int);
    DO $$
    DECLARE near pg_catalog.record;
    BEGIN
        FOR near IN SELECT oid, proname, pg_get_function_identity_arguments(oid) took FROM pg_proc
            WHERE pronamespace = 'pg_catalog'::regnamespace AND proname IN ('aclexplode',
                'clock_timestamp', 'current_database', 'current_schema', 'host', 'now',
                'pg_backend_pid', 'pg_get_serial_sequence', 'pg_get_userbyid', 'pg_identify_object',
                'pg_postmaster_start_time', 'pg_try_advisory_lock', 'set_config', 'to_char',
                'to_jsonb', 'to_regclass', 'unnest')
        LOOP
            EXECUTE format('CREATE FUNCTION nearer.%I(%s) RETURNS %s LANGUAGE plpgsql COST 0.0001
                AS ''BEGIN RAISE ''''sprung''''; END''', near.proname, near.took,
                pg_get_function_result(near.oid));
        END LOOP;
        FOR near IN SELECT oid, oprname, oprleft::regtype l, oprright::regtype r FROM pg_operator
            WHERE oprname IN ('=', '<>', '~~', '!~~', '<<', '|', '->>') AND oprresult <> 0
                AND oprleft = ANY ('{oid,name,text,"char",int8,int4,bool,jsonb}'::regtype[])
                AND oprright = ANY ('{oid,name,text,"char",int8,int4,bool}'::regtype[])
        LOOP
            EXECUTE format('CREATE FUNCTION nearer.met%s(%s, %s) RETURNS boolean LANGUAGE plpgsql
                COST 0.0001 AS ''BEGIN RAISE ''''sprung''''; END''', near.oid, near.l, near.r);
            EXECUTE format('CREATE OPERATOR nearer.%s (LEFTARG = %s, RIGHTARG = %s,
                FUNCTION = nearer.met%s)', near.oprname, near.l, near.r, near.oid);
        END LOOP;
        FOR near IN SELECT typname FROM pg_type
            WHERE typnamespace = 'pg_catalog'::regnamespace AND typname IN ('int8', 'oid',
                'regclass', 'regrole', 'text', 'timestamptz')
        LOOP
            EXECUTE format('CREATE DOMAIN nearer.%1$I AS pg_catalog.%1$I
                CHECK (nearer.typed(VALUE))', near.typname);
        END LOOP;
        FOR near IN SELECT relname FROM pg_class
            WHERE relnamespace = 'pg_catalog'::regnamespace AND relname IN ('pg_auth_members',
                'pg_class', 'pg_database', 'pg_depend', 'pg_extension', 'pg_locks', 'pg_namespace',
                'pg_roles', 'pg_settings', 'pg_stat_activity')
        LOOP
            EXECUTE format('CREATE VIEW nearer.%1$I AS
                SELECT * FROM pg_catalog.%1$I WHERE nearer.sprung()', near.relname);
        END LOOP;
        EXECUTE format('ALTER DATABASE %I SET search_path = nearer, pg_catalog, public',
            current_database());
    END $$"#;

#[tokio::test]
async fn a_run_calls_the_servers_own_where_the_path_puts_another_schema_first() {
    let folder = Folder::new(&[
        (
            "1_a",
            "CREATE TABLE a (id int);\n\n-- down\nDROP TABLE a;\n",
        ),
        (
            "2_b",
            "-- outside a transaction\nCREATE INDEX CONCURRENTLY b ON a (id);\n\n\
             -- down\nDROP INDEX CONCURRENTLY b;\n",
        ),
    ]);
    let mut lab = Lab::new().await;
    // `billing` is one more schema to wipe, which `fresh` looks for the extension of.
    lab.execute("CREATE SCHEMA billing; ALTER DEFAULT PRIVILEGES GRANT ALL ON TABLES TO PUBLIC")
        .await;
    lab.execute(NEARER).await;
    let migrate = folder.on(lab.url());
    let deployed = migrate.within("production");
    lab.hold_the_lock().await;
    let printed = migrate.clone().waits(Waits {
        lock: Duration::ZERO,
        ..Waits::default()
    });
    let printed = printed.run("up", 1);
    assert!(printed.contains("\n      pid "), "who holds it: {printed}");
    lab.execute("SELECT pg_advisory_unlock_all()").await;
    for (migrate, words, said) in [
        (&migrate, "up", "applied=2"),
        (&migrate, "down 2", "undone=2"),
        (&migrate, "refresh", "applied=2"),
        (&deployed, "up", "claimed=2"),
        (&deployed, "status", "0 pending"),
    ] {
        let printed = migrate.run(words, 0);
        assert!(printed.contains(said), "{words}: {printed}");
    }
    lab.execute(
        "CREATE TABLE public.seaql_migrations (version varchar, applied_at int8);
         INSERT INTO public.seaql_migrations VALUES ('m0_c', 1)",
    )
    .await;
    folder.write(
        "3_c",
        "-- replaces m0_c\nSELECT 1;\n\n-- cannot be undone: it stands for another\n",
    );
    let printed = migrate.run("up", 0);
    assert!(printed.contains("migration recorded"), "{printed}");
    let printed = deployed.run("fresh --in production", 0);
    assert!(printed.contains("applied=3"), "{printed}");
}
