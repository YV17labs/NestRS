//! Covers `src/templates/migration.rs`: the generated `migrate` binary, run on a
//! database of the test's own, empties no deployed one its command does not name,
//! and undoes the migrations it is asked to or none.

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
async fn the_generated_migrate_binary_empties_no_deployed_database_unasked() {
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
    let migrate = |words: &str, environment: &str, url: &str| {
        let words: Vec<&str> = words.split(' ').collect();
        let env = [
            (Environment::var_name(), environment),
            (var_name("seaorm", "URL"), url),
        ];
        let env = env.each_ref().map(|(name, value)| (name.as_str(), *value));
        let output = cargo(&workspace, &[&command, &words[..]].concat(), &env);
        let output = output.expect("cargo runs");
        let stderr = String::from_utf8_lossy_owned(output.stderr);
        (output.status.success(), stderr)
    };

    // First, so the build ends before the database opens, whose reaper drops one
    // older than five minutes. Nothing listens there: a refusal opens no connection.
    let (_, refused) = migrate("fresh", "", "postgres://127.0.0.1:1/acme");
    assert!(
        refused.contains("migrate fresh --in production"),
        "{refused}"
    );

    let database = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own");
    let connection = database.connection();
    let tables = async || {
        let query = Statement::from_string(
            connection.get_database_backend(),
            "SELECT FROM pg_tables WHERE tablename IN ('post', 'tag')",
        );
        let rows = connection.query_all_raw(query).await;
        rows.expect("the tables are read").len()
    };

    for (words, environment, done, left) in [
        ("up", "production", true, 2),
        ("refresh", "staging", false, 2),
        ("reset", "production", false, 2),
        ("reset --in staging", "production", false, 2),
        ("reset --in production", "development", false, 2),
        ("down 3", "production", false, 2),
        ("down", "production", true, 1),
        ("down", "production", true, 0),
        ("fresh --in production", "production", true, 2),
        ("reset", "development", true, 0),
        ("fresh", "test", true, 2),
    ] {
        let (exited, stderr) = migrate(words, environment, database.url());
        assert_eq!(exited, done, "{words}: {stderr}");
        assert_eq!(tables().await, left, "{words}: {stderr}");
    }
}
