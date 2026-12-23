//! `nestrs g http|graphql|ws|queue|schedule|mcp` — one uniform generator, so the
//! obligations are per transport: the right template, the crates its expansion
//! names, and the wiring into feature and app.

use crate::harness::{
    assigned, files_under, move_service_into_a_folder, run_err, run_ok, scaffolded_var,
    write_fake_app, write_fake_migrations_crate, write_fake_workspace,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The header `nestrs g resource posts` writes over its entity, and the entity's file.
const HEADER: &str = r#"#[expose(name = "Post", soft_delete, timestamps)]"#;
const ENTITY: &str = "crates/features/src/posts/entity.rs";
const SERVICE: &str = "crates/features/src/posts/service.rs";

#[test]
fn generate_http_adapter_wires_feature_mod() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "http", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");
    assert!(feature.join("http/controller.rs").is_file());
    assert!(feature.join("http/module.rs").is_file());

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(mod_rs.contains("pub mod http;"));
    assert!(mod_rs.contains("PostsHttpModule"));
    // The index exports the module and never the handler.
    assert!(!mod_rs.contains("PostsController"), "{mod_rs}");
}

/// A generated route is guarded: no posture of its own, the two guards on its
/// controller, and the auth adapter they come from bootstrapped when the
/// workspace has none.
#[test]
fn generate_http_adapter_binds_the_guards_and_bootstraps_their_auth() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    let printed = run_ok(dir.path(), &["g", "http", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let controller = fs::read_to_string(src.join("posts/http/controller.rs")).unwrap();
    assert!(
        controller.contains("#[use_guards(AuthnGuard, AuthzGuard)]"),
        "the scaffolded route is guarded: {controller}"
    );
    assert!(
        !controller.lines().any(|line| line.trim() == "#[public]"),
        "an opening is the developer's line, never the generator's: {controller}"
    );
    let module = fs::read_to_string(src.join("posts/http/module.rs")).unwrap();
    assert!(module.contains("AuthzModule"), "{module}");
    assert!(
        src.join("authz/ability.rs").is_file(),
        "the guards' adapter lands"
    );
    for line in [
        "Also created the auth adapter",
        "`crates/features/src/dev_token/`, its `mod` line in `lib.rs`",
        "`DevTokenHttpModule` import",
    ] {
        assert!(printed.contains(line), "{line}: {printed}");
    }
}

#[test]
fn generate_ws_adapter_ensures_dep_and_wires() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);

    assert!(
        dir.path()
            .join("crates/features/src/posts/ws/gateway.rs")
            .is_file()
    );
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(features_cargo.contains("\"ws\""), "{features_cargo}");
}

/// A self-mount path is its exclusive namespace, so two gateways cannot share
/// one.
#[test]
fn generate_ws_adapter_gives_each_gateway_a_distinct_path() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "feature", "notify", "-p", path]);
    run_ok(dir.path(), &["g", "ws", "notify", "-p", path]);

    let read = |feature: &str| {
        fs::read_to_string(
            dir.path()
                .join(format!("crates/features/src/{feature}/ws/gateway.rs")),
        )
        .unwrap()
    };
    let posts = read("posts");
    let notify = read("notify");
    assert!(
        posts.contains(r#"path = "/ws/posts""#),
        "the gateway path carries the feature name: {posts}"
    );
    assert!(
        notify.contains(r#"path = "/ws/notify""#),
        "so a second adapter does not collide: {notify}"
    );

    // A controller prefix and a self-mount on one path collide too.
    run_ok(dir.path(), &["g", "http", "posts", "-p", path]);
    let controller = fs::read_to_string(
        dir.path()
            .join("crates/features/src/posts/http/controller.rs"),
    )
    .unwrap();
    assert!(
        controller.contains(r#"path = "/posts""#) && !posts.contains(r#"path = "/posts""#),
        "the two adapters of one feature must claim different paths",
    );
}

/// `#[messages]` expands to names behind `nest_rs_guards`' `ws` feature, and the
/// gateway body logs. Feature unification would hide a miss from
/// `cargo check --workspace`.
#[test]
fn generate_ws_adapter_enables_the_guards_ws_feature_and_tracing() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    let features_cargo_path = dir.path().join("crates/features/Cargo.toml");
    fs::write(
        &features_cargo_path,
        "[package]\nname = \"features\"\n\n[dependencies]\n\
         nest-rs.workspace = true\n",
    )
    .unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);

    let features_cargo = fs::read_to_string(&features_cargo_path).unwrap();
    assert!(
        features_cargo
            .lines()
            .any(|l| l.starts_with("nest-rs") && l.contains("\"ws\"")),
        "the ws capability must be a feature of nest-rs: {features_cargo}"
    );
    assert!(features_cargo.contains("tracing"), "{features_cargo}");
}

/// A typed WS payload reaches its derives through `#[input]`, so the adapter
/// adds a feature and not a `serde` entry; the auth adapter, written first,
/// brings its own.
#[test]
fn generate_ws_adapter_leaves_serde_to_the_decorator() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    let features_cargo_path = dir.path().join("crates/features/Cargo.toml");
    fs::write(
        &features_cargo_path,
        "[package]
name = \"features\"

[dependencies]
nest-rs.workspace = true
",
    )
    .unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "auth", "-p", path]);
    let serde_lines = |manifest: &str| manifest.lines().filter(|l| l.contains("serde")).count();
    let before = serde_lines(&fs::read_to_string(&features_cargo_path).unwrap());
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);

    let features_cargo = fs::read_to_string(&features_cargo_path).unwrap();
    assert_eq!(serde_lines(&features_cargo), before, "{features_cargo}");
    assert!(features_cargo.contains("\"ws\""), "{features_cargo}");
}

/// A `g resource` port's `CrudService` has no `count()`.
#[test]
fn generate_ws_over_a_resource_port_does_not_call_count() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "posts", "-p", root]);
    run_ok(dir.path(), &["g", "ws", "posts", "-p", root]);

    let gateway =
        fs::read_to_string(dir.path().join("crates/features/src/posts/ws/gateway.rs")).unwrap();
    assert!(
        !gateway.contains("svc.count()"),
        "a CrudService has no count(): {gateway}",
    );
}

/// The schedule skeleton files no line of its own: `nest-rs-schedule` already
/// emits one `info` per tick.
#[test]
fn generate_schedule_adapter_does_not_restate_the_tick_line() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "schedule", "posts", "-p", path]);

    let tasks_rs = fs::read_to_string(
        dir.path()
            .join("crates/features/src/posts/schedule/tasks.rs"),
    )
    .unwrap();
    assert!(
        !tasks_rs.contains("tracing::"),
        "the tick's own line is the scheduler's to file: {tasks_rs}",
    );
    // …and brings no `tracing` dependency.
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(
        !features_cargo.contains("tracing"),
        "the schedule skeleton writes no `tracing::` call, so it brings no \
         `tracing` dependency: {features_cargo}"
    );
}

/// `events/` is the edge folder, so the fact the listener receives sits at the
/// port as `event.rs` — never in a plural `events/` beside the edge.
#[test]
fn generate_events_adapter_puts_the_event_at_the_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "events", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");
    let event_rs = fs::read_to_string(feature.join("event.rs")).unwrap();
    assert!(
        event_rs.contains("pub struct PostChangedEvent"),
        "{event_rs}"
    );

    let listener_rs = fs::read_to_string(feature.join("events/listener.rs")).unwrap();
    assert!(listener_rs.contains("#[listeners]"), "{listener_rs}");
    assert!(
        listener_rs.contains("event: PostChangedEvent) -> Result<()>"),
        "a listener answers a Result its unit settles on: {listener_rs}"
    );
    assert!(!listener_rs.contains("pub struct PostChangedEvent"));

    let module_rs = fs::read_to_string(feature.join("events/module.rs")).unwrap();
    assert!(
        module_rs.contains("pub struct PostsEventsModule"),
        "{module_rs}"
    );

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(mod_rs.contains("mod event;"));
    assert!(mod_rs.contains("pub use event::PostChangedEvent;"));
    assert!(mod_rs.contains("pub mod events;"));
}

#[test]
fn generate_queue_adapter_puts_command_at_the_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "queue", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");

    let command_rs = fs::read_to_string(feature.join("commands/process_post.rs")).unwrap();
    assert!(command_rs.contains("pub struct ProcessPostCommand"));

    let processor_rs = fs::read_to_string(feature.join("queue/processor.rs")).unwrap();
    // rustfmt may reorder the braced list, so assert on the names, not the line.
    let port_import = processor_rs
        .lines()
        .find(|l| l.starts_with("use crate::posts::"))
        .expect("the processor imports its port");
    assert!(
        port_import.contains("ProcessPostCommand") && port_import.contains("PostsQueue"),
        "{port_import}"
    );
    assert!(processor_rs.contains("job: ProcessPostCommand"));
    assert!(!processor_rs.contains("pub struct ProcessPostCommand"));

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(mod_rs.contains("mod commands;"));
    let command_export = mod_rs
        .lines()
        .find(|l| l.starts_with("pub use commands::"))
        .expect("the port re-exports its command");
    assert!(
        command_export.contains("ProcessPostCommand") && command_export.contains("PostsQueue"),
        "{command_export}"
    );
    assert!(mod_rs.contains("pub mod queue;"));
    assert!(mod_rs.contains("PostsQueueModule"));
}

/// A port already holding its queue payloads keeps them: the generated one
/// joins the folder's index and the port's re-exports, below declarations rustfmt
/// broke over lines.
#[test]
fn generate_queue_adapter_adds_to_the_commands_a_port_already_holds() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");
    let commands = feature.join("commands");
    fs::create_dir(&commands).unwrap();
    fs::write(
        commands.join("archive.rs"),
        "pub struct ArchivePostCommand;\npub struct ArchivedPost;\n",
    )
    .unwrap();
    let exported = "{\n    ArchivePostCommand,\n    ArchivedPost,\n};\n";
    fs::write(
        commands.join("mod.rs"),
        format!("mod archive;\n\npub use archive::{exported}"),
    )
    .unwrap();
    let port = feature.join("mod.rs");
    let written = fs::read_to_string(&port).unwrap();
    fs::write(
        &port,
        format!("mod commands;\n{written}pub use commands::{exported}"),
    )
    .unwrap();

    run_ok(dir.path(), &["g", "queue", "posts", "-p", path]);

    let commands_mod = fs::read_to_string(commands.join("mod.rs")).unwrap();
    let mod_rs = fs::read_to_string(&port).unwrap();
    for (index, modules) in [
        (&commands_mod, ["archive", "process_post"]),
        (&mod_rs, ["commands", "queue"]),
    ] {
        let (declared, bound) = index_of(index);
        let once = |all: &[String], name: &str| all.iter().filter(|n| *n == name).count() == 1;
        for module in modules {
            assert!(once(&declared, module), "`{module}` once:\n{index}");
        }
        for name in [
            "ArchivePostCommand",
            "ArchivedPost",
            "ProcessPostCommand",
            "PostsQueue",
        ] {
            assert!(once(&bound, name), "`{name}` once:\n{index}");
        }
    }
    for line in written.lines().filter(|l| !l.is_empty()) {
        assert!(mod_rs.contains(line), "`{line}` is kept:\n{mod_rs}");
    }
}

/// `files`, each by its path in the port `posts` of a fake workspace holding it, then
/// `lines` below what `g feature` wrote in its `mod.rs`. Answers the port.
fn port_holding(root: &Path, files: &[(&str, &str)], lines: &str) -> PathBuf {
    write_fake_workspace(root);
    run_ok(root, &["g", "feature", "posts"]);
    let port = root.join("crates/features/src/posts");
    for (file, source) in files {
        let file = port.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }
    let index = port.join("mod.rs");
    let written = fs::read_to_string(&index).unwrap();
    fs::write(index, format!("{written}{lines}")).unwrap();
    port
}

const PUBLISH: &str = r#"use nest_rs::queue::queue;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishCommand {
    pub id: String,
}

#[queue(name = "posts", job = PublishCommand)]
pub struct PostsQueue;
"#;

const PUBLISH_INDEX: &str = "mod publish;\n\npub use publish::{PostsQueue, PublishCommand};\n";

/// A port declaring its queue has it drained, never declared again: the processor
/// imports the marker from where it stands, and fails each job until its work is
/// written, since one may be pushed already.
#[test]
fn generate_queue_adapter_drains_the_queue_its_port_declares() {
    let in_a_folder = &[
        ("commands/mod.rs", PUBLISH_INDEX),
        ("commands/publish.rs", PUBLISH),
    ][..];
    let index_queue = "#[nest_rs::queue::queue(name = \"posts\", job = Vec<String>)]\n\
                       pub struct IndexQueue;\n";
    for (files, lines, import, named, job, marker, declared_in) in [
        (
            in_a_folder,
            "mod commands;\npub use commands::{PostsQueue, PublishCommand};\n",
            "use crate::posts::{",
            &["PostsQueue", "PublishCommand"][..],
            "job: PublishCommand",
            "PostsQueue",
            "posts/commands/publish.rs",
        ),
        (
            &[("command.rs", PUBLISH)][..],
            "mod command;\npub use command::*;\n",
            "use crate::posts::{",
            &["PostsQueue", "PublishCommand"][..],
            "job: PublishCommand",
            "PostsQueue",
            "posts/command.rs",
        ),
        (
            in_a_folder,
            "mod commands;\n",
            "use crate::posts::commands::{",
            &["PostsQueue", "PublishCommand"][..],
            "job: PublishCommand",
            "PostsQueue",
            "posts/commands/publish.rs",
        ),
        (
            &[("command.rs", index_queue)][..],
            "mod command;\npub use command::IndexQueue;\n",
            "use crate::posts::IndexQueue;",
            &["IndexQueue"][..],
            "job: <IndexQueue as nest_rs::queue::Queue>::Job",
            "IndexQueue",
            "posts/command.rs",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let port = port_holding(dir.path(), files, lines);
        let before = files_under(&port);

        let printed = run_ok(dir.path(), &["g", "queue", "posts"]);

        let after = files_under(&port);
        let added: Vec<&PathBuf> = after.keys().filter(|f| !before.contains_key(*f)).collect();
        assert_eq!(
            added,
            ["queue/mod.rs", "queue/module.rs", "queue/processor.rs"].map(Path::new),
            "{lines}"
        );
        for (file, bytes) in &before {
            if file != Path::new("mod.rs") {
                assert_eq!(&after[file], bytes, "{} is left as it was", file.display());
            }
        }
        let sorted = |files: &BTreeMap<PathBuf, Vec<u8>>, added: &[&str]| {
            let index = String::from_utf8(files[Path::new("mod.rs")].clone()).unwrap();
            let mut lines: Vec<String> = index
                .lines()
                .chain(added.iter().copied())
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            lines.sort();
            lines
        };
        assert_eq!(
            sorted(&after, &[]),
            sorted(
                &before,
                &["pub mod queue;", "pub use queue::PostsQueueModule;"]
            )
        );
        let declared: usize = after
            .values()
            .map(|bytes| String::from_utf8_lossy(bytes).matches("queue(name").count())
            .sum();
        assert_eq!(declared, 1, "one queue");
        let processor = fs::read_to_string(port.join("queue/processor.rs")).unwrap();
        let imported = processor
            .lines()
            .find(|line| line.starts_with(import))
            .unwrap_or_else(|| panic!("`{import}`: {processor}"));
        for name in named {
            assert!(imported.contains(name), "{imported}");
        }
        for held in [
            job,
            &format!("#[process(queue = {marker}"),
            "Err(anyhow::anyhow!(",
        ] {
            assert!(processor.contains(held), "`{held}`: {processor}");
        }
        assert!(
            printed.contains(&format!("`jobs.push({marker}, job)`"))
                && printed.contains(declared_in)
                && printed.contains("each job fails"),
            "{printed}"
        );
        if declared_in == "posts/commands/publish.rs" {
            run_ok(dir.path(), &["lint"]);
        }
    }
}

/// A type an adapter writes at the port never takes a name the port holds, declared,
/// imported or brought in by a glob: the run is refused naming it and its file.
#[test]
fn an_adapter_never_declares_at_the_port_a_type_it_names_already() {
    let process = "pub struct ProcessPostCommand;\n";
    let post = "pub struct Post;\n";
    for (generator, files, lines, held, file) in [
        (
            "queue",
            &[][..],
            "pub struct PostsQueue;\n",
            "PostsQueue",
            "posts/mod.rs",
        ),
        (
            "queue",
            &[
                ("commands/mod.rs", "mod process;\npub use process::*;\n"),
                ("commands/process.rs", process),
            ][..],
            "mod commands;\npub use commands::*;\n",
            "ProcessPostCommand",
            "posts/commands/process.rs",
        ),
        (
            "queue",
            &[("commands.rs", process)][..],
            "mod commands;\n",
            "ProcessPostCommand",
            "posts/commands.rs",
        ),
        (
            "events",
            &[("facts.rs", "pub type PostChangedEvent = u8;\n")][..],
            "mod facts;\npub use facts::PostChangedEvent;\n",
            "PostChangedEvent",
            "posts/facts.rs",
        ),
        (
            "graphql",
            &[("author.rs", post)][..],
            "mod author;\npub use author::Post;\n",
            "Post",
            "posts/author.rs",
        ),
        (
            "mcp",
            &[("author.rs", post)][..],
            "mod author;\npub use author::Post;\n",
            "Post",
            "posts/author.rs",
        ),
        (
            "http",
            &[("web.rs", "pub struct PostsHttpModule;\n")][..],
            "mod web;\npub use web::PostsHttpModule;\n",
            "PostsHttpModule",
            "posts/web.rs",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        port_holding(dir.path(), files, lines);
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", generator, "posts"]);

        assert!(
            refused.contains(&format!("already names `{held}`")) && refused.contains(file),
            "`{held}` in {file}: {refused}"
        );
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

#[test]
fn g_queue_refuses_a_queue_its_processor_cannot_name_or_read() {
    for (command, said) in [
        (
            "#[queue(name = \"posts\", job = String)]\nstruct PostsQueue;\n",
            &["cannot name it", "PostsQueue", "posts/command.rs"][..],
        ),
        (
            "use nest_rs::queue::queue;\n\n#[queue(name = \"posts\")]\npub struct PostsQueue;\n",
            &["posts/command.rs", "line 3"][..],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        port_holding(dir.path(), &[("command.rs", command)], "mod command;\n");
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "queue", "posts"]);

        for said in said {
            assert!(refused.contains(said), "`{said}`: {refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

#[test]
fn an_adapter_over_an_edge_the_port_holds_in_a_file_is_refused() {
    for (files, lines, file) in [
        (&[("queue.rs", "")][..], "mod queue;\n", "posts/queue.rs"),
        (&[][..], "mod queue {}\n", "posts/mod.rs"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        port_holding(dir.path(), files, lines);
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "queue", "posts"]);

        assert!(
            refused.contains("queue adapter for `posts` already exists") && refused.contains(file),
            "{refused}"
        );
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

#[test]
fn an_adapter_never_writes_a_module_its_port_holds_another_way() {
    for (generator, files, lines, said) in [
        (
            "queue",
            &[][..],
            "pub mod commands {\n    pub struct ArchivePostCommand;\n}\n",
            &["posts/mod.rs", "`commands` is declared here inline"][..],
        ),
        (
            "queue",
            &[("queue.rs", "")][..],
            "",
            &["module `queue` already exists at", "posts/queue.rs"][..],
        ),
        (
            "queue",
            &[("queue.rs", "")][..],
            "#[cfg(test)]\nmod queue;\n",
            &["module `queue` already exists at", "posts/queue.rs"][..],
        ),
        (
            "queue",
            &[][..],
            "#[cfg(test)]\nmod queue {}\n",
            &[
                "posts/mod.rs",
                "`queue` is declared here for a test build alone",
            ][..],
        ),
        (
            "events",
            &[("event/mod.rs", "")][..],
            "",
            &["module `event` already exists at", "posts/event/mod.rs"][..],
        ),
        (
            "events",
            &[("event.rs", PUBLISHED)][..],
            "",
            &["module `event` already exists at", "posts/event.rs"][..],
        ),
        (
            "queue",
            &[("commands/mod.rs", "")][..],
            "",
            &[
                "module `commands` already exists at",
                "posts/commands/mod.rs",
            ][..],
        ),
        (
            "mcp",
            &[("capability.rs", "pub struct Draft;\n")][..],
            "mod capability;\npub use capability::Draft;\n",
            &[
                "module `capability` already exists at",
                "posts/capability.rs",
            ][..],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let port = port_holding(dir.path(), files, lines);
        let index = fs::read_to_string(port.join("mod.rs")).unwrap();
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", generator, "posts"]);

        for said in said {
            assert!(refused.contains(said), "`{said}`: {refused}");
        }
        if said.contains(&"posts/mod.rs") {
            let at = index
                .lines()
                .position(|line| {
                    lines
                        .lines()
                        .any(|held| held == line && line.contains("mod "))
                })
                .unwrap();
            assert!(refused.contains(&format!("line {}", at + 1)), "{refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

const PUBLISHED: &str = "#[derive(Debug, Clone)]\npub struct PostPublishedEvent {\n    \
                         pub id: String,\n}\n";

/// A port publishing a fact has it listened for, never declared again.
#[test]
fn g_events_listens_for_the_fact_its_port_publishes() {
    let inline = format!("pub mod event {{\n    {PUBLISHED}}}\n");
    for (files, lines, import, declared_in) in [
        (
            &[("event.rs", PUBLISHED)][..],
            "mod event;\npub use event::PostPublishedEvent;\n",
            "use crate::posts::PostPublishedEvent;",
            "posts/event.rs",
        ),
        (
            &[
                (
                    "event/mod.rs",
                    "mod post_published_event;\n\npub use post_published_event::PostPublishedEvent;\n",
                ),
                ("event/post_published_event.rs", PUBLISHED),
            ][..],
            "mod event;\n",
            "use crate::posts::event::PostPublishedEvent;",
            "posts/event/post_published_event.rs",
        ),
        (
            &[][..],
            inline.as_str(),
            "use crate::posts::event::PostPublishedEvent;",
            "posts/mod.rs",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let port = port_holding(dir.path(), files, lines);
        let before = files_under(&port);

        let printed = run_ok(dir.path(), &["g", "events", "posts"]);

        let after = files_under(&port);
        let added: Vec<&PathBuf> = after.keys().filter(|f| !before.contains_key(*f)).collect();
        assert_eq!(
            added,
            ["events/listener.rs", "events/mod.rs", "events/module.rs"].map(Path::new),
            "{lines}"
        );
        for (file, bytes) in &before {
            let edited = ["mod.rs", "module.rs"]
                .map(Path::new)
                .contains(&file.as_path());
            assert_eq!(&after[file] != bytes, edited, "{}", file.display());
        }
        let module = fs::read_to_string(port.join("module.rs")).unwrap();
        assert!(module.contains("imports = [EventsModule]"), "{module}");
        let listener = fs::read_to_string(port.join("events/listener.rs")).unwrap();
        for held in [
            import,
            "async fn on_post_published(",
            "event: PostPublishedEvent)",
        ] {
            assert!(listener.contains(held), "`{held}`: {listener}");
        }
        assert!(
            printed.contains("listens for `PostPublishedEvent`")
                && printed.contains(declared_in)
                && printed.contains("no event was written"),
            "{printed}"
        );
        run_ok(dir.path(), &["lint"]);
    }
}

#[test]
fn g_events_writes_its_own_event_beside_facts_it_cannot_choose_from() {
    const DELETED: &str = "#[derive(Clone)]\npub struct PostDeletedEvent;\n";
    let two = format!("{PUBLISHED}\n{DELETED}");
    let uncloned = "pub struct PostPublishedEvent {\n    pub id: String,\n}\n";
    let event = "mod event;\npub use event::*;\n";
    for (files, lines, facts) in [
        (
            &[("event.rs", two.as_str())][..],
            event,
            &["PostPublishedEvent", "PostDeletedEvent"][..],
        ),
        (
            &[("event.rs", uncloned)][..],
            event,
            &["PostPublishedEvent"][..],
        ),
        (
            &[
                ("post_deleted_event.rs", DELETED),
                ("post_published_event.rs", PUBLISHED),
            ][..],
            "mod post_deleted_event;\nmod post_published_event;\n\
             pub use post_deleted_event::PostDeletedEvent;\n\
             pub use post_published_event::PostPublishedEvent;\n",
            &["PostDeletedEvent", "PostPublishedEvent"][..],
        ),
        (
            &[("post_published_event.rs", uncloned)][..],
            "mod post_published_event;\npub use post_published_event::PostPublishedEvent;\n",
            &["PostPublishedEvent"][..],
        ),
        (
            &[("event.rs", "//! What the port publishes.\n")][..],
            event,
            &[][..],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let port = port_holding(dir.path(), files, lines);

        let printed = run_ok(dir.path(), &["g", "events", "posts"]);

        for (file, source) in files {
            assert_eq!(fs::read_to_string(port.join(file)).unwrap(), *source);
        }
        let given = files.iter().any(|(file, _)| *file == "event.rs");
        assert_eq!(port.join("event.rs").exists(), given, "{lines}");
        let written = fs::read_to_string(port.join("post_changed_event.rs")).unwrap();
        assert!(written.contains("pub struct PostChangedEvent"), "{written}");
        let index = fs::read_to_string(port.join("mod.rs")).unwrap();
        let (declared, bound) = index_of(&index);
        assert!(
            declared.iter().any(|name| name == "post_changed_event")
                && bound.iter().any(|name| name == "PostChangedEvent"),
            "{index}"
        );
        let listener = fs::read_to_string(port.join("events/listener.rs")).unwrap();
        assert!(listener.contains("async fn on_post_changed("), "{listener}");
        assert!(
            printed.contains("crates/features/src/posts/post_changed_event.rs")
                && printed.contains("crates/features/src/posts/mod.rs"),
            "{printed}"
        );
        for fact in facts {
            assert!(printed.contains(&format!("`{fact}`")), "{fact}: {printed}");
        }
        assert_eq!(
            printed.contains("read no type named `…Event`"),
            facts.is_empty(),
            "{printed}"
        );
        run_ok(dir.path(), &["lint"]);
    }
}

/// A second event of that name would leave the port two facts, one never published.
#[test]
fn g_events_refuses_its_port_s_own_fact_no_listener_can_take() {
    for (file, source, lines) in [
        (
            "facts.rs",
            "pub struct PostChangedEvent;\n",
            "mod facts;\npub use facts::PostChangedEvent;\n",
        ),
        (
            "event.rs",
            "#[derive(Clone)]\nstruct PostChangedEvent;\n",
            "mod event;\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        port_holding(dir.path(), &[(file, source)], lines);
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "events", "posts"]);

        for said in [
            "no listener under",
            "`PostChangedEvent`",
            "Clone",
            &format!("posts/{file}"),
        ] {
            assert!(refused.contains(said), "`{said}`: {refused}");
        }
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

#[test]
fn an_events_adapter_deleted_is_generated_again_over_the_event_it_left() {
    let dir = tempfile::tempdir().unwrap();
    let port = port_holding(dir.path(), &[], "");
    run_ok(dir.path(), &["g", "events", "posts"]);
    let whole = files_under(&port);
    fs::remove_dir_all(port.join("events")).unwrap();

    run_ok(dir.path(), &["g", "events", "posts"]);

    assert_eq!(files_under(&port), whole);
}

/// What a refusal says to do, done, is refused no more.
#[test]
fn a_type_renamed_with_its_file_lets_g_queue_write_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let port = port_holding(
        dir.path(),
        &[
            (
                "commands/mod.rs",
                "mod process_post;\n\npub use process_post::ProcessPostCommand;\n",
            ),
            (
                "commands/process_post.rs",
                "pub struct ProcessPostCommand;\n",
            ),
        ],
        "mod commands;\npub use commands::ProcessPostCommand;\n",
    );
    let rename = |from: &str, to: &str| {
        for (file, bytes) in files_under(&port) {
            let renamed = String::from_utf8(bytes).unwrap().replace(from, to);
            fs::write(port.join(file), renamed).unwrap();
        }
    };

    let refused = run_err(dir.path(), &["g", "queue", "posts"]);
    assert!(
        refused.contains("already names `ProcessPostCommand`") && refused.contains("its file"),
        "{refused}"
    );

    rename("ProcessPostCommand", "PublishPostCommand");
    let refused = run_err(dir.path(), &["g", "queue", "posts"]);
    assert!(
        refused.contains("module `process_post` already exists at"),
        "{refused}"
    );

    rename("process_post", "publish_post");
    fs::rename(
        port.join("commands/process_post.rs"),
        port.join("commands/publish_post.rs"),
    )
    .unwrap();
    run_ok(dir.path(), &["g", "queue", "posts"]);
    run_ok(dir.path(), &["lint"]);
}

/// The policy's own `mod.rs` says whether a transport's authz adapter is written, from
/// whatever file it names it.
#[test]
fn an_authz_adapter_is_read_off_the_policy_s_index() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["g", "resource", "posts"]);
    let authz = dir.path().join("crates/features/src/authz");
    let index = authz.join("mod.rs");
    let written = fs::read_to_string(&index).unwrap();

    fs::create_dir_all(authz.join("graphql")).unwrap();
    fs::write(authz.join("graphql/mod.rs"), "").unwrap();
    let before = files_under(dir.path());
    let refused = run_err(dir.path(), &["g", "graphql", "posts"]);
    assert!(
        refused.contains("module `graphql` already exists at")
            && refused.contains("authz/graphql/mod.rs"),
        "{refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    fs::remove_dir_all(authz.join("graphql")).unwrap();

    let held = "pub struct AuthzGraphqlModule;\n";
    fs::write(authz.join("graphql.rs"), held).unwrap();
    let declared = format!("{written}pub mod graphql;\npub use graphql::AuthzGraphqlModule;\n");
    fs::write(&index, &declared).unwrap();
    run_ok(dir.path(), &["g", "graphql", "posts"]);
    assert_eq!(fs::read_to_string(authz.join("graphql.rs")).unwrap(), held);
    assert_eq!(fs::read_to_string(&index).unwrap(), declared);
    assert!(!authz.join("graphql").exists());
}

/// A port its crate does not declare is one no build reads.
#[test]
fn an_adapter_declares_its_port_in_the_features_crate() {
    let dir = tempfile::tempdir().unwrap();
    port_holding(dir.path(), &[], "");
    let lib = dir.path().join("crates/features/src/lib.rs");
    let declared = fs::read_to_string(&lib).unwrap();
    assert!(declared.contains("pub mod posts;\n"), "{declared}");

    let tested = declared.replace("pub mod posts;", "#[cfg(test)]\npub mod posts;");
    fs::write(&lib, &tested).unwrap();
    let before = files_under(dir.path());
    let refused = run_err(dir.path(), &["g", "schedule", "posts"]);
    let line = 1 + tested
        .lines()
        .position(|line| line == "pub mod posts;")
        .unwrap();
    assert!(
        refused.contains("crates/features/src/lib.rs") && refused.contains(&format!("line {line}")),
        "{refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");

    fs::write(&lib, declared.replace("pub mod posts;\n", "")).unwrap();
    run_ok(dir.path(), &["g", "schedule", "posts"]);
    let wired = fs::read_to_string(&lib).unwrap();
    assert_eq!(wired.matches("pub mod posts;").count(), 1, "{wired}");
}

/// What a `use` of a deleted module names is nothing, so the port takes its adapter
/// again without a line moving.
#[test]
fn an_adapter_deleted_is_generated_again() {
    let dir = tempfile::tempdir().unwrap();
    let port = port_holding(dir.path(), &[], "");
    run_ok(dir.path(), &["g", "queue", "posts"]);
    let index = fs::read(port.join("mod.rs")).unwrap();
    fs::remove_dir_all(port.join("queue")).unwrap();
    fs::remove_dir_all(port.join("commands")).unwrap();

    run_ok(dir.path(), &["g", "queue", "posts"]);

    assert_eq!(fs::read(port.join("mod.rs")).unwrap(), index);
    assert!(port.join("commands/process_post.rs").is_file());
}

#[test]
fn g_queue_joins_a_commands_rs_index() {
    let dir = tempfile::tempdir().unwrap();
    let port = port_holding(
        dir.path(),
        &[
            (
                "commands.rs",
                "mod archive;\n\npub use archive::ArchivePostCommand;\n",
            ),
            ("commands/archive.rs", "pub struct ArchivePostCommand;\n"),
        ],
        "mod commands;\npub use commands::ArchivePostCommand;\n",
    );

    run_ok(dir.path(), &["g", "queue", "posts"]);

    assert!(!port.join("commands/mod.rs").exists());
    let (declared, bound) = index_of(&fs::read_to_string(port.join("commands.rs")).unwrap());
    assert_eq!(declared, ["archive", "process_post"]);
    for name in ["ArchivePostCommand", "PostsQueue", "ProcessPostCommand"] {
        assert!(bound.iter().any(|bound| bound == name), "{name}: {bound:?}");
    }
    let (declared, _) = index_of(&fs::read_to_string(port.join("mod.rs")).unwrap());
    let commands = declared.iter().filter(|name| *name == "commands").count();
    assert_eq!(commands, 1, "{declared:?}");
}

/// The modules an index declares, and the names its `use` trees bind.
fn index_of(source: &str) -> (Vec<String>, Vec<String>) {
    fn bind(tree: &syn::UseTree, out: &mut Vec<String>) {
        match tree {
            syn::UseTree::Path(step) => bind(&step.tree, out),
            syn::UseTree::Name(name) => out.push(name.ident.to_string()),
            syn::UseTree::Rename(renamed) => out.push(renamed.rename.to_string()),
            syn::UseTree::Glob(_) => {}
            syn::UseTree::Group(group) => group.items.iter().for_each(|tree| bind(tree, out)),
        }
    }
    let (mut modules, mut bound) = (Vec::new(), Vec::new());
    for item in syn::parse_file(source).expect("parses").items {
        match item {
            syn::Item::Mod(module) => modules.push(module.ident.to_string()),
            syn::Item::Use(import) => bind(&import.tree, &mut bound),
            _ => {}
        }
    }
    (modules, bound)
}

/// The `#[queue]` marker is the destination a typed `push` takes, so it is
/// reachable from the feature's own service.
#[test]
fn generate_queue_adapter_declares_the_queue_marker_at_the_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "queue", "posts", "-p", path]);

    let feature = dir.path().join("crates/features/src/posts");
    let command_rs = fs::read_to_string(feature.join("commands/process_post.rs")).unwrap();
    assert!(
        command_rs.contains("#[queue(name = \"posts\", job = ProcessPostCommand)]")
            && command_rs.contains("pub struct PostsQueue;"),
        "the marker belongs beside the payload it names: {command_rs}"
    );

    let processor_rs = fs::read_to_string(feature.join("queue/processor.rs")).unwrap();
    assert!(
        !processor_rs.contains("pub struct PostsQueue"),
        "and nowhere else: {processor_rs}"
    );
    assert!(processor_rs.contains("#[process(queue = PostsQueue"));

    let mod_rs = fs::read_to_string(feature.join("mod.rs")).unwrap();
    assert!(mod_rs.contains("PostsQueue"), "{mod_rs}");
}

/// The generated processor module imports the port like every sibling adapter;
/// a processor delegating to the port service needs it at boot.
#[test]
fn generate_queue_adapter_module_imports_the_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "queue", "posts", "-p", path]);

    let module_rs =
        fs::read_to_string(dir.path().join("crates/features/src/posts/queue/module.rs")).unwrap();
    assert!(
        module_rs.contains("imports = [PostsModule]"),
        "the queue adapter module must import its port: {module_rs}"
    );

    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(!features_cargo.contains("tracing"), "{features_cargo}");
}

/// The generator wires `RedisQueueModule` and the feature that compiles it,
/// `redis-queue` — `redis` alone is the connection, as `/queue/` documents.
#[test]
fn generate_queue_adapter_brings_the_queue_binding_feature() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "audio", "-p", root]);
    run_ok(dir.path(), &["g", "queue", "audio", "-p", root]);

    let root_cargo = fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
    assert!(root_cargo.contains("\"redis-queue\""), "{root_cargo}");
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(
        features_cargo.contains("\"redis-queue\""),
        "{features_cargo}"
    );
}

/// A queue beside the workspace's database arms the outbox, whose table the
/// framework's migration creates: `g queue` registers it in the migrator the
/// workspace keeps, and leaves a workspace without one alone.
#[test]
fn generate_queue_adapter_registers_the_outbox_migration() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    write_fake_migrations_crate(dir.path());
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "audio", "-p", root]);
    let printed = run_ok(dir.path(), &["g", "queue", "audio", "-p", root]);

    let migrator =
        fs::read_to_string(dir.path().join("crates/migrations/src/migrator.rs")).unwrap();
    assert_eq!(
        migrator
            .matches("Box::new(nest_rs::seaorm::queue::OutboxMigration)")
            .count(),
        1,
        "{migrator}"
    );
    assert!(
        migrator.contains("Box::new(m20260101_000000_init::Migration)"),
        "{migrator}"
    );
    assert!(printed.contains("nestrs run db up"), "{printed}");

    let bare = tempfile::tempdir().unwrap();
    write_fake_workspace(bare.path());
    let root = bare.path().to_str().unwrap();
    run_ok(bare.path(), &["g", "feature", "audio", "-p", root]);
    run_ok(bare.path(), &["g", "queue", "audio", "-p", root]);
    assert!(!bare.path().join("crates/migrations").exists());
}

/// `#[mcp]` expands to names behind the `mcp` feature, so the generator turns
/// the feature on.
#[test]
fn generate_mcp_adapter_enables_the_mcp_feature() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "tools", "-p", root]);
    run_ok(dir.path(), &["g", "mcp", "tools", "-p", root]);

    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(
        features_cargo.contains("nest-rs") && features_cargo.contains("\"mcp\""),
        "`#[mcp]` needs the `mcp` feature: {features_cargo}",
    );
    assert!(
        !features_cargo.contains("seaorm"),
        "a tool over a port with no entity turns on no ORM: {features_cargo}",
    );
    let root_cargo = fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
    assert!(!root_cargo.contains("seaorm"), "{root_cargo}");
}

/// A headless workspace (`default-features = false`) has no `http` until an
/// HTTP adapter asks for it; the entity before it turns on `seaorm` alone.
#[test]
fn generate_http_adapter_enables_the_http_feature_on_a_headless_workspace() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let root_manifest = dir.path().join("Cargo.toml");
    let headless = fs::read_to_string(&root_manifest).unwrap()
        + "\n[workspace.dependencies]\n\
           nest-rs = { version = \"7.0\", default-features = false, features = [\"config\"] }\n";
    fs::write(&root_manifest, headless).unwrap();
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", root]);
    run_ok(dir.path(), &["g", "entity", "posts", "-p", root]);
    run_ok(dir.path(), &["g", "http", "posts", "-p", root]);

    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(
        features_cargo.contains("\"http\""),
        "the controller imports `nest_rs::http`, which the umbrella gates on `http`: \
         {features_cargo}",
    );
}

/// `#[resolver]` expands to names behind the `graphql` feature, so the generator
/// turns the *feature* on rather than adding the entry.
#[test]
fn generate_graphql_adapter_enables_the_guards_graphql_feature() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    let features_cargo_path = dir.path().join("crates/features/Cargo.toml");
    fs::write(
        &features_cargo_path,
        "[package]\nname = \"features\"\n\n[dependencies]\nnest-rs.workspace = true\n",
    )
    .unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    let features_cargo = fs::read_to_string(&features_cargo_path).unwrap();
    assert!(
        features_cargo.contains("nest-rs") && features_cargo.contains("graphql"),
        "the guards crate has to gain the graphql feature: {features_cargo}"
    );
    assert!(
        !features_cargo.contains("seaorm"),
        "an operation over a port with no entity turns on no ORM: {features_cargo}",
    );
    let root_cargo = fs::read_to_string(dir.path().join("Cargo.toml")).unwrap();
    assert!(!root_cargo.contains("seaorm"), "{root_cargo}");

    // A port with no entity gates its operation on the `#[capability]` written
    // beside its service, behind the guards its auth adapter brings.
    let src = dir.path().join("crates/features/src");
    let resolver = fs::read_to_string(src.join("posts/graphql/resolver.rs")).unwrap();
    assert!(
        resolver.contains("#[authorize(Read, Post)]")
            && resolver.contains("#[use_guards(AuthzGuard)]"),
        "{resolver}"
    );
    assert!(
        !resolver.lines().any(|line| line.trim() == "#[public]"),
        "an opening is the developer's line, never the generator's: {resolver}"
    );
    let capability = fs::read_to_string(src.join("posts/capability.rs")).unwrap();
    assert!(
        capability.contains("#[capability]") && capability.contains("pub struct Post;"),
        "{capability}"
    );
    let mod_rs = fs::read_to_string(src.join("posts/mod.rs")).unwrap();
    assert!(
        mod_rs.contains("mod capability;") && mod_rs.contains("pub use capability::Post;"),
        "{mod_rs}"
    );
    let module = fs::read_to_string(src.join("posts/graphql/module.rs")).unwrap();
    assert!(module.contains("AuthzGraphqlModule"), "{module}");
    assert!(
        src.join("authz/ability.rs").is_file(),
        "the guards' adapter lands"
    );
    assert_fits_the_margin(&resolver);
}

/// A generated line, comments included, keeps within rustfmt's margin.
fn assert_fits_the_margin(source: &str) {
    for line in source.lines() {
        assert!(line.chars().count() <= 100, "{line}\n{source}");
    }
}

/// An MCP tool over a port with no entity is gated on the port's `#[capability]`,
/// written once whichever adapter comes first, and `/mcp` gets the guards that
/// attach the ability its gate reads.
#[test]
fn generate_mcp_over_a_feature_port_gates_the_tool_on_the_ports_capability() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);
    let printed = run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let tool = fs::read_to_string(src.join("posts/mcp/tool.rs")).unwrap();
    assert!(tool.contains("#[authorize(Read, Post)]"), "{tool}");
    assert!(
        !tool.lines().any(|line| line.trim() == "#[public]"),
        "an opening is the developer's line, never the generator's: {tool}"
    );
    let module = fs::read_to_string(src.join("posts/mcp/module.rs")).unwrap();
    assert!(module.contains("AuthzMcpModule"), "{module}");
    let mod_rs = fs::read_to_string(src.join("posts/mod.rs")).unwrap();
    assert_eq!(
        mod_rs.matches("pub use capability::Post;").count(),
        1,
        "the second adapter reuses the capability: {mod_rs}"
    );
    assert!(
        printed.contains("ab.can(nest_rs::authz::Action::Read, crate::posts::Post)"),
        "the next step names the grant as `authz/ability.rs` resolves it: {printed}"
    );
    // A tool gated on a `#[capability]` answers no row, so it says it is re-gated on
    // the entity before it answers with rows, never how its rows answer.
    assert!(
        !tool.contains("each row judged for the caller")
            && tool.contains("re-gated on that entity")
            && tool.contains("#[authorize(Read, PostEntity)]")
            && tool.contains("refused rather than handed an empty answer"),
        "{tool}"
    );
    assert_fits_the_margin(&tool);
}

/// A generated tool's header teaches what the word means on every edge: an
/// operation the endpoint's guards cover needs no posture, and `#[public]` admits
/// a caller with no credential, so behind those guards it refuses the boot.
#[test]
fn generate_mcp_says_public_admits_a_caller_with_no_credential() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);

    let tool =
        fs::read_to_string(dir.path().join("crates/features/src/posts/mcp/tool.rs")).unwrap();
    assert!(
        tool.contains("needs no posture") && tool.contains("admits a caller with no credential"),
        "{tool}",
    );
    assert!(
        !tool.contains("declares its own posture") && !tool.contains("the endpoint admitted"),
        "that is the meaning the word no longer has: {tool}",
    );
    assert_fits_the_margin(&tool);
}

/// Over a port that has an entity but no `CrudService`, the operation gates on
/// the entity, and no `#[capability]` is written beside it.
#[test]
fn generate_mcp_over_a_port_with_an_entity_gates_the_tool_on_the_entity() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "entity", "posts", "-p", path]);
    let printed = run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let tool = fs::read_to_string(src.join("posts/mcp/tool.rs")).unwrap();
    assert!(
        tool.contains("#[authorize(Read, PostEntity)]")
            && tool.contains("use crate::posts::{Entity as PostEntity, PostsService};"),
        "{tool}"
    );
    assert!(tool.contains("each row judged for the caller"), "{tool}");
    assert_fits_the_margin(&tool);
    assert!(!src.join("posts/capability.rs").exists());
    assert!(
        printed.contains("ab.can(nest_rs::authz::Action::Read, crate::posts::Entity)"),
        "the resolver's alias resolves nowhere in `authz/ability.rs`: {printed}"
    );
}

/// A port named by its own singular (`blog`) holds its capability in `capability.rs`
/// too: a file named for the capability would be `blog/blog.rs`, a module inside
/// one of the same name, which the scaffold's `clippy -D warnings` refuses.
#[test]
fn the_capability_of_a_port_named_by_its_own_singular_never_repeats_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "blog", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "blog", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let capability = fs::read_to_string(src.join("blog/capability.rs")).unwrap();
    assert!(capability.contains("pub struct Blog;"), "{capability}");
    assert!(!src.join("blog/blog.rs").exists());
    let mod_rs = fs::read_to_string(src.join("blog/mod.rs")).unwrap();
    assert!(
        mod_rs.contains("pub use capability::Blog;") && !mod_rs.contains("mod blog;"),
        "{mod_rs}"
    );
}

/// Every file an adapter generator writes at a port passes the `nestrs lint`
/// the scaffold's `lint` and `ci` recipes run, whatever the port's plural:
/// `duties` names its types `Duty`, which only the singular of its folder
/// reaches, and `audit_queue` ends in an edge's word that names no edge there.
#[test]
fn every_adapter_passes_the_lint_whatever_the_port_s_name() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    for port in ["duties", "audit_queue", "print_queue_v2"] {
        run_ok(dir.path(), &["g", "feature", port, "-p", path]);
        for transport in [
            "http", "graphql", "ws", "queue", "schedule", "mcp", "events",
        ] {
            run_ok(dir.path(), &["g", transport, port, "-p", path]);
        }
        assert!(
            dir.path()
                .join(format!("crates/features/src/{port}/capability.rs"))
                .is_file()
        );
    }
    let linted = run_ok(dir.path(), &["lint", "-p", path]);
    assert!(linted.contains("named for what it declares"), "{linted}");
}

/// The GraphQL twin of `generate_resource_emits_the_guarded_form_…`: over a
/// `g resource` port the resolver is the `#[crud]` form, with the
/// `authz/graphql/` adapter it is enforced through.
#[test]
fn generate_graphql_over_a_resource_emits_the_crud_form_and_its_endpoint_guards() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let resolver = fs::read_to_string(src.join("posts/graphql/resolver.rs")).unwrap();
    assert!(
        !resolver.contains("count()"),
        "a CrudService has no `count()`: {resolver}"
    );
    assert!(
        resolver.contains("#[use_guards(AuthzGuard)]"),
        "DB-backed rows are only reachable behind the ability guard: {resolver}"
    );
    // `AuthnGuard` has no `check_graphql`, so `#[resolver]` would refuse it.
    assert!(
        !resolver
            .lines()
            .any(|line| line.contains("use_guards(") && line.contains("AuthnGuard"))
            && !resolver.contains("use crate::authn::AuthnGuard"),
        "a resolver binds no guard without a GraphQL check: {resolver}"
    );
    assert!(
        resolver.contains("#[crud(service = PostsService)]"),
        "the resource resolver uses the #[crud] form, typed off its service: {resolver}"
    );

    // The entity has to *be* a GraphQL object for the resolver to return it.
    let entity = fs::read_to_string(src.join("posts/entity.rs")).unwrap();
    assert!(
        entity.contains(
            r#"#[expose(
    name = "Post",
    service = crate::posts::PostsService,
    graphql,
    soft_delete,
    timestamps,
)]
"#
        ),
        "{entity}"
    );
    assert!(
        entity.lines().all(|line| line == line.trim_end()),
        "no trailing space for `cargo fmt --check` to refuse: {entity}"
    );

    // The guards `/graphql`'s request runs, and the module that serves it.
    let module = fs::read_to_string(src.join("posts/graphql/module.rs")).unwrap();
    assert!(module.contains("AuthzGraphqlModule"), "{module}");
    let authz_graphql = fs::read_to_string(src.join("authz/graphql/module.rs")).unwrap();
    assert!(
        authz_graphql.contains("EndpointGuards<GraphqlView, (AuthnGuard, AuthzGuard)>"),
        "the endpoint's guards: {authz_graphql}"
    );
    assert!(
        !authz_graphql.contains("forward_principal"),
        "a resolver reads the claims as an `Ambient<Claims>` parameter, with no forwarder: {authz_graphql}"
    );
    assert!(
        !authz_graphql.contains("LoaderScope"),
        "a DataLoader batch carries what its request carries, with no binding: {authz_graphql}"
    );
    let authz_mod = fs::read_to_string(src.join("authz/mod.rs")).unwrap();
    assert!(
        authz_mod.contains("pub use graphql::AuthzGraphqlModule;"),
        "{authz_mod}"
    );

    // Its crates, with the features that make those paths resolve.
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    for needed in ["nest-rs", "async-graphql", "graphql"] {
        assert!(
            features_cargo.contains(needed),
            "{needed}: {features_cargo}"
        );
    }
    assert!(features_cargo.contains("authz"), "{features_cargo}");
}

/// Over a `g resource` port the tool keeps its one shape: no `#[crud]`, no guard
/// of its own beside the endpoint's, and an entity left out of GraphQL, its crates
/// with it, since the `#[crud]` form and the `graphql` flag are `g graphql`'s.
#[test]
fn generate_mcp_over_a_resource_writes_one_gated_tool_and_leaves_the_entity_unflagged() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let tool = fs::read_to_string(src.join("posts/mcp/tool.rs")).unwrap();
    assert_eq!(tool.matches("#[authorize(Read, ").count(), 1, "{tool}");
    assert!(
        !tool.contains("#[crud") && !tool.contains("#[use_guards"),
        "{tool}"
    );
    let entity = fs::read_to_string(src.join("posts/entity.rs")).unwrap();
    assert!(!entity.contains("graphql"), "{entity}");
    let features_cargo = fs::read_to_string(dir.path().join("crates/features/Cargo.toml")).unwrap();
    assert!(
        !features_cargo.contains("async-graphql") && !features_cargo.contains("\"graphql\""),
        "{features_cargo}"
    );
}

/// Over a `#[crud]` port the resolver holds an operation per action, so the next
/// step grants them all, on the entity's path as `authz/ability.rs` names it.
#[test]
fn generate_graphql_over_a_resource_prints_the_grant_its_crud_operations_wait_for() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "articles", "-p", path]);
    let printed = run_ok(dir.path(), &["g", "graphql", "articles", "-p", path]);

    assert!(
        printed.contains("ab.can(nest_rs::authz::Action::Manage, crate::articles::Entity)"),
        "{printed}"
    );
    assert!(
        !printed.contains("ArticleEntity") && !printed.contains("Action::Read"),
        "a single read grant leaves the writes FORBIDDEN: {printed}"
    );
}

/// A second GraphQL adapter reuses the authz adapter the first one created rather
/// than failing on a file that already exists.
#[test]
fn generate_graphql_reuses_an_existing_authz_adapter() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "resource", "tags", "-p", path]);
    run_ok(dir.path(), &["g", "graphql", "tags", "-p", path]);

    let authz_mod =
        fs::read_to_string(dir.path().join("crates/features/src/authz/mod.rs")).unwrap();
    assert_eq!(
        authz_mod.matches("pub mod graphql;").count(),
        1,
        "the index line is written once: {authz_mod}"
    );
}

/// An adapter names its port, and the decorator on its handler brings what
/// serves its edge, so the app importing the adapter serves it and is told
/// nothing more to import; an event's bus is imported by the port that emits it.
#[test]
fn an_adapter_names_no_module_its_edge_runs_on() {
    const RUNTIME: [&str; 6] = [
        "HttpModule",
        "GraphqlModule",
        "WsModule",
        "QueueModule",
        "ScheduleModule",
        "McpModule",
    ];

    for (transport, file) in [
        ("http", "http/module.rs"),
        ("graphql", "graphql/module.rs"),
        ("ws", "ws/module.rs"),
        ("queue", "queue/module.rs"),
        ("schedule", "schedule/module.rs"),
        ("mcp", "mcp/module.rs"),
        ("events", "events/module.rs"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let app = write_fake_app(dir.path(), "api");
        let root = dir.path().to_str().unwrap();

        run_ok(dir.path(), &["g", "feature", "posts", "-p", root]);
        let printed = run_ok(&app, &["g", transport, "posts"]);

        let module_rs =
            fs::read_to_string(dir.path().join("crates/features/src/posts").join(file)).unwrap();
        let imports = module_rs
            .split("imports = [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .unwrap_or_default();
        assert!(
            imports
                .split([',', ' ', '\n'])
                .any(|token| token == "PostsModule"),
            "`g {transport}` imports its port in posts/{file}: {module_rs}",
        );
        let written: Vec<&str> = module_rs
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .collect();
        for ident in RUNTIME {
            assert!(
                !written.contains(&ident),
                "`g {transport}` names {ident}, which its handler brings, in posts/{file}: \
                 {module_rs}",
            );
        }
        assert!(
            !printed.contains("Make sure the app imports"),
            "`g {transport}` wired what serves its edge itself: {printed}",
        );
    }
}

#[test]
fn generate_events_imports_the_bus_into_the_port_that_emits() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let app = write_fake_app(dir.path(), "api");
    let root = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", root]);
    run_ok(&app, &["g", "events", "posts"]);

    let port = fs::read_to_string(dir.path().join("crates/features/src/posts/module.rs")).unwrap();
    assert!(
        port.contains("use nest_rs::events::EventsModule;")
            && port.contains("imports = [EventsModule"),
        "{port}"
    );
}

/// The queue backend is chosen at the app's root, so `g queue` writes its
/// binding there when the app binds none, and leaves a root that binds one as
/// it is.
#[test]
fn generate_queue_writes_the_backend_binding_only_when_the_app_binds_none() {
    for bound in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let app = write_fake_app(dir.path(), "worker");
        let module_rs = app.join("src/module.rs");
        if bound {
            let source = fs::read_to_string(&module_rs).unwrap().replace(
                "        HttpModule,",
                "        HttpModule,\n        RedisModule::for_root(redis()),\n        RedisQueueModule,",
            );
            fs::write(&module_rs, source).unwrap();
        }
        let root = dir.path().to_str().unwrap();

        run_ok(dir.path(), &["g", "feature", "audio", "-p", root]);
        let printed = run_ok(&app, &["g", "queue", "audio"]);

        let module = fs::read_to_string(&module_rs).unwrap();
        assert!(module.contains("        AudioQueueModule,"), "{module}");
        assert_eq!(
            module
                .matches("use nest_rs::redis::RedisQueueModule;")
                .count(),
            usize::from(!bound),
            "the binding is written only where the app has none: {module}",
        );
        assert_eq!(
            module.matches("        RedisQueueModule,").count(),
            1,
            "listed once: {module}",
        );
        assert_eq!(
            module.contains("RedisModule"),
            bound,
            "the binding imports the connection, so only a root's pin names it: {module}",
        );
        assert_eq!(
            printed.contains("beside RedisQueueModule."),
            !bound,
            "the run says what it wrote beside the adapter: {printed}",
        );
        let app_cargo = fs::read_to_string(app.join("Cargo.toml")).unwrap();
        assert!(
            app_cargo.contains("redis-queue"),
            "the app that binds the backend needs the binding's feature: {app_cargo}",
        );
    }
}

/// The binding `g queue` writes imports the connection it runs on, so a root
/// opening any instance of Redis gains the binding alone, and a root binding
/// the queue in any form gains nothing.
#[test]
fn generate_queue_never_writes_the_connection_its_binding_imports() {
    for (root_lines, writes_the_binding) in [
        ("RedisModule<Cache>,", true),
        ("RedisModule::for_root((Cache, cache())),", true),
        ("RedisModule::for_root(redis()),", true),
        ("RedisQueueModule<Jobs>,", false),
        ("RedisModule<Jobs>,\n        RedisQueueModule<Jobs>,", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let app = write_fake_app(dir.path(), "worker");
        let module_rs = app.join("src/module.rs");
        let source = fs::read_to_string(&module_rs).unwrap().replace(
            "        HttpModule,",
            &format!("        HttpModule,\n        {root_lines}"),
        );
        fs::write(&module_rs, source).unwrap();
        let root = dir.path().to_str().unwrap();

        run_ok(dir.path(), &["g", "feature", "audio", "-p", root]);
        let printed = run_ok(dir.path(), &["g", "queue", "audio", "-p", root]);

        let module = fs::read_to_string(&module_rs).unwrap();
        assert!(
            module.contains(&format!("        {root_lines}")),
            "the root's own lines stay: {module}"
        );
        assert!(
            !module.contains("        RedisModule,"),
            "`{root_lines}`: the connection is the binding's to import: {module}",
        );
        assert_eq!(
            module.contains("        RedisQueueModule,"),
            writes_the_binding,
            "`{root_lines}`: {module}",
        );
        let beside = if writes_the_binding {
            ", beside RedisQueueModule"
        } else {
            ""
        };
        assert!(
            printed.contains(&format!("AudioQueueModule is wired into `worker`{beside}.")),
            "`{root_lines}`: the run says what it wrote: {printed}",
        );
    }
}

#[test]
fn generate_adapter_is_rejected_on_rerun() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "http", "posts", "-p", path]);

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["g", "http", "posts", "-p", path])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("already exists"));
}

#[test]
fn generate_adapter_requires_existing_feature() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["g", "ws", "ghost", "-p", dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not found"));
}

/// `g mcp` writes the authz adapter its output and code name, which the
/// generated adapter imports and the app does not.
#[test]
fn generate_mcp_writes_the_authz_adapter_its_own_output_names() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let app = write_fake_app(dir.path(), "api");
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(&app, &["g", "mcp", "posts"]);

    let src = dir.path().join("crates/features/src");
    let authz_module = fs::read_to_string(src.join("authz/mcp/module.rs"))
        .expect("`g mcp` writes authz/mcp/module.rs");
    assert!(
        authz_module.contains("EndpointGuards<McpView, (AuthnGuard, AuthzGuard)>"),
        "the MCP authz adapter declares the endpoint's guards: {authz_module}"
    );
    assert!(
        !authz_module.contains("DataContext"),
        "the edge opens its own units of work; no data context is listed: {authz_module}"
    );

    // An unimported `AuthzMcpModule` leaves `/mcp` deny-all.
    let authz_mod = fs::read_to_string(src.join("authz/mod.rs")).unwrap();
    assert!(
        authz_mod.contains("pub use mcp::AuthzMcpModule;"),
        "{authz_mod}"
    );
    let adapter = fs::read_to_string(src.join("posts/mcp/module.rs")).unwrap();
    assert!(
        adapter.contains("AuthzMcpModule"),
        "the adapter imports AuthzMcpModule: {adapter}"
    );
    let app_module = fs::read_to_string(app.join("src/module.rs")).unwrap();
    assert!(
        !app_module.contains("AuthzMcpModule"),
        "the app lists the adapter, not what it brings: {app_module}"
    );
}

/// A generated gateway is guarded at its upgrade: over a `g feature` port with
/// no auth adapter, `g ws` bootstraps it, and the gateway's adapter imports
/// `AuthzModule`, as an HTTP adapter does — no WebSocket authz adapter of its
/// own.
#[test]
fn generate_ws_over_a_feature_port_guards_the_upgrade_and_bootstraps_its_auth() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);

    let src = dir.path().join("crates/features/src");
    let gateway = fs::read_to_string(src.join("posts/ws/gateway.rs")).unwrap();
    assert!(
        gateway.contains("#[use_guards(AuthnGuard, AuthzGuard)]"),
        "{gateway}"
    );
    assert!(
        !gateway.lines().any(|line| line.trim() == "#[public]"),
        "an opening is the developer's line, and the upgrade's guards cover the message: {gateway}",
    );
    let module = fs::read_to_string(src.join("posts/ws/module.rs")).unwrap();
    assert!(module.contains("AuthzModule"), "{module}");
    assert!(
        !src.join("authz/ws").exists(),
        "a gateway reuses the HTTP pair, through AuthzModule"
    );
}

/// A `#[crud]` controller or resolver runs each call in the unit of work
/// `SeaOrmDatabaseModule` binds, and an app without it is refused at boot: over
/// a CRUD port, `g http` and `g graphql` write the binding beside the adapter
/// into an app that has none, as `g resource` does, and leave one that has it
/// as it is.
#[test]
fn a_crud_adapter_brings_the_data_layer_into_an_app_without_one() {
    for (transport, module) in [
        ("http", "PostsHttpModule"),
        ("graphql", "PostsGraphqlModule"),
    ] {
        for bound in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            write_fake_workspace(dir.path());
            let app = write_fake_app(dir.path(), "api");
            let path = dir.path().to_str().unwrap();
            run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
            let service = dir.path().join("crates/features/src/posts/service.rs");
            let crud = format!(
                "{}\nimpl CrudService for PostsService {{}}\n",
                fs::read_to_string(&service).unwrap()
            );
            fs::write(&service, crud).unwrap();
            let module_rs = app.join("src/module.rs");
            if bound {
                let with_db = fs::read_to_string(&module_rs)
                    .unwrap()
                    .replace("    ],", "        SeaOrmDatabaseModule,\n    ],");
                fs::write(&module_rs, with_db).unwrap();
            }

            let printed = run_ok(&app, &["g", transport, "posts"]);

            let composed = fs::read_to_string(&module_rs).unwrap();
            assert!(
                composed.contains(&format!("        {module},")),
                "`g {transport}` wires {module}: {composed}"
            );
            assert_eq!(
                composed.matches("        SeaOrmDatabaseModule,").count(),
                1,
                "the binding is listed once: {composed}"
            );
            assert!(
                !composed.contains("SeaOrmModule"),
                "the binding imports the pool it runs on: {composed}"
            );
            assert_eq!(
                printed.contains("beside SeaOrmDatabaseModule"),
                !bound,
                "the run says what it wrote beside the adapter: {printed}"
            );
        }
    }
}

/// Over a port whose service is a `CrudService`, the `#[crud]` handler and the
/// unit of work it runs in are `g http`'s and `g graphql`'s: every other edge
/// keeps its one handler and brings no data layer.
#[test]
fn only_http_and_graphql_take_the_crud_handler_and_its_data_layer_over_a_crud_port() {
    for (transport, handler, crud) in [
        ("http", "http/controller.rs", true),
        ("graphql", "graphql/resolver.rs", true),
        ("ws", "ws/gateway.rs", false),
        ("queue", "queue/processor.rs", false),
        ("schedule", "schedule/tasks.rs", false),
        ("mcp", "mcp/tool.rs", false),
        ("events", "events/listener.rs", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let app = write_fake_app(dir.path(), "api");
        let path = dir.path().to_str().unwrap();
        run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
        let feature = dir.path().join("crates/features/src/posts");
        let service = feature.join("service.rs");
        let crud_service = format!(
            "{}\nimpl CrudService for PostsService {{}}\n",
            fs::read_to_string(&service).unwrap()
        );
        fs::write(&service, crud_service).unwrap();

        run_ok(&app, &["g", transport, "posts"]);

        let written = fs::read_to_string(feature.join(handler)).unwrap();
        assert_eq!(
            written.contains("#[crud(service = PostsService)]"),
            crud,
            "`g {transport}`: {written}"
        );
        let composed = fs::read_to_string(app.join("src/module.rs")).unwrap();
        assert_eq!(
            composed.contains("SeaOrmDatabaseModule"),
            crud,
            "`g {transport}`: {composed}"
        );
    }
}

/// Over a CRUD port with no auth adapter, `g graphql` bootstraps one as
/// `g resource` does, and announces it the same way: secrets included.
#[test]
fn generate_graphql_over_a_crud_port_announces_the_auth_adapter_it_bootstraps() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    let service = dir.path().join("crates/features/src/posts/service.rs");
    let crud = format!(
        "{}\nimpl CrudService for PostsService {{}}\n",
        fs::read_to_string(&service).unwrap()
    );
    fs::write(&service, crud).unwrap();

    let printed = run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    assert!(
        dir.path()
            .join("crates/features/src/authz/ability.rs")
            .is_file()
    );
    assert!(
        printed.contains("Also created the auth adapter"),
        "{printed}"
    );
    let var = scaffolded_var("AUTHN", "SECRET");
    for file in [".env.local", ".env.test"] {
        let secret = assigned(&dir.path().join(file), &var).expect("a secret of its own");
        assert!(!printed.contains(&secret), "{printed}");
        assert!(
            printed.contains(&format!("`{file}` holds")),
            "the run says where the secret is:\n{printed}",
        );
    }
}

/// A feature that emits nothing declares no log target (the features rule):
/// neither `g feature`'s port nor `g resource`'s declares one, and `g ws`,
/// whose gateway logs, adds it once, at the top of the port's `mod.rs`.
#[test]
fn only_a_feature_that_logs_declares_its_target() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    let src = dir.path().join("crates/features/src");
    let declares = |feature: &str| {
        fs::read_to_string(src.join(feature).join("mod.rs"))
            .unwrap()
            .matches("pub const TARGET: &str")
            .count()
    };

    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "resource", "orders", "-p", path]);
    assert_eq!(declares("posts"), 0, "a port emits nothing");
    assert_eq!(declares("orders"), 0, "a resource emits nothing");

    run_ok(dir.path(), &["g", "http", "posts", "-p", path]);
    assert_eq!(declares("posts"), 0, "a controller emits nothing");
    run_ok(dir.path(), &["g", "ws", "posts", "-p", path]);
    let index = fs::read_to_string(src.join("posts/mod.rs")).unwrap();
    assert!(
        index.starts_with("pub const TARGET: &str = \"features::posts\";\n"),
        "the gateway logs, so its port declares the target first: {index}"
    );
    assert!(index.contains("pub use ws::PostsWsModule;"), "{index}");
    assert_eq!(declares("posts"), 1);

    run_ok(dir.path(), &["g", "ws", "orders", "-p", path]);
    assert_eq!(declares("orders"), 1, "declared once, by the gateway's run");

    run_ok(dir.path(), &["g", "feature", "notes", "-p", path]);
    let notes = src.join("notes/mod.rs");
    let written = fs::read_to_string(&notes).unwrap();
    let own = "pub(crate) const TARGET: &str = \"features::notes\";";
    fs::write(&notes, format!("{own}\n\n{written}")).unwrap();
    run_ok(dir.path(), &["g", "ws", "notes", "-p", path]);
    let index = fs::read_to_string(&notes).unwrap();
    assert_eq!(
        index.matches("const TARGET").count(),
        1,
        "the port's own, in any visibility: {index}"
    );
}

/// A port keeping its entities in `entities/` has an entity, and `crate::blog::Entity`
/// still names the first: the operation gates on it, and no `#[capability]` lands
/// beside it, on either edge a posture gates.
#[test]
fn an_adapter_over_a_port_keeping_its_entities_in_a_folder_writes_no_capability() {
    for edge in ["mcp", "graphql"] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let path = dir.path().to_str().unwrap();

        run_ok(dir.path(), &["g", "feature", "blog", "-p", path]);
        run_ok(dir.path(), &["g", "entity", "blog/article", "-p", path]);
        run_ok(dir.path(), &["g", "entity", "blog/comment", "-p", path]);
        let printed = run_ok(dir.path(), &["g", edge, "blog", "-p", path]);

        let port = dir.path().join("crates/features/src/blog");
        assert!(
            !port.join("capability.rs").exists(),
            "`g {edge}` wrote a capability beside `entities/`"
        );
        assert!(
            printed.contains("crate::blog::Entity"),
            "`g {edge}` prints the grant the entity takes: {printed}"
        );
    }
}

/// A folder re-exporting no entity flat leaves `crate::blog::Entity` unresolved, so
/// the operation stays on the capability the generator writes: it compiles, and it
/// is gated all the same.
#[test]
fn an_adapter_over_a_folder_re_exporting_no_entity_flat_keeps_the_capability() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "blog", "-p", path]);
    let port = dir.path().join("crates/features/src/blog");
    fs::create_dir_all(port.join("entities")).unwrap();
    fs::write(port.join("entities/mod.rs"), "pub mod article;\n").unwrap();
    fs::write(port.join("entities/article.rs"), "\n").unwrap();
    let index = fs::read_to_string(port.join("mod.rs")).unwrap();
    fs::write(
        port.join("mod.rs"),
        format!("mod entities;\npub use entities::article;\n{index}"),
    )
    .unwrap();

    run_ok(dir.path(), &["g", "mcp", "blog", "-p", path]);

    assert!(port.join("capability.rs").is_file());
}

/// `g entity` moves a resource's `entity.rs` to `entities/`, and `g graphql` still
/// flags the entity the port's `CrudService` names, and no other.
#[test]
fn generate_graphql_flags_the_entity_its_crud_service_names_inside_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "entity", "posts/comments", "-p", path]);

    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    let port = dir.path().join("crates/features/src/posts");
    let post = fs::read_to_string(port.join("entities/post.rs")).unwrap();
    assert!(post.contains("graphql,"), "{post}");
    assert!(
        post.contains("service = crate::posts::PostsService,"),
        "{post}"
    );
    let comment = fs::read_to_string(port.join("entities/comment.rs")).unwrap();
    assert!(!comment.contains("graphql"), "{comment}");
    assert!(!port.join("capability.rs").exists());
}

/// An adapter flags inside its own port: a `CrudService` over another port's entity
/// lands on no file of either, and the run says what the developer writes.
#[test]
fn generate_graphql_over_another_port_s_entity_flags_neither_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "resource", "comments", "-p", path]);
    let features = dir.path().join("crates/features/src");
    let service = features.join("comments/service.rs");
    let source = fs::read_to_string(&service).unwrap();
    let renamed = source.replace(
        "type Entity = Comments;",
        "type Entity = crate::posts::entity::Entity;",
    );
    assert_ne!(renamed, source);
    fs::write(&service, renamed).unwrap();

    let printed = run_ok(dir.path(), &["g", "graphql", "comments", "-p", path]);

    for port in ["comments", "posts"] {
        let entity = fs::read_to_string(features.join(port).join("entity.rs")).unwrap();
        assert!(!entity.contains("graphql"), "{port}: {entity}");
    }
    assert!(
        printed.lines().any(|line| {
            line == "  crates/features/src/comments/service.rs names an entity this run could \
                     not follow to its file: add `#[expose(graphql)]` to the entity, which the \
                     `#[crud]` resolver needs."
        }),
        "{printed}"
    );
}

/// Every file under `root` by its path below it, as text.
fn sources_under(root: &Path) -> BTreeMap<PathBuf, String> {
    files_under(root)
        .into_iter()
        .map(|(file, bytes)| (file, String::from_utf8(bytes).unwrap()))
        .collect()
}

/// `nestrs g graphql posts` over `files`, written in a workspace of their own: what it
/// prints under `Next steps:`, and every file it leaves.
fn graphql_over(files: &BTreeMap<PathBuf, String>) -> (String, BTreeMap<PathBuf, String>) {
    let dir = tempfile::tempdir().unwrap();
    for (file, source) in files {
        let file = dir.path().join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, source).unwrap();
    }
    let printed = run_ok(dir.path(), &["g", "graphql", "posts"]);
    let (_, steps) = printed.split_once("\nNext steps:\n").unwrap();
    (steps.to_owned(), sources_under(dir.path()))
}

/// What the entity's `#[expose]` says decides one file, the entity's own, and at most one
/// next step: every other file, and every other line under `Next steps:`, is the run's
/// over the entity it flags.
#[test]
fn generate_graphql_is_one_run_whatever_the_entity_s_expose_says() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    write_fake_app(dir.path(), "api");
    run_ok(dir.path(), &["g", "resource", "posts"]);
    let generated = sources_under(dir.path());
    let (steps, written) = graphql_over(&generated);
    for file in [
        "Cargo.toml",
        "apps/api/src/module.rs",
        "crates/features/Cargo.toml",
        "crates/features/src/authz/graphql/module.rs",
        "crates/features/src/authz/mod.rs",
        ENTITY,
        "crates/features/src/posts/graphql/resolver.rs",
        "crates/features/src/posts/mod.rs",
    ] {
        let path = Path::new(file);
        assert_ne!(
            written.get(path),
            generated.get(path),
            "the run writes {file}"
        );
    }
    let (granted, rest) = steps.split_once("grants them all.\n").unwrap();

    for (file, from, to, step) in [
        (
            ENTITY,
            HEADER,
            r#"#[expose(name = "Post", graphql, soft_delete, timestamps)]"#,
            None,
        ),
        (
            ENTITY,
            HEADER,
            r#"#[cfg_attr(unix, expose(name = "Post", graphql, soft_delete, timestamps))]
#[cfg_attr(not(unix), expose(name = "Post", graphql, soft_delete, timestamps))]"#,
            None,
        ),
        (
            ENTITY,
            HEADER,
            r#"#[cfg_attr(
    not(feature = "graphql"),
    expose(name = "Post", soft_delete, timestamps)
)]
#[cfg_attr(
    feature = "graphql",
    expose(name = "Post", service = crate::posts::PostsService, graphql, soft_delete, timestamps)
)]"#,
            Some(
                "crates/features/src/posts/entity.rs names `graphql` only under a condition: put \
                 that condition, as a `#[cfg]`, on `pub mod graphql;` and \
                 `pub use graphql::PostsGraphqlModule;` in crates/features/src/posts/mod.rs, or \
                 the features crate does not compile without it.",
            ),
        ),
        (
            ENTITY,
            "#[expose(name = \"Post\", soft_delete, timestamps)]\n",
            "",
            Some(
                "crates/features/src/posts/entity.rs holds no `#[expose(...)]` for this run to \
                 flag: add `#[expose(graphql)]` to the entity, which the `#[crud]` resolver needs.",
            ),
        ),
        (
            SERVICE,
            "use super::entity::{",
            "use other::place::{",
            Some(
                "crates/features/src/posts/service.rs names an entity this run could not follow \
                 to its file: add `#[expose(graphql)]` to the entity, which the `#[crud]` \
                 resolver needs.",
            ),
        ),
    ] {
        let mut files = generated.clone();
        let source = files.get_mut(Path::new(file)).unwrap();
        let edited = source.replace(from, to);
        assert_ne!(edited, *source, "{from}");
        *source = edited;

        let (printed, left) = graphql_over(&files);

        let mut expected = written.clone();
        for kept in [ENTITY, file] {
            expected.insert(PathBuf::from(kept), files[Path::new(kept)].clone());
        }
        assert_eq!(left, expected, "{to}");
        let step = step.map_or_default(|step| format!("  {step}\n"));
        assert_eq!(
            printed,
            format!("{granted}grants them all.\n{step}{rest}"),
            "{to}"
        );
    }
}

/// A port file that does not parse says nothing of what the port holds, so no
/// adapter is written over a guess: the run names the file and its line, and leaves
/// the tree as it found it — at any depth the port's module tree declares it.
#[test]
fn an_adapter_refuses_a_port_file_that_does_not_parse() {
    for broken in [
        "service.rs",
        "mod.rs",
        "services/articles.rs",
        "services/mod.rs",
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        let path = dir.path().to_str().unwrap();
        run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
        let port = dir.path().join("crates/features/src/posts");
        if broken.starts_with("services/") {
            move_service_into_a_folder(&port);
        }
        let file = port.join(broken);
        let source = fs::read_to_string(&file).unwrap();
        let line = source.lines().count() + 1;
        fs::write(&file, format!("{source}fn half(\n")).unwrap();
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "graphql", "posts", "-p", path]);

        assert!(
            refused.contains(broken) && refused.contains(&format!("line {line}")),
            "`{broken}`, line {line}: {refused}"
        );
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

/// An entity whose `#[expose(...)]` does not parse says nothing of the schema it is in,
/// so nothing is written into it: the run names the file and the line, and leaves the
/// tree as it found it.
#[test]
fn generate_graphql_refuses_an_entity_whose_expose_does_not_parse() {
    for (broken, stopped) in [
        (r#"#[expose(name = "Post" soft_delete, timestamps)]"#, 0),
        (
            r#"#[cfg_attr(unix expose(name = "Post", soft_delete, timestamps))]"#,
            0,
        ),
        (
            "#[cfg_attr(\n    feature = \"graphql\"\n    expose(name = \"Post\", graphql, soft_delete, timestamps),\n)]",
            2,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        write_fake_workspace(dir.path());
        run_ok(dir.path(), &["g", "resource", "posts"]);
        let entity = dir.path().join(ENTITY);
        let source = fs::read_to_string(&entity).unwrap().replace(HEADER, broken);
        let (before_header, _) = source.split_once(broken).unwrap();
        let line = before_header.lines().count() + 1 + stopped;
        fs::write(&entity, source).unwrap();
        let before = files_under(dir.path());

        let refused = run_err(dir.path(), &["g", "graphql", "posts"]);

        assert!(
            refused.contains(&format!("posts/entity.rs`, line {line}: ")),
            "{broken}: {refused}"
        );
        assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
    }
}

/// `architecture.md` allows `services/`: a `CrudService` there reads as one, so
/// the port takes the `#[crud]` template under the service's own name, and no
/// `#[capability]`.
#[test]
fn an_adapter_reads_a_crud_service_in_the_services_folder() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    let port = dir.path().join("crates/features/src/posts");
    move_service_into_a_folder(&port);

    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);
    run_ok(dir.path(), &["g", "mcp", "posts", "-p", path]);

    let resolver = fs::read_to_string(port.join("graphql/resolver.rs")).unwrap();
    assert!(
        resolver.contains("#[crud(service = ArticlesService)]"),
        "{resolver}"
    );
    assert!(!port.join("capability.rs").exists());
    let entity = fs::read_to_string(port.join("entity.rs")).unwrap();
    assert!(entity.contains("graphql,"), "{entity}");
    assert!(
        entity.contains("service = crate::posts::ArticlesService,"),
        "{entity}"
    );
    let tool = fs::read_to_string(port.join("mcp/tool.rs")).unwrap();
    assert!(tool.contains("ArticlesService"), "{tool}");
}

/// A `CrudService` is read wherever the port's module tree declares it: in a
/// custom provider's file beside the port's own, as the demo's posts hold one,
/// the port takes the `#[crud]` template under the service's name.
#[test]
fn an_adapter_reads_a_crud_service_wherever_the_port_declares_it() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "resource", "posts", "-p", path]);
    let port = dir.path().join("crates/features/src/posts");
    fs::rename(port.join("service.rs"), port.join("store.rs")).unwrap();
    let index = fs::read_to_string(port.join("mod.rs"))
        .unwrap()
        .replace("mod service;", "mod store;")
        .replace("service::PostsService", "store::PostsService");
    fs::write(port.join("mod.rs"), index).unwrap();

    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    let resolver = fs::read_to_string(port.join("graphql/resolver.rs")).unwrap();
    assert!(
        resolver.contains("#[crud(service = PostsService)]"),
        "{resolver}"
    );
    assert!(!port.join("capability.rs").exists());
    let entity = fs::read_to_string(port.join("entity.rs")).unwrap();
    assert!(entity.contains("graphql,"), "{entity}");
    assert!(
        entity.contains("service = crate::posts::PostsService,"),
        "{entity}"
    );
}

/// A file no `mod` declares is no part of the crate, as the compiler reads it:
/// its `CrudService` is not the port's, and its parse is not the run's.
#[test]
fn an_adapter_reads_no_file_the_port_does_not_declare() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path = dir.path().to_str().unwrap();
    run_ok(dir.path(), &["g", "feature", "posts", "-p", path]);
    let port = dir.path().join("crates/features/src/posts");
    fs::create_dir_all(port.join("services")).unwrap();
    fs::write(
        port.join("services/stale.rs"),
        "impl CrudService for StaleService { type Entity = super::super::entity::Entity; }
fn half(
",
    )
    .unwrap();

    run_ok(dir.path(), &["g", "graphql", "posts", "-p", path]);

    let resolver = fs::read_to_string(port.join("graphql/resolver.rs")).unwrap();
    assert!(!resolver.contains("StaleService"), "{resolver}");
    assert!(!resolver.contains("#[crud("), "{resolver}");
}
