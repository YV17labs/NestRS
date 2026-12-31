//! [`App`] — a workspace whose migrations are files of SQL, run as a developer runs it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use nest_rs_codegen::__private::unfinished_variable;
use nest_rs_config::var_name;
use nest_rs_testing::EphemeralDatabase;
use sea_orm_migration::{MigrationTrait, MigratorTrait};

use crate::generated::{cargo_in, repo, target_of};

/// Lists nothing: the workspace under test migrates the database.
struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

/// An empty database of the test's own.
pub(crate) async fn database() -> EphemeralDatabase {
    let database = EphemeralDatabase::create::<NoMigrations>().await;
    database.expect("a database of the test's own")
}

/// Its version is its own: cargo tells no workspace's `migrations` crate from another's in the
/// target directory they share.
fn manifest(name: &str) -> String {
    let crates = repo().join("crates");
    let crates = crates.display();
    format!(
        r#"[workspace]
resolver = "3"
members = ["crates/*", "apps/*"]

[workspace.package]
version = "0.1.0-{name}"
edition = "2024"

[workspace.dependencies]
nest-rs-core = {{ path = "{crates}/nest-rs-core" }}
nest-rs-database = {{ path = "{crates}/nest-rs-database", features = ["postgres"] }}
nest-rs-orm = {{ path = "{crates}/nest-rs-orm" }}
nest-rs-orm-macros = {{ path = "{crates}/nest-rs-orm-macros" }}
"#
    )
}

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

pub(crate) struct App {
    dir: tempfile::TempDir,
    target: PathBuf,
    _lock: File,
}

impl App {
    /// One declaring `entities` and listing `migrations`, built, and the only one to build until it
    /// is dropped.
    pub(crate) fn new(name: &str, entities: &str, migrations: &[(&str, &str)]) -> Self {
        let package = |name: &str, dependencies: &str| {
            format!(
                "[package]\nname = \"{name}\"\nversion.workspace = true\nedition.workspace = true\n\
                 default-run = \"{name}\"\n\n[dependencies]\nnest-rs-core.workspace = true\n\
                 nest-rs-orm.workspace = true\n{dependencies}"
            )
        };
        let macros = "nest-rs-database.workspace = true\nnest-rs-orm-macros.workspace = true\n";
        let links =
            "features = { path = \"../features\" }\nmigrations = { path = \"../migrations\" }\n";
        let library = |name: &str, dependencies: &str| {
            let default = format!("default-run = {name:?}\n");
            package(name, dependencies).replace(&default, "")
        };
        let (features, migrate) = (library("features", macros), library("migrations", ""));
        let dir = tempfile::tempdir().expect("a temp dir");
        let (target, lock) = target_of(dir.path()).expect("the lock");
        let app = Self {
            dir,
            target,
            _lock: lock,
        };
        for (path, text) in [
            ("Cargo.toml", manifest(name)),
            ("apps/api/Cargo.toml", package("api", "")),
            ("apps/api/src/main.rs", "fn main() {}\n".into()),
            ("crates/features/Cargo.toml", features),
            ("crates/features/src/lib.rs", entities.into()),
            ("crates/migrations/Cargo.toml", migrate),
            ("crates/migrations/src/bin/migrate.rs", MIGRATE.into()),
            ("crates/seed/Cargo.toml", package("seed", links)),
            ("crates/seed/src/main.rs", "fn main() {}\n".into()),
            ("crates/seed/src/bin/draft.rs", DRAFT.into()),
        ] {
            app.write(path, &text);
        }
        for (name, sql) in migrations {
            app.write(&format!("crates/migrations/sql/{name}.sql"), sql);
        }
        let names: Vec<_> = migrations.iter().map(|(name, _)| *name).collect();
        app.write("crates/migrations/src/lib.rs", &lib(&names));
        fs::copy(repo().join("Cargo.lock"), app.root().join("Cargo.lock"))
            .expect("the same versions");
        app.cargo(&["build", "--workspace"], &[]);
        app
    }

    pub(crate) fn root(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn write(&self, path: &str, text: &str) {
        let path = self.root().join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("it is made");
        fs::write(path, text).expect("it is written");
    }

    /// What `nestrs g migration <words>` says, the environment naming the database at `url`.
    pub(crate) fn g_migration(&self, words: &[&str], url: &str) -> String {
        self.g_migration_ends(words, url, 0).0
    }

    /// The same where it exits with `code`, and what it says on stderr.
    pub(crate) fn g_migration_ends(
        &self,
        words: &[&str],
        url: &str,
        code: i32,
    ) -> (String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
            .args(["g", "migration"])
            .args(words)
            .current_dir(self.root())
            .env(var_name("database", "URL"), url)
            .env("CARGO_TARGET_DIR", &self.target)
            .output()
            .expect("the command starts");
        let said = String::from_utf8_lossy_owned(output.stderr);
        assert_eq!(output.status.code(), Some(code), "{words:?}: {said}");
        (String::from_utf8_lossy_owned(output.stdout), said)
    }

    /// Each source and each file of SQL of the crate `migrations`, by its path.
    pub(crate) fn migrations(&self) -> BTreeMap<PathBuf, String> {
        let folders = ["src", "sql"].map(|name| self.root().join("crates/migrations").join(name));
        let files = folders.into_iter().filter(|folder| folder.is_dir());
        let files = files.flat_map(|folder| fs::read_dir(folder).expect("the folder"));
        let files = files.map(|file| file.expect("a file").path());
        let files = files.filter(|path| path.is_file()).map(|path| {
            let text = fs::read_to_string(&path).expect("its text");
            (path, text)
        });
        files.collect()
    }

    /// What `migrate up` says on the database at `url`.
    pub(crate) fn up(&self, url: &str) -> String {
        self.migrate(&["up"], url)
    }

    /// What `migrate <words>` says there.
    pub(crate) fn migrate(&self, words: &[&str], url: &str) -> String {
        let env = [(&*var_name("database", "URL"), url), ("RUST_LOG", "info")];
        let migrate = ["run", "-q", "-p", "migrations", "--bin", "migrate", "--"];
        self.cargo(&[&migrate, words].concat(), &env)
    }

    /// The same, compiled as `--remove` compiles it, where it exits with 1.
    pub(crate) fn migrate_unfinished(&self, words: &[&str], url: &str) -> String {
        let unfinished = unfinished_variable();
        let env = [
            (&*var_name("database", "URL"), url),
            (&unfinished, "listed"),
        ];
        let migrate = ["run", "-q", "-p", "migrations", "--bin", "migrate", "--"];
        let words = [&migrate, words].concat();
        let output = cargo_in(&self.target, self.root(), &words, &env).expect("cargo runs");
        assert_eq!(output.status.code(), Some(1), "{words:?}");
        String::from_utf8_lossy_owned(output.stdout)
    }

    fn cargo(&self, words: &[&str], env: &[(&str, &str)]) -> String {
        let output = cargo_in(&self.target, self.root(), words, env).expect("cargo runs");
        let (out, said) = (output.stdout, output.stderr);
        let [out, said] = [out, said].map(String::from_utf8_lossy_owned);
        assert!(output.status.success(), "{words:?}: {out}{said}");
        out
    }
}

/// The source that lists `names`.
pub(crate) fn lib(names: &[&str]) -> String {
    let names: Vec<_> = names.iter().map(|name| format!("{name:?}")).collect();
    let names = names.join(", ");
    format!(
        "use nest_rs_orm::__private::{{Migration, migrations}};\n\n\
         pub const MIGRATIONS: &[Migration] = migrations![{names}];\n"
    )
}

/// What the database at `url` holds but for the records, and whose it is, as `pg_dump <with>` says
/// it.
pub(crate) fn dump(url: &str, with: &str) -> String {
    let output = Command::new("pg_dump")
        .args(["--restrict-key=nestrs", with])
        .args([
            "--exclude-table=nestrs_migrations",
            "--exclude-table=seaql_migrations",
        ])
        .arg(url)
        .output()
        .expect("`pg_dump` runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}");
    String::from_utf8(output.stdout).expect("UTF-8")
}
