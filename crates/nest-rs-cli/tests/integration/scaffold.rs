//! Covers `src/templates/` and `src/commands/generate/` — by compiling what
//! they wrote, and running a generated binary where its output is the contract.

use std::path::Path;

use nest_rs_core::EnvPrefix;
use nest_rs_core::logging::var;

use crate::generated::{EVERY_COLUMN_TYPE, cargo, cargo_check, nestrs, patch_to_working_tree};
use crate::harness::move_service_into_a_folder;

/// Scaffold `acme`, run `generate` inside it, and compile the result.
fn scaffold_and_check(generate: &[&[&str]], what: &str) {
    scaffold_write_and_check(generate, &[], what);
}

/// The same, with source files written into the generated tree before the
/// check — for the half of the contract the generators do not emit: what the
/// docs tell the reader to *write* into a scaffolded feature.
fn scaffold_write_and_check(generate: &[&[&str]], write: &[(&str, &str)], what: &str) {
    scaffold_write_and_check_in(&["new", "acme"], generate, &[], write, what, |_, _| {});
}

/// The same, with the `nestrs new` invocation, the environment every `nestrs`
/// runs under, and an inspection hook over the generated tree and what each
/// generator printed. The tree passes `nestrs lint` as generated, before a
/// developer's line is in it.
fn scaffold_write_and_check_in(
    new: &[&str],
    generate: &[&[&str]],
    env: &[(&str, &str)],
    write: &[(&str, &str)],
    what: &str,
    inspect: impl FnOnce(&Path, &[String]),
) {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), new, env);
    let workspace = dir.path().join("acme");
    let printed: Vec<String> = generate
        .iter()
        .map(|args| nestrs(&workspace, args, env))
        .collect();
    nestrs(&workspace, &["lint"], env);
    for (path, body) in write {
        std::fs::write(workspace.join(path), body).expect("the generated tree is writable");
    }

    inspect(&workspace, &printed);

    patch_to_working_tree(&workspace);
    if let Err(stderr) = cargo_check(&workspace) {
        panic!("{what} does not compile:\n{stderr}");
    }
}

fn read(workspace: &Path, path: &str) -> String {
    std::fs::read_to_string(workspace.join(path))
        .unwrap_or_else(|e| panic!("the generated tree has {path}: {e}"))
}

#[test]
fn a_greenfield_workspace_compiles() {
    scaffold_write_and_check_in(
        &["new", "acme"],
        &[],
        &[],
        &[],
        "the scaffolded workspace",
        |workspace, _| {
            // `cargo check` never reads the Justfile.
            let justfile = read(workspace, "Justfile");
            assert!(
                !justfile.contains("{{env_prefix"),
                "the Justfile carries an unrendered placeholder:\n{justfile}",
            );
        },
    );
}

/// The empty `define` the auth adapter scaffolds, as `ability.rs` spells it.
const EMPTY_DEFINE: &str = "fn define(&self, _actor: &Claims, _ab: &mut AbilityBuilder) {}";

#[test]
fn a_generated_resource_and_entity_compile_with_the_grants_they_print() {
    // `#[crud]` and `#[expose]` need a real entity and service, so their contract
    // is proved here, not in `nest-rs-macro-hygiene`. The resource takes every
    // column type, into its entity, its migration and its round trip. One entity
    // sits on a plain `g feature` port, whose service is no `CrudService`; a
    // second on the resource's port moves its first into `entities/`, every path
    // rewritten; `g migration` reads each one's columns. The grants each
    // generator prints are pasted into `define`, as the developer would.
    let mut resource = vec!["g", "resource", "post"];
    resource.extend(EVERY_COLUMN_TYPE);
    scaffold_write_and_check_in(
        &["new", "acme"],
        &[
            &resource,
            &["g", "feature", "blog"],
            &["g", "entity", "blog/article"],
            &["g", "entity", "post/comment"],
            &["g", "migration", "create_article"],
            &["g", "migration", "create_comment"],
        ],
        &[],
        &[],
        "a generated resource and entity, with the grants they print",
        |workspace, printed| {
            let grants: Vec<&str> = printed
                .iter()
                .flat_map(|out| out.lines().map(str::trim))
                .filter(|line| line.starts_with("ab.can("))
                .collect();
            assert_eq!(
                grants.len(),
                3,
                "each generator prints its grant:\n{printed:?}"
            );

            let path = "crates/features/src/authz/ability.rs";
            let ability = read(workspace, path);
            assert!(
                ability.contains(EMPTY_DEFINE),
                "the scaffolded ability has its empty `define`:\n{ability}",
            );
            let define = EMPTY_DEFINE
                .replace("_ab:", "ab:")
                .replace("{}", &format!("{{\n{}\n}}", grants.join("\n")));
            std::fs::write(workspace.join(path), ability.replace(EMPTY_DEFINE, &define))
                .expect("the generated tree is writable");
        },
    );
}

/// `crates/features/src/lib.rs` with the auth adapter's modules dropped.
///
/// Rust compiles the module tree, not the directory, so undeclaring them takes
/// `authn/claims.rs` — and its `uuid` — out of the build.
const RESOURCE_ONLY_LIB: &str = r#"pub mod hello;
pub mod post;

pub use hello::HelloHttpModule;
"#;

/// The same controller the generator writes, minus the guards — so its imports
/// are `std`, `nest_rs` and `crate::post`, and nothing else.
const UNGUARDED_CRUD_CONTROLLER: &str = r#"use std::sync::Arc;

use nest_rs::http::{controller, crud};

use crate::post::PostService;

#[controller(path = "/post")]
pub struct PostController {
    #[inject]
    svc: Arc<PostService>,
}

#[crud(service = PostService)]
impl PostController {}
"#;

/// The resource's HTTP module without the `AuthzModule` import the guards
/// brought.
const UNGUARDED_CRUD_MODULE: &str = r#"use nest_rs::core::module;

use super::controller::PostController;
use crate::post::PostModule;

#[module(
    imports = [PostModule],
    providers = [PostController],
)]
pub struct PostHttpModule;
"#;

/// The app's root as `nestrs new` wrote it, and its empty `e2e` suite: what
/// the resource wired into them names the auth adapter this test undeclares.
const HELLO_ONLY_ROOT: &str = r#"use nest_rs::core::module;

use features::hello::HelloHttpModule;

#[module(
    imports = [
        HelloHttpModule,
    ],
)]
pub struct HelloModule;
"#;

#[test]
fn crud_needs_no_dependency_the_controller_does_not_name() {
    // Without the auth adapter (whose claims name `uuid`) and the guards, the
    // crate's whole claim on `uuid` is whatever `#[crud]` emits: a macro expansion
    // may not put a line in a manifest.
    scaffold_write_and_check_in(
        &["new", "acme"],
        &[&["g", "resource", "post"]],
        &[],
        &[
            ("crates/features/src/lib.rs", RESOURCE_ONLY_LIB),
            ("apps/hello/src/module.rs", HELLO_ONLY_ROOT),
            ("apps/hello/tests/e2e/main.rs", ""),
            (
                "crates/features/src/post/http/controller.rs",
                UNGUARDED_CRUD_CONTROLLER,
            ),
            (
                "crates/features/src/post/http/module.rs",
                UNGUARDED_CRUD_MODULE,
            ),
        ],
        "a CRUD resource in a crate that does not declare `uuid`",
        |workspace, _| {
            let manifest = workspace.join("crates/features/Cargo.toml");
            let kept: String = read(workspace, "crates/features/Cargo.toml")
                .lines()
                .filter(|line| !line.trim_start().starts_with("uuid"))
                .map(|line| format!("{line}\n"))
                .collect();
            assert!(
                !kept.contains("uuid"),
                "the dependency under test is gone from the manifest:\n{kept}",
            );
            std::fs::write(&manifest, kept).expect("the generated manifest is writable");
        },
    );
}

/// The `/fundamentals/lifecycle/` snippet, verbatim but for the feature name —
/// the first thing a reader pastes into a freshly generated port. It reaches for
/// both crates the docs never tell anyone to add: the `tracing` façade for an
/// application log, and `anyhow` for the fallible hook's return type.
///
/// A transcription, so it can drift from the page.
const LIFECYCLE_PAGE_SERVICE: &str = r#"use nest_rs::core::{hooks, injectable};

#[injectable]
#[derive(Default)]
pub struct BlogService;

#[hooks]
impl BlogService {
    #[on_application_bootstrap]
    async fn warm(&self) -> anyhow::Result<()> {
        tracing::info!(target: crate::blog::TARGET, entries = 0, "cache warmed");
        Ok(())
    }

    #[on_application_shutdown]
    async fn flush(&self) {
        tracing::info!(target: crate::blog::TARGET, pending = 0, "buffers flushed");
    }
}
"#;

/// The `mod.rs` of a `g feature blog` port once it logs, the target declared
/// as `/fundamentals/lifecycle/` spells it.
const LOGGING_BLOG_MOD: &str = r#"pub const TARGET: &str = "features::blog";

mod module;
mod service;

pub use module::BlogModule;
pub use service::BlogService;
"#;

#[test]
fn a_feature_can_log_and_return_a_fallible_hook() {
    scaffold_write_and_check(
        &[&["g", "feature", "blog"]],
        &[
            (
                "crates/features/src/blog/service.rs",
                LIFECYCLE_PAGE_SERVICE,
            ),
            ("crates/features/src/blog/mod.rs", LOGGING_BLOG_MOD),
        ],
        "a feature service that logs and returns a fallible hook",
    );
}

#[test]
fn a_custom_env_prefix_reaches_every_artifact_that_names_a_variable() {
    // `--env-prefix` holds only when the variable setting the prefix and the `.env`
    // keys agree; `g auth` appends to an existing cascade, so it runs here.
    scaffold_write_and_check_in(
        &["new", "acme", "--env-prefix", "ACME"],
        &[&["g", "auth"]],
        &[("NESTRS_ENV_PREFIX", "ACME")],
        &[],
        "a workspace scaffolded with a custom env prefix",
        |workspace, _| {
            assert!(
                read(workspace, "Justfile").contains(r#"export NESTRS_ENV_PREFIX := "ACME""#),
                "the Justfile must set the prefix for every process it starts",
            );

            for file in [
                ".env",
                ".env.development",
                ".env.example",
                ".env.local",
                ".env.test",
            ] {
                let body = read(workspace, file);
                assert!(
                    !body.contains("NESTRS_"),
                    "{file} still writes a NESTRS_ key the app will never read:\n{body}",
                );
            }
            assert!(
                !read(workspace, ".env").contains("ENV_PREFIX"),
                "the prefix cannot come from `.env` — the runtime aborts on it",
            );
            for file in [".env.development", ".env.test"] {
                for key in ["\nACME_SEAORM__URL=", "\nACME_ENCRYPTION__KEY="] {
                    assert!(read(workspace, file).contains(key), "{file} names no {key}");
                }
            }
            assert!(
                read(workspace, ".env.development").contains("\nRUST_LOG="),
                "the console's filter is the ecosystem's, which no prefix renames",
            );
            assert!(
                read(workspace, "db.just").contains(r#"export ACME_ENV := "development""#),
                "the db recipes declare the profile under the project's own prefix",
            );
            for file in [".env.local", ".env.test"] {
                assert!(
                    read(workspace, file).contains("\nACME_AUTHN__SECRET="),
                    "`g auth` must write {file}'s secret under the project's own prefix",
                );
            }
            assert!(
                !read(workspace, ".env").contains("\nACME_AUTHN__SECRET="),
                "the committed `.env`, read in every environment, holds no secret",
            );
        },
    );
}

/// A JWT-only tree: `g auth` and the two adapters whose authz module it brings
/// over a port with no table write no `seaorm`, so a developer who took it off
/// the root keeps it off. The features crate alone is checked: the scaffold's
/// `migrations` and `seed` read `seaorm` off that root, and such a tree drops them.
#[test]
fn the_auth_adapters_compile_with_the_orm_off() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    for args in [
        &["g", "auth"][..],
        &["g", "feature", "notes"],
        &["g", "graphql", "notes"],
        &["g", "mcp", "notes"],
    ] {
        nestrs(&workspace, args, &[]);
    }

    let features = read(&workspace, "crates/features/Cargo.toml");
    assert!(!features.contains("seaorm"), "{features}");
    let root = read(&workspace, "Cargo.toml");
    assert!(root.contains(r#""seaorm""#), "{root}");
    let root: String = root
        .replace(r#""seaorm", "#, "")
        .replace(r#", "seaorm""#, "");
    assert!(!root.contains(r#""seaorm""#), "{root}");
    std::fs::write(workspace.join("Cargo.toml"), root).expect("the manifest is writable");

    patch_to_working_tree(&workspace);
    let output = cargo(
        &workspace,
        &[
            "clippy",
            "-p",
            "features",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &[],
    )
    .expect("cargo runs");
    assert!(
        output.status.success(),
        "the features crate does not compile with `seaorm` off:\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
}

/// A port that grew `entities/` takes the adapters gating an operation, over either
/// port shape: `crate::<port>::Entity` still names its first entity, the `#[expose]`
/// the port's `CrudService` reads takes the `graphql` flag, and no `#[capability]` lands
/// beside them. What the first entity reached through `super` before the move, and what
/// it kept to the feature, still compile after it. The second port's two tables are Rust
/// keywords, so each module is spelled with its `r#`.
#[test]
fn the_gated_adapters_compile_over_a_port_keeping_its_entities_in_a_folder() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    nestrs(&workspace, &["g", "resource", "posts"], &[]);
    let posts = workspace.join("crates/features/src/posts");
    let entity = read(&posts, "entity.rs");
    let linked = entity.replacen(
        "#[expose(name = \"Post\", soft_delete, timestamps)]",
        "#[expose(name = \"Post\", service = super::service::PostsService, soft_delete, timestamps)]",
        1,
    );
    assert_ne!(linked, entity);
    std::fs::write(
        posts.join("entity.rs"),
        format!("{linked}\npub(super) const LABEL: &str = \"post\";\n"),
    )
    .expect("the entity is writable");
    let index = read(&posts, "mod.rs");
    std::fs::write(
        posts.join("mod.rs"),
        format!("{index}\nconst _: &str = entity::LABEL;\n"),
    )
    .expect("the index is writable");
    for args in [
        &["g", "entity", "posts/comments"][..],
        &["g", "graphql", "posts"],
        &["g", "mcp", "posts"],
        &["g", "feature", "notes"],
        &["g", "entity", "notes/moves"],
        &["g", "entity", "notes/matches"],
        &["g", "graphql", "notes"],
        &["g", "mcp", "notes"],
    ] {
        nestrs(&workspace, args, &[]);
    }
    nestrs(&workspace, &["lint"], &[]);
    patch_to_working_tree(&workspace);

    if let Err(stderr) = cargo_check(&workspace) {
        panic!("the adapters over a folder of entities do not compile:\n{stderr}");
    }
}

/// A port laid out by hand takes the adapters over it: one whose `CrudService` moved
/// into `services/` under a name of its own takes every one, each injecting the
/// service by that name, three declaring their queue, each where a port may, have it
/// drained, and two publishing facts have the one alone listened for, or an event of
/// their own beside several.
#[test]
fn every_adapter_compiles_over_a_port_laid_out_by_hand() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    nestrs(&workspace, &["g", "resource", "posts"], &[]);
    move_service_into_a_folder(&workspace.join("crates/features/src/posts"));
    for edge in ["graphql", "ws", "queue", "schedule", "mcp", "events"] {
        nestrs(&workspace, &["g", edge, "posts"], &[]);
    }
    let publish = |name: &str, marker: &str| {
        format!(
            r#"use nest_rs::queue::queue;
use serde::{{Deserialize, Serialize}};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishCommand {{
    pub id: String,
}}

#[queue(name = "{name}", job = PublishCommand)]
pub struct {marker};
"#
        )
    };
    let index = |marker: &str| {
        format!("mod publish;\n\npub use publish::{{\n    {marker},\n    PublishCommand,\n}};\n")
    };
    let fact = |event: &str| format!("#[derive(Clone)]\npub struct {event};\n");
    for (edge, name, files, lines) in [
        (
            "queue",
            "notes",
            vec![
                ("commands/mod.rs", index("NotesQueue")),
                ("commands/publish.rs", publish("notes", "NotesQueue")),
            ],
            "mod commands;\npub use commands::{\n    NotesQueue,\n    PublishCommand,\n};\n",
        ),
        (
            "queue",
            "labels",
            vec![(
                "command.rs",
                "use nest_rs::queue::queue;\n\n\
                 #[queue(name = \"labels\", job = Vec<String>)]\npub struct LabelsQueue;\n"
                    .to_owned(),
            )],
            "mod command;\npub use command::LabelsQueue;\n",
        ),
        (
            "queue",
            "tags",
            vec![
                ("commands/mod.rs", index("TagsQueue")),
                ("commands/publish.rs", publish("tags", "TagsQueue")),
            ],
            "mod commands;\n",
        ),
        (
            "events",
            "orders",
            vec![("event.rs", fact("OrderPlacedEvent"))],
            "mod event;\npub use event::OrderPlacedEvent;\n",
        ),
        (
            "events",
            "invoices",
            vec![
                (
                    "event/mod.rs",
                    "mod paid;\nmod voided;\n\npub use paid::InvoicePaidEvent;\n\
                     pub use voided::InvoiceVoidedEvent;\n"
                        .to_owned(),
                ),
                ("event/paid.rs", fact("InvoicePaidEvent")),
                ("event/voided.rs", fact("InvoiceVoidedEvent")),
            ],
            "mod event;\npub use event::*;\n",
        ),
    ] {
        nestrs(&workspace, &["g", "feature", name], &[]);
        let port = workspace.join("crates/features/src").join(name);
        for (file, source) in files {
            let file = port.join(file);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("its folder");
            std::fs::write(file, source).expect("written");
        }
        let index = port.join("mod.rs");
        let written = std::fs::read_to_string(&index).expect("the port's index");
        std::fs::write(index, format!("{written}{lines}")).expect("written");
        nestrs(&workspace, &["g", edge, name], &[]);
    }
    patch_to_working_tree(&workspace);

    if let Err(stderr) = cargo_check(&workspace) {
        panic!("the adapters over ports laid out by hand do not compile:\n{stderr}");
    }
}

/// The clippy config a new workspace writes refuses raw SQL where a feature writes
/// it, an `#[expect]` opens it, on the module when a derive expands to the call, and a
/// migration's DDL stays out of it: the gate `nestrs run lint` runs, compiled over the
/// generated tree, so a path clippy cannot resolve fails here and not in the field.
#[test]
fn a_raw_sql_fragment_fails_the_generated_clippy_until_it_is_opened() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    std::fs::write(
        workspace.join("crates/features/src/raw.rs"),
        r#"use nest_rs::seaorm::sea_orm::sea_query::Expr;

pub fn refused() -> Expr {
    Expr::cust("1 = 1")
}

#[expect(clippy::disallowed_methods, reason = "a constant holding no value")]
pub fn opened() -> Expr {
    Expr::cust("1 = 1")
}
"#,
    )
    .expect("the generated tree is writable");
    let casting_entity = |opening: &str| {
        format!(
            r#"{opening}use nest_rs::seaorm::sea_orm;
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "tags")]
pub struct Model {{
    #[sea_orm(primary_key)]
    pub id: i32,
    #[sea_orm(select_as = "text")]
    pub label: String,
}}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {{}}

impl ActiveModelBehavior for ActiveModel {{}}
"#
        )
    };
    std::fs::write(
        workspace.join("crates/features/src/refused_cast.rs"),
        casting_entity(""),
    )
    .expect("the generated tree is writable");
    std::fs::write(
        workspace.join("crates/features/src/opened_cast.rs"),
        casting_entity(
            "#![expect(clippy::disallowed_methods, reason = \"`select_as` expands to `cast_as`\")]\n\n",
        ),
    )
    .expect("the generated tree is writable");
    let lib = read(&workspace, "crates/features/src/lib.rs");
    std::fs::write(
        workspace.join("crates/features/src/lib.rs"),
        format!("{lib}\npub mod opened_cast;\npub mod raw;\npub mod refused_cast;\n"),
    )
    .expect("the generated tree is writable");
    let migrations = read(&workspace, "crates/migrations/src/lib.rs");
    std::fs::write(
        workspace.join("crates/migrations/src/lib.rs"),
        format!(
            "{migrations}\npub fn raw_ddl() -> sea_orm_migration::prelude::Expr {{\n    \
             sea_orm_migration::prelude::Expr::cust(\"uuidv7()\")\n}}\n"
        ),
    )
    .expect("the generated tree is writable");

    patch_to_working_tree(&workspace);
    let output = cargo(
        &workspace,
        &[
            "clippy",
            "--keep-going",
            "-p",
            "features",
            "-p",
            "migrations",
            "--",
            "-D",
            "warnings",
        ],
        &[],
    )
    .expect("cargo runs");
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{printed}");
    assert!(
        !printed.contains("does not refer to a reachable"),
        "{printed}",
    );
    assert_eq!(
        printed
            .matches("use of a disallowed method `sea_query::Expr::cust`")
            .count(),
        1,
        "{printed}",
    );
    assert!(
        printed.contains("crates/features/src/raw.rs:4"),
        "{printed}"
    );
    assert!(
        printed.contains("crates/features/src/refused_cast.rs")
            && printed.contains("use of a disallowed method `sea_query::ExprTrait::cast_as`"),
        "{printed}",
    );
    assert!(
        !printed.contains("crates/features/src/opened_cast.rs")
            && !printed.contains("lint expectation is unfulfilled"),
        "{printed}",
    );
}

/// `nestrs g <edge> <feature>` for every framework edge but `skip`, each run
/// **from inside the scaffolded app** (`-p apps/hello`), so the generator also
/// edits the app's `module.rs` and manifest. The kernel's vocabulary, so an
/// edge it gains fails here until its generator ships.
fn every_edge<'a>(feature: &'a str, skip: &[&str]) -> Vec<Vec<&'a str>> {
    nest_rs_core::Edge::ALL
        .iter()
        .map(|edge| edge.as_str())
        .filter(|edge| !skip.contains(edge))
        .map(|edge| vec!["g", edge, feature, "-p", "apps/hello"])
        .collect()
}

/// `generate`, borrowed in the shape [`scaffold_and_check`] takes.
fn check_all(generate: &[Vec<&str>], what: &str) {
    let generate: Vec<&[&str]> = generate.iter().map(Vec::as_slice).collect();
    scaffold_and_check(&generate, what);
}

#[test]
fn every_adapter_over_a_plain_port_compiles() {
    let mut generate = vec![vec!["g", "feature", "blog"]];
    generate.extend(every_edge("blog", &[]));
    // The entity retires the `#[capability]` `g graphql` and `g mcp` wrote,
    // re-gating both edges' operations on it.
    generate.push(vec!["g", "entity", "blog"]);
    // A mail in the layout written beside it, and a second in the same feature.
    generate.push(vec!["g", "mail", "--layout"]);
    generate.push(vec!["g", "mail", "blog/post_published"]);
    generate.push(vec!["g", "mail", "blog/WelcomeMail"]);
    // An app added to a workspace that already has one.
    generate.push(vec!["new", "admin"]);
    check_all(
        &generate,
        "every adapter over a plain port, the entity retiring its capability, two mails and a \
         second app",
    );
}

#[test]
fn every_adapter_over_a_resource_port_compiles() {
    // The authz adapters share the `authz/` tree and name providers behind
    // features only a compile can judge. `http` is skipped: `g resource` writes it,
    // with its table's migration. `g migration nestrs_outbox` runs before
    // `g queue`, which registers the same entry: after it, the command would find
    // it listed and write nothing.
    let mut generate = vec![
        vec!["g", "resource", "post", "-p", "apps/hello"],
        vec!["g", "migration", "nestrs_outbox"],
    ];
    generate.extend(every_edge("post", &["http"]));
    check_all(
        &generate,
        "every adapter over a resource port, the outbox's migration and its own",
    );
}

/// The generated `migrate` binary runs no `App`, so it installs the console
/// itself: under `<PREFIX>_LOG_FORMAT=json` its lines are JSON, as an app's
/// are. Its database is unreachable, and the line it files before connecting
/// is the one read.
#[test]
fn the_generated_migration_binary_writes_the_console_its_log_settings_describe() {
    let dir = tempfile::tempdir().expect("a temp dir");
    nestrs(dir.path(), &["new", "acme"], &[]);
    let workspace = dir.path().join("acme");
    patch_to_working_tree(&workspace);

    let format = EnvPrefix::var(var::FORMAT);
    let url = nest_rs_config::var_name("seaorm", "URL");
    let budget = nest_rs_config::var_name("seaorm", "CONNECT_TIMEOUT_SECS");
    let output = cargo(
        &workspace,
        &[
            "run",
            "-q",
            "-p",
            "migrations",
            "--bin",
            "migrate",
            "--",
            "status",
        ],
        &[
            ("RUST_LOG", "info"),
            (format.as_str(), "json"),
            (
                url.as_str(),
                "postgres://acme@127.0.0.1:1/acme?sslmode=verify-full",
            ),
            (budget.as_str(), "1"),
        ],
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "nothing listens on the database's port: {stdout}"
    );
    let connecting = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|event| event["fields"]["message"] == "connecting to database")
        .unwrap_or_else(|| {
            panic!(
                "the binary's console wrote its line as JSON:\n{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert_eq!(connecting["level"], "INFO", "{connecting}");
}
