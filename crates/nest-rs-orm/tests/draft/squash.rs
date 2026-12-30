//! Covers `src/draft/squash.rs`: what it refuses, and what it hands `pg_dump`. What it dumps is run
//! again in `nest-rs-cli`'s suite, whose command writes the file.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use crate::lab::Role;
use crate::run::Drafts;

const TABLE: &str = "CREATE TABLE post (id bigint);\n\n-- down\nDROP TABLE post;\n";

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
    let written = |name: &str, text: &str| {
        let file = path.path().join(name);
        fs::write(&file, text).expect("it is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("it runs");
    };
    // Found before a `pg_dump` of the machine, and of no version.
    written("pg_dump", "#!/bin/sh\n");
    let printed = drafts.run("schema --squash", 1);
    let why = " or later is needed on the PATH, and this one does not say which it is\n";
    assert!(printed.contains(why), "{printed}");
    assert_eq!(drafts.files(), []);

    let tool = format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && echo 'pg_dump (PostgreSQL) 99.0' && exit\n\
         printf '%s\\n' \"$@\" > {at}/words\nexport -p > {at}/env\nprintf partial\nexit 1\n"
    );
    written("pg_dump", &tool);
    let printed = drafts.run("schema --squash", 1);
    assert_eq!(
        printed,
        "ERROR nothing was written\n      why        `pg_dump` failed, and said why above\n"
    );
    assert_eq!(drafts.files(), []);
    let read = |name| fs::read_to_string(path.path().join(name)).expect("it ran");
    let (words, env) = (read("words"), read("env"));
    assert!(words.contains("--inserts\n"), "{words}");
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
