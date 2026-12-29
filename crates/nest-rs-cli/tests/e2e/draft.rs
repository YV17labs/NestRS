//! `nestrs g migration` over a workspace whose migrations are files of SQL: what it drafts from the
//! entities is applied, and a field added to one is drafted after it.

use std::fs;
use std::path::Path;

use nest_rs_config::var_name;
use nest_rs_seaorm::sea_orm::{ConnectionTrait, Statement};
use nest_rs_testing::EphemeralDatabase;
use sea_orm_migration::{MigrationTrait, MigratorTrait};

use crate::generated::{cargo, nestrs, repo, target_of};

/// Lists nothing: the workspace under test migrates the database.
struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

/// Its version is its own: cargo tells no workspace's `migrations` crate from another's in the
/// target directory they share.
fn manifest() -> String {
    let crates = repo().join("crates");
    let crates = crates.display();
    format!(
        r#"[workspace]
resolver = "3"
members = ["crates/*", "apps/*"]

[workspace.package]
version = "0.1.0-draft"
edition = "2024"

[workspace.dependencies]
nest-rs-core = {{ path = "{crates}/nest-rs-core" }}
nest-rs-database = {{ path = "{crates}/nest-rs-database", features = ["postgres"] }}
nest-rs-orm = {{ path = "{crates}/nest-rs-orm" }}
nest-rs-orm-macros = {{ path = "{crates}/nest-rs-orm-macros" }}
"#
    )
}

const POST: &str = "\
#![allow(dead_code)]

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    id: i64,
    title: String,
}
";

const MIGRATE: &str = "\
#[nest_rs_core::main]
async fn main() -> std::process::ExitCode {
    nest_rs_orm::__private::migrate(migrations::MIGRATIONS).await
}
";

const DRAFT: &str = "\
use features as _;

#[nest_rs_core::main]
async fn main() -> std::process::ExitCode {
    nest_rs_orm::__private::draft(migrations::MIGRATIONS).await
}
";

const LIB: &str = "\
use nest_rs_orm::__private::{Migration, migrations};

pub const MIGRATIONS: &[Migration] = migrations![];
";

fn write(root: &Path) {
    let package = |name: &str, dependencies: &str| {
        format!(
            "[package]\nname = \"{name}\"\nversion.workspace = true\nedition.workspace = true\n\
             default-run = \"{name}\"\n\n[dependencies]\nnest-rs-core.workspace = true\n\
             nest-rs-orm.workspace = true\n{dependencies}"
        )
    };
    let entities = "nest-rs-database.workspace = true\nnest-rs-orm-macros.workspace = true\n";
    let links =
        "features = { path = \"../features\" }\nmigrations = { path = \"../migrations\" }\n";
    let features = package("features", entities).replace("default-run = \"features\"\n", "");
    let files = [
        ("Cargo.toml", manifest()),
        ("apps/api/Cargo.toml", package("api", "")),
        ("apps/api/src/main.rs", "fn main() {}\n".into()),
        ("crates/features/Cargo.toml", features),
        ("crates/features/src/lib.rs", POST.into()),
        ("crates/migrations/Cargo.toml", package("migrations", "")),
        ("crates/migrations/src/lib.rs", LIB.into()),
        ("crates/migrations/src/main.rs", MIGRATE.into()),
        ("crates/seed/Cargo.toml", package("seed", links)),
        ("crates/seed/src/main.rs", "fn main() {}\n".into()),
        ("crates/seed/src/bin/draft.rs", DRAFT.into()),
    ];
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("it is made");
        fs::write(path, text).expect("it is written");
    }
    fs::copy(repo().join("Cargo.lock"), root.join("Cargo.lock")).expect("the same versions");
}

#[tokio::test]
async fn a_schema_is_drafted_applied_and_drafted_again_as_its_entities_change() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let root = dir.path();
    write(root);
    // First, so the build ends before the database opens, whose reaper drops one older than five
    // minutes.
    let built = cargo(root, &["build", "--workspace"], &[]).expect("cargo runs");
    let said = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{said}");

    let database = EphemeralDatabase::create::<NoMigrations>().await;
    let database = database.expect("a database of the test's own");
    let connection = database.connection();
    let url = var_name("database", "URL");
    let env = [(url.as_str(), database.url())];
    let columns = async || {
        let query = "SELECT string_agg(column_name, ', ' ORDER BY ordinal_position) \
                     FROM information_schema.columns WHERE table_name = 'post'";
        let query = Statement::from_string(connection.get_database_backend(), query);
        let row = connection.query_one_raw(query).await.expect("it is read");
        let row = row.expect("one row");
        row.try_get_by_index::<Option<String>>(0).expect("a text")
    };
    let draft = |name: &str| {
        let (target, _lock) = target_of(root).expect("the lock");
        let target = target.to_str().expect("a path");
        let env = [&env[..], &[("CARGO_TARGET_DIR", target)]].concat();
        nestrs(root, &["g", "migration", name], &env)
    };
    let up = || {
        let output = cargo(root, &["run", "-q", "-p", "migrations", "--", "up"], &env);
        let output = output.expect("cargo runs");
        let said = String::from_utf8_lossy_owned(output.stderr);
        assert!(output.status.success(), "{said}");
    };

    let said = draft("create_post");
    assert!(
        said.starts_with("Post: no table \"post\" in schema public; created\n"),
        "{said}"
    );
    // The workspace's own database is only what the scratch one is made beside.
    assert_eq!(columns().await, None);
    up();
    assert_eq!(columns().await.as_deref(), Some("id, title"));

    let entity = POST.replace("String,\n", "String,\n    slug: Option<String>,\n");
    fs::write(root.join("crates/features/src/lib.rs"), entity).expect("it is written");
    let said = draft("add_slug");
    assert!(
        said.starts_with("Post.slug: no column \"slug\"; added as text, may be null\n"),
        "{said}"
    );
    up();
    assert_eq!(columns().await.as_deref(), Some("id, title, slug"));

    let said = draft("nothing");
    assert!(
        said.starts_with("The entities and the migrations agree"),
        "{said}"
    );
}
