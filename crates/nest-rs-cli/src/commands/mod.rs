//! One module per command the CLI dispatches to.
//!
//! `version` and `about` are the exception and live in [`crate::cli`]: both are
//! four `println!`s over compile-time metadata, and `about`'s tagline is shared
//! with clap's own `about =` attribute.

use std::path::PathBuf;

mod docs;
pub(crate) mod doctor;
mod generate;
mod info;
mod lint;
mod new;
mod run;
mod toolchain;
mod update;

/// Where a command reads the tree from: the explicit `-p` / `--path`, or the
/// directory the developer stands in.
#[expect(
    clippy::expect_used,
    reason = "a command with no working directory has nothing to resolve a project against"
)]
pub(crate) fn resolve_start(path: Option<PathBuf>) -> PathBuf {
    path.unwrap_or_else(|| std::env::current_dir().expect("cwd"))
}

pub(crate) use docs::{DocsOptions, run as run_docs};
pub(crate) use doctor::{DoctorOptions, run as run_doctor};
pub(crate) use generate::{
    AdapterOptions, Answers, AuthOptions, EntityOptions, FeatureOptions, MigrationOptions,
    ResourceOptions, run_adapter, run_auth, run_entity, run_feature, run_mail, run_migration,
    run_resource,
};
pub(crate) use generate::{Registered, queue_db_crates};
pub(crate) use info::{InfoOptions, run as run_info};
pub(crate) use lint::{LintOptions, run as run_lint};
pub(crate) use new::{NewOptions, run as run_new, run_cargo_check};
// The prefix-dependent renderer keys, seeded by `Renderer::new` and re-seeded by
// `--env-prefix` from the same list.
pub(crate) use new::prefix_vars;
pub(crate) use run::{RunOptions, run as run_task};
pub(crate) use update::{UpdateOptions, run as run_update};
