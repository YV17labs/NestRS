//! Covers `src/templates/migration.rs`: the generated `migrate` binary, run on a
//! database of the test's own, does everything it is asked and exits 0, or
//! touches nothing and exits 1.

use nest_rs_config::{Environment, var_name};
use nest_rs_seaorm::sea_orm::{ConnectionTrait, Statement};
use nest_rs_testing::EphemeralDatabase;
use sea_orm_migration::{MigrationTrait, MigratorTrait};

use crate::generated::{cargo, nestrs, patch_to_working_tree};

/// Lists nothing: the binary under test migrates the database.
struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

#[tokio::test]
async fn the_generated_migrate_binary_does_what_was_asked_or_nothing() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    for migration in ["create_posts", "create_tags"] {
        nestrs(&workspace, &["g", "migration", migration], &[]);
    }
    patch_to_working_tree(&workspace);

    // Cargo tells no scaffold's `migrations` crate from another's in the target
    // directory they share: a profile of its own keeps this one's binary apart.
    let own = "profile.dev.package.migrations.opt-level=1";
    let command = ["run", "-q", "--config", own, "--bin", "migrate", "--"];
    let migrate = |words: &[&str], environment: &str, url: &str| {
        let output = cargo(
            &workspace,
            &[&command, words].concat(),
            &[
                (Environment::var_name().as_str(), environment),
                (var_name("seaorm", "URL").as_str(), url),
                ("RUST_LOG", "info"),
            ],
        )
        .expect("cargo runs");
        (
            output.status.code(),
            String::from_utf8_lossy_owned(output.stdout),
            String::from_utf8_lossy_owned(output.stderr),
        )
    };

    // First, so the build ends before the database opens, whose reaper drops one
    // older than five minutes.
    for (words, refusal) in [
        (&["upp"][..], "nothing was run"),
        (&["up", "3"], "nothing was run"),
        (&["fresh"], "migrate fresh --in production"),
    ] {
        let (code, stdout, stderr) = migrate(words, "production", "postgres://127.0.0.1:1/acme");
        assert_eq!(code, Some(1), "{words:?}: {stderr}");
        assert!(stderr.contains(refusal), "{words:?}: {stderr}");
        assert!(!stdout.contains("connecting"), "{words:?}: {stdout}");
    }

    let database = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own");
    let connection = database.connection();
    let tables = async || {
        let backend = connection.get_database_backend();
        let query = Statement::from_string(
            backend,
            "SELECT FROM pg_tables WHERE tablename IN ('post', 'tag')",
        );
        let rows = connection.query_all_raw(query).await;
        rows.expect("the tables are read").len()
    };

    for (words, environment, code, left) in [
        (&["up"][..], "production", 0, 2),
        (&["status"], "production", 0, 2),
        (&["down", "3"], "production", 1, 2),
        (&["down"], "production", 0, 1),
        (&["fresh", "--in", "production"], "production", 0, 2),
        (&["reset", "--in", "production"], "production", 0, 0),
        (&["down"], "production", 1, 0),
        (&["fresh"], "development", 0, 2),
        (&["refresh"], "development", 0, 2),
    ] {
        let (exited, _, stderr) = migrate(words, environment, database.url());
        assert_eq!(exited, Some(code), "{words:?}: {stderr}");
        assert_eq!(tables().await, left, "{words:?}: {stderr}");
    }

    // SeaORM refuses to go on from a migration the binary does not hold.
    connection
        .execute_unprepared("INSERT INTO seaql_migrations VALUES ('m20200101_000000_gone', 0)")
        .await
        .expect("the migration is recorded");
    let (exited, _, stderr) = migrate(&["up"], "production", database.url());
    assert_eq!(exited, Some(1), "{stderr}");
}
