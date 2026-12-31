//! `nestrs g <kind> <name>` generators — scaffold a feature port, a CRUD
//! resource, or a transport adapter, then auto-wire it into the current app.
//! Shared commit/wiring steps live in [`support`].

mod adapter;
mod auth;
mod cargo;
mod draft;
mod entity;
mod feature;
mod mail;
mod migration;
mod port;
mod promotion;
mod resource;
mod squash;
mod support;
mod taken_back;

/// `nestrs new` writes the same `migrations`/`seed` crates `g migration`
/// bootstraps — one implementation, reached without opening the module.
pub(crate) use migration::{Registered, queue_db_crates};

pub(crate) use adapter::{AdapterOptions, run as run_adapter};
pub(crate) use auth::{AuthOptions, run as run_auth};
pub(crate) use draft::Answers;
pub(crate) use entity::{EntityOptions, run as run_entity};
pub(crate) use feature::{FeatureOptions, run as run_feature};
pub(crate) use mail::run as run_mail;
pub(crate) use migration::{MigrationOptions, run as run_migration};
pub(crate) use resource::{ResourceOptions, run as run_resource};
