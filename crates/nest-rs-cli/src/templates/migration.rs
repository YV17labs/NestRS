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

/// The binary behind every `nestrs run db <verb>`, and the one a container runs.
pub(crate) const CRATE_BIN: &str = r#"use anyhow::Result;
use migrations::Migrator;

#[nest_rs::main]
async fn main() -> Result<()> {
    nest_rs::seaorm::migrate::<Migrator>().await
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

/// The binary `g migration` runs where the migrations are files of SQL: it links the crates whose
/// entities it reads.
pub(crate) const DRAFT_BIN: &str = r#"use features as _;

#[nest_rs::main]
async fn main() -> std::process::ExitCode {
    nest_rs::orm::draft(migrations::MIGRATIONS).await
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
