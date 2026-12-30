//! Covers `src/draft/squash.rs`: what it refuses, and what it hands `pg_dump`. What it dumps is run
//! again in `nest-rs-cli`'s suite, whose command writes the file.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use nest_rs_testing::wait_until;

use crate::lab::{Role, database_of, run, session};
use crate::run::Drafts;

const TABLE: &str = "CREATE TABLE post (id bigint);\n\n-- down\nDROP TABLE post;\n";

/// Have `folder` hold a `pg_dump` that is this script.
fn tool(folder: &Path, script: &str) {
    let file = folder.join("pg_dump");
    fs::write(&file, format!("#!/bin/sh\n{script}")).expect("it is written");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("it runs");
}

#[tokio::test]
async fn nothing_is_written_where_the_dump_fails() {
    let mut drafts = Drafts::over(&[("1_post", TABLE)]).await;
    let role = Role::new(&mut drafts.lab, "CREATEDB").await;
    let path = tempfile::tempdir().expect("a folder");
    let at = path.path().display();
    let url = nest_rs_config::var_name("database", "URL");
    drafts.process = drafts
        .process
        .clone()
        .var(url, &role.url())
        .var("PATH".into(), &format!("{at}:/bin"))
        // What the shell of a developer may hold of another database.
        .var("PGSERVICE".into(), "elsewhere")
        .var("PGSSLCRL".into(), "/elsewhere");
    // Found before a `pg_dump` of the machine, and of no version.
    tool(path.path(), "");
    let printed = drafts.run("schema --squash", 1);
    let why = " or later is needed on the PATH, and this one does not say which it is\n";
    assert!(printed.contains(why), "{printed}");
    assert_eq!(drafts.files(), []);

    let fails = format!(
        "[ \"$1\" = --version ] && echo 'pg_dump (PostgreSQL) 99.0' && exit\n\
         printf '%s\\n' \"$@\" > {at}/words\nexport -p > {at}/env\n\
         readlink /proc/$$/fd/2 > {at}/errors\nprintf partial\nexit 1\n"
    );
    tool(path.path(), &fails);
    let printed = drafts.run("schema --squash", 1);
    assert_eq!(
        printed,
        "ERROR nothing was written\n      why        `pg_dump` failed, and said why above\n"
    );
    assert_eq!(drafts.files(), []);
    let read = |name| fs::read_to_string(path.path().join(name)).expect("it ran");
    let (words, env) = (read("words"), read("env"));
    // Where this process writes its own, which the command it started has too.
    let errors = fs::read_link("/proc/self/fd/2").expect("where it writes");
    assert_eq!(Path::new(read("errors").trim_end()), errors);
    // A database of another encoding is a file of ours all the same.
    for asked in ["--inserts\n", "--encoding=UTF8\n"] {
        assert!(words.contains(asked), "{words}");
    }
    // Anyone on the machine reads the words of a process.
    for hidden in ["nestrs-e2e-role", &role.name] {
        assert!(!words.contains(hidden), "{hidden}: {words}");
        assert!(env.contains(hidden), "{hidden}: {env}");
    }
    for elsewhere in ["elsewhere", "PGSERVICE", "PGSSLCRL"] {
        assert!(!env.contains(elsewhere), "{elsewhere}: {env}");
    }
}

#[tokio::test]
async fn a_signal_ends_the_tool_it_waits_for() {
    let mut drafts = Drafts::over(&[("1_post", TABLE)]).await;
    let path = tempfile::tempdir().expect("a folder");
    let at = path.path().display();
    drafts.process = drafts
        .process
        .clone()
        .var("PATH".into(), &format!("{at}:/usr/bin:/bin"));
    for (asked, waits_in) in [
        ("its version", "true"),
        ("the dump", "[ \"$1\" != --version ]"),
    ] {
        // `cat` ends at once, or never where it reads what this process was given to read.
        let hangs = format!(
            "cat\nif {waits_in}; then echo $$ > {at}/new; mv {at}/new {at}/pid; exec sleep 600; fi\n\
             echo 'pg_dump (PostgreSQL) 99.0'\n"
        );
        tool(path.path(), &hangs);
        let running = drafts.start("schema --squash");
        let pid = path.path().join("pid");
        wait_until(Duration::from_secs(20), || pid.exists()).await;
        let tool = fs::read_to_string(&pid).expect("its id");
        running.signal("TERM");
        let printed = running.exits(143);
        assert!(printed.contains("draft stopped"), "{asked}: {printed}");
        // One no one waited for yet is `Z`.
        let ended = || {
            let state = Command::new("ps")
                .args(["-o", "stat=", "-p", tool.trim()])
                .output();
            let state = state.expect("`ps` runs").stdout;
            state.is_empty() || state.starts_with(b"Z")
        };
        wait_until(Duration::from_secs(5), ended).await;
        assert_eq!(drafts.files(), []);
        fs::remove_file(pid).expect("it was written");
    }
}

#[tokio::test]
async fn what_no_schema_says_is_named() {
    let mut drafts = Drafts::over(&[]).await;
    let role = Role::new(&mut drafts.lab, "").await;
    let name = &role.name;
    let given = format!(
        "GRANT CREATE ON DATABASE \"{}\" TO \"{name}\"; GRANT CREATE ON SCHEMA public TO \"{name}\"",
        database_of(drafts.lab.url())
    );
    drafts.lab.execute(&given).await;
    let made = "CREATE TABLE seaql_migrations (version varchar PRIMARY KEY, applied_at int8);
                INSERT INTO seaql_migrations VALUES ('m1_a', 1);
                CREATE TABLE open (id serial, n bigint GENERATED ALWAYS AS IDENTITY);
                INSERT INTO open VALUES (DEFAULT, DEFAULT), (DEFAULT, DEFAULT);
                CREATE TABLE empty (id int);
                CREATE EXTENSION citext; CREATE TABLE its (id int); INSERT INTO its VALUES (1);
                ALTER EXTENSION citext ADD TABLE its;
                CREATE TABLE shut (id int); INSERT INTO shut VALUES (1);
                ALTER TABLE shut ENABLE ROW LEVEL SECURITY, FORCE ROW LEVEL SECURITY;
                CREATE SEQUENCE unused; CREATE SEQUENCE tickets MINVALUE 0; SELECT setval('tickets', 0);
                SELECT lo_create(0)";
    run(&mut session(&role.url()).await, made).await;
    let url = nest_rs_config::var_name("database", "URL");
    drafts.process = drafts.process.clone().var(url, &role.url());
    let printed = drafts.run("schema --squash", 0);
    let (_, said) = printed.split_once('\n').expect(&printed);
    assert_eq!(
        said,
        "Left on that database: public.open (2 rows), public.shut (rows this role may not see), \
         public.tickets (at 0). If a migration wrote them, add them to the file:\n  \
         pg_dump --data-only --inserts --no-owner -t public.open -t public.shut -t public.tickets\n\
         1 large object is left out: no migration's file carries one.\n"
    );
    let files = drafts.files();
    assert!(
        files.contains(&("role.txt".into(), name.clone())),
        "{files:?}"
    );
    // One that signs in to act as another dumps as that one.
    let given = format!(
        "ALTER EXTENSION citext DROP TABLE its; REASSIGN OWNED BY \"{name}\" TO pg_monitor;
         GRANT pg_monitor TO \"{name}\"; ALTER ROLE \"{name}\" SET role = 'pg_monitor'"
    );
    drafts.lab.execute(&given).await;
    drafts.run("schema --squash", 0);
    let files = drafts.files();
    assert!(
        files.contains(&("role.txt".into(), "pg_monitor".into())),
        "{files:?}"
    );

    let large = "SELECT lo_from_bytea(0, 'a'), lo_from_bytea(0, 'b');\n\n-- down\nSELECT 1;\n";
    let listed = Drafts::over(&[("1_large", large)]).await;
    let printed = listed.run("schema --squash", 0);
    assert_eq!(
        printed,
        "2 large objects are left out: no migration's file carries one.\n"
    );
    let files = listed.files();
    assert!(!files[0].1.contains("pg_catalog.lo"), "{files:?}");
}

#[tokio::test]
async fn a_database_seaorm_did_not_make_has_nothing_to_squash() {
    let mut drafts = Drafts::over(&[]).await;
    let nothing = format!(
        "ERROR nothing was written\n      why        nothing is listed, and {} holds no \
         `seaql_migrations`: there is nothing to squash\n",
        drafts.lab.named()
    );
    assert_eq!(drafts.run("schema --squash", 1), nothing);
    let empty = "CREATE TABLE seaql_migrations (version varchar PRIMARY KEY, applied_at int8)";
    drafts.lab.execute(empty).await;
    assert_eq!(drafts.run("schema --squash", 1), nothing);

    let role = Role::new(&mut drafts.lab, "").await;
    let name = &role.name;
    let given = format!(
        "GRANT CREATE ON SCHEMA public TO \"{name}\"; ALTER TABLE seaql_migrations OWNER TO \"{name}\";
         INSERT INTO seaql_migrations VALUES ('m1_a', 1)"
    );
    drafts.lab.execute(&given).await;
    let printed = drafts.run("schema --squash", 1);
    let why = format!(
        "ERROR nothing was written\n      why        `seaql_migrations` belongs to the role \
         `{name}`, and what it holds would run as this one\n      remedy     migrate as `{name}`"
    );
    assert!(printed.starts_with(&why), "{printed}");
    assert_eq!(drafts.files(), []);
}
