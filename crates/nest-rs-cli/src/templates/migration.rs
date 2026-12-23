//! **Migration** templates — the `migrations` + `seed` crates every workspace
//! ships, and the SeaORM migration `g migration` and `g resource` write into
//! them.
//!
//! [`MIGRATION`] creates a table: the columns an entity declares, or, for a
//! table none declares, a starting point with the house columns
//! (`created_at`/`updated_at`/`deleted_at`); the generator also registers it in
//! `lib.rs` and regenerates `migrator.rs`. `nestrs new` scaffolds both crates
//! because `db.just` names them in every recipe.

pub(crate) const CRATE_CARGO: &str = r#"[package]
name = "migrations"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish = false

[dependencies]
anyhow.workspace = true
nest-rs.workspace = true
sea-orm.workspace = true
sea-orm-migration.workspace = true
"#;

// `lib.rs` and `migrator.rs` are derived from the migration module list
// (`render_lib` / `render_migrator` in the generator).

/// The `migrations` crate's `clippy.toml`, which replaces the workspace's for this
/// crate alone: clippy reads the nearest file upwards, so raw DDL needs no `#[expect]`.
pub(crate) const CRATE_CLIPPY: &str = r#"# Empty on purpose: this replaces the workspace's `clippy.toml` for this crate. A
# migration is DDL an operator runs, no request's value reaches it, and a default
# such as `uuidv7()` has no typed builder, so raw SQL stays its own to write.
"#;

/// The binary behind every `nestrs run db <verb>`. `connect_from_env` resolves
/// `<PREFIX>_SEAORM__*` through the same `.env` cascade the apps use, and what
/// the server refuses is said as a `RepoError`, never by the value its message
/// quotes.
pub(crate) const CRATE_BIN: &str = r#"use anyhow::{Context, Result, bail};
use migrations::Migrator;
use nest_rs::config::Environment;
use nest_rs::core::logging::{LogSettings, install_console};
use nest_rs::seaorm::RepoError;
use sea_orm_migration::MigratorTrait;

#[nest_rs::main]
async fn main() -> Result<()> {
    // The apps' log settings, read and refused as they are, and their console.
    install_console(&LogSettings::from_env()?);

    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let environment = Environment::from_env();
    // Refused before a connection opens: a deployed database is emptied only by a
    // command naming its environment. A process declaring none is in production.
    if let [verb @ ("fresh" | "refresh" | "reset"), named @ ..] = &words[..]
        && *named != ["--in", environment.as_str()]
        && (environment.is_deployed() || !named.is_empty())
    {
        bail!(
            "{verb} empties the database, and this process is in {0}: to go on, migrate {verb} --in {0}",
            environment.as_str()
        );
    }

    let conn = nest_rs::seaorm::connect_from_env().await?;
    let migrated = match words.first().copied() {
        Some("up") => Migrator::up(&conn, None).await,
        Some("down") => {
            let steps: u32 = match words.get(1) {
                Some(arg) => arg.parse().context("steps must be a positive integer")?,
                None => 1,
            };
            let applied = Migrator::get_applied_migrations(&conn)
                .await
                .map_err(RepoError::from)?
                .len();
            if steps as usize > applied {
                bail!("nothing was undone: down {steps} asked, {applied} applied");
            }
            Migrator::down(&conn, Some(steps)).await
        }
        Some("fresh") => Migrator::fresh(&conn).await,
        Some("refresh") => Migrator::refresh(&conn).await,
        Some("reset") => Migrator::reset(&conn).await,
        Some("status") => Migrator::status(&conn).await,
        other => bail!("usage: migrate <up|down [N]|status>, or <fresh|refresh|reset> [--in <environment>] (got {other:?})"),
    };
    migrated.map_err(RepoError::from)?;
    Ok(())
}
"#;

pub(crate) const SEED_CARGO: &str = r#"[package]
name = "seed"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
publish = false

[dependencies]
anyhow.workspace = true
nest-rs.workspace = true
sea-orm.workspace = true
"#;

/// `nestrs run db seed`. Empty, but connected.
pub(crate) const SEED_BIN: &str = r#"//! Demo/reference data, applied by `nestrs run db seed`.
//!
//! `nestrs run db reset` runs `fresh` and then this, and you will run it again
//! on a database that already has rows — so every insert here must be
//! idempotent (find-or-create, or `ON CONFLICT DO NOTHING`).

use anyhow::Result;
use nest_rs::seaorm::RepoError;

#[nest_rs::main]
async fn main() -> Result<()> {
    let conn = nest_rs::seaorm::connect_from_env().await?;
    conn.ping().await.map_err(RepoError::from)?;

    // Insert your fixtures here.
    println!("seed: nothing to insert yet");
    Ok(())
}
"#;

/// The create-table migration. Render it through the **table**'s [`Names`]
/// ([`crate::naming::migration_subject`]), never the migration's — the enum
/// reaches the DDL verbatim — with its `.col(…)` lines as `{{columns}}` and
/// its enum's variants as `{{variants}}` ([`crate::column::Table`]), and
/// `{{note}}` above the builder when what it creates is left to fill.
///
/// [`Names`]: crate::naming::Names
pub(crate) const MIGRATION: &str = r#"use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
{{note}}        manager
            .create_table(
                Table::create()
                    .table({{singular}}::Table)
                    .if_not_exists()
{{columns}}                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table({{singular}}::Table).to_owned())
            .await
    }
}

// `DeriveIden` snake-cases these into SQL: this enum writes the
// `{{table}}` table and its columns. Rename it if your entity's
// `#[sea_orm(table_name = "…")]` says otherwise — the two must agree.
#[derive(DeriveIden)]
enum {{singular}} {
    Table,
{{variants}}}
"#;

/// [`MIGRATION`]'s `{{note}}` over a table no entity declares.
pub(crate) const SKELETON_NOTE: &str =
    "        // Create-table skeleton — replace with an `alter_table` for a change.\n";
