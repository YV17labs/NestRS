//! **Resource** templates — a DB-backed CRUD slice (`g resource`).
//!
//! An `#[expose]` entity, a `CrudService`, and a `#[crud]` HTTP controller
//! behind the app's guards — the `demo/crates/features/src/orgs/` shape.
//!
//! **The guards are load-bearing**: `Repo` filters every read by the ambient
//! `Ability`, which only an `AbilityGuard` installs, so an unguarded DB-backed
//! controller answers 500 on every route. `g resource` bootstraps `g auth`.

pub(crate) const MOD: &str = r#"mod entity;
mod module;
mod service;

pub mod http;

pub use entity::*;
pub use module::{{module}};
pub use service::{{service}};

pub use http::{{http_module}};
"#;

pub(crate) const ENTITY: &str = r#"use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

// `soft_delete` + `timestamps` match the three columns this table's migration
// creates, and the `users/` exemplar. `soft_delete` makes DELETE stamp
// `deleted_at` and hides a stamped row from `Repo`'s reads; drop it for a
// resource that should really erase rows. `timestamps` emits the
// `ActiveModelBehavior`, so the resource must not also write an empty one.
#[expose(
    name = "{{entity}}",
    service = super::service::{{service}},
    soft_delete,
    timestamps
)]
#[sea_orm::model]
#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "{{table}}")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
{{columns}}    #[expose]
    pub created_at: DateTimeWithTimeZone,
    #[expose]
    pub updated_at: DateTimeWithTimeZone,
    pub deleted_at: Option<DateTimeWithTimeZone>,
}
"#;

pub(crate) const SERVICE: &str = r#"use nest_rs::core::injectable;
use nest_rs::seaorm::{Creatable, CrudService, Deletable, Updatable};

use super::entity::{{{create_op}}, Entity as {{pascal}}, {{update_op}}};

#[injectable]
pub struct {{service}};

// Read API + the audited ORM choke point.
impl CrudService for {{service}} {
    type Entity = {{pascal}};
}

// Opt-in write capabilities — drop any your resource does not offer (and the
// matching #[crud] op), instead of declaring a placeholder input type.
impl Creatable for {{service}} {
    type Create = {{create_op}};
}

impl Updatable for {{service}} {
    type Update = {{update_op}};
}

impl Deletable for {{service}} {}
"#;

pub(crate) const MODULE: &str = r#"use nest_rs::core::module;

use super::service::{{service}};

#[module(providers = [{{service}}])]
pub struct {{module}};
"#;

pub(crate) const HTTP_MOD: &str = r#"mod controller;
mod module;

pub use module::{{http_module}};
"#;

/// Imports `AuthzModule` alongside the port so the ability guard is
/// reachable — the access graph fails boot otherwise.
pub(crate) const HTTP_MODULE: &str = r#"use nest_rs::core::module;

use super::controller::{{controller}};
use crate::authz::AuthzModule;
use crate::{{snake}}::{{module}};

#[module(
    imports = [{{module}}, AuthzModule],
    providers = [{{controller}}],
)]
pub struct {{http_module}};
"#;

/// The `#[crud]` + guards controller, mirroring
/// `demo/crates/features/src/orgs/http/controller.rs`. `AuthnGuard` /
/// `AuthzGuard` come from the workspace's own auth adapter (`nestrs g auth`).
pub(crate) const HTTP_CONTROLLER: &str = r#"use std::sync::Arc;

use nest_rs::http::{controller, crud};

use crate::authn::AuthnGuard;
use crate::authz::AuthzGuard;
use crate::{{snake}}::{{service}};

#[controller(path = "/{{kebab}}")]
#[use_guards(AuthnGuard, AuthzGuard)]
pub struct {{controller}} {
    #[inject]
    svc: Arc<{{service}}>,
}

// Every operation is authenticated, ability-filtered, transactional, and
// answers rows judged for its caller — declared by the two guards, generated
// by #[crud]. Each route answers 403 until AuthzAbility grants its action on
// `crate::{{snake}}::Entity`.
#[crud(service = {{service}})]
impl {{controller}} {}
"#;

/// The app's `e2e` suite root, written over the empty one `nestrs new`
/// scaffolds by the first `g resource` wired into the app: its module list and
/// the fixture every test boots — the module `main` runs, on a throwaway
/// database migrated by the workspace's migrator, verifying the tokens of a
/// key the test holds.
pub(crate) const E2E_MAIN: &str = r#"//! The app's suite against a throwaway database: every test boots the
//! composition `main` runs, migrated by the workspace's migrator, and signs
//! the tokens it sends with a key of its own.

mod {{snake}};

use nest_rs::testing::TestApp;

use {{app_snake}}::{{app_module}};

pub(crate) async fn boot() -> TestApp {
    TestApp::builder()
        .module::<{{app_module}}>()
        .ephemeral_database::<migrations::Migrator>()
        .ephemeral_signing_key()
        .build()
        .await
        .expect("{{app_module}} boots against a throwaway database")
}
"#;

/// [`E2E_MAIN`]'s fixture, appended to a suite root that has tests of its own
/// and no `boot`: every path spelled in full, so it adds no import a root may
/// already hold.
pub(crate) const E2E_BOOT: &str = r#"
pub(crate) async fn boot() -> nest_rs::testing::TestApp {
    nest_rs::testing::TestApp::builder()
        .module::<{{app_snake}}::{{app_module}}>()
        .ephemeral_database::<migrations::Migrator>()
        .ephemeral_signing_key()
        .build()
        .await
        .expect("{{app_module}} boots against a throwaway database")
}
"#;

/// The resource's round trip through the app, as a caller the guards admit:
/// a token over the auth adapter's `Claims`, signed with the key the boot
/// installed. It posts a value of every column and reads each back: it passes
/// once `AuthzAbility` grants the entity — until then it fails on the 403 that
/// says so.
pub(crate) const E2E_TEST: &str = r#"use nest_rs::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use features::authn::{Claims, Role, Subject};

use crate::boot;

#[tokio::test]
async fn {{snake}}_round_trip() {
    let app = boot().await;
    let bearer = app.bearer(&Claims {
        sub: Subject::User(Uuid::now_v7()),
        client_id: "e2e".into(),
        roles: vec![Role::User],
    });

    let created = app
        .http()
        .post("/{{kebab}}")
        .header("authorization", &bearer)
        .body_json(&json!({{body}}))
        .send()
        .await;
    created.assert_status(StatusCode::CREATED);
    let created = created.json().await;
    let id = created.value().object().get("id").string().to_owned();

    let read = app
        .http()
        .get(format!("/{{kebab}}/{id}"))
        .header("authorization", &bearer)
        .send()
        .await;
    read.assert_status_is_ok();
    let read = read.json().await;
    let fields = read.value().object();
{{assertions}}}
"#;
