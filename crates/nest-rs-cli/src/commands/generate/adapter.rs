//! `nestrs g http|graphql|ws|queue|schedule|mcp|events <feature>` — bolt one
//! transport adapter onto an existing port. One uniform generator parameterised
//! by [`Transport`]: it picks the right templates, imports an event's bus into
//! the port, ensures the transport's crates, wires the feature `mod.rs`, and
//! (inside an app) the app's imports.
//!
//! A `g resource` port exposes a `CrudService` rather than `g feature`'s
//! `count()` stand-in, and its rows are reachable only behind the app's guards:
//! GraphQL and HTTP over one take the `#[crud]` template, and each transport
//! gets its `authz/` adapter ([`auth::authz_for`]) whenever the workspace has a
//! policy to enforce. An HTTP controller and a WebSocket gateway bind the guards
//! over either port shape, and a GraphQL operation and an MCP tool gate on the
//! port's entity, or on a `#[capability]` written beside the service for a port
//! with none — so no generated operation is open by default: the
//! workspace gets its auth adapter first when it has none.
//!
//! A queue the port declares is drained ([`Port::queue`]) and a fact it publishes is
//! listened for ([`Port::fact`]), neither declared again.

use std::path::{Path, PathBuf};

use super::auth;
use super::cargo::{
    adapter_deps, app_host_deps, auth_deps, ensure_features_deps, ensure_workspace_deps,
    graphql_port_deps,
};
use super::migration::{OUTBOX_MIGRATION, queue_framework_entry};
use super::port::{CrudPort, FactPort, Port, QueuePort};
use super::support::{Import, Wiring, data_layer, finish, sentence, wire_into_app, wiring_lines};
use crate::commands::resolve_start;
use crate::context::Context;
use crate::error::{CliError, CliResult, read_if_exists};
use crate::expose::{self, Exposure};
use crate::naming::{Names, Transport, listener_method};
use crate::scaffold::{
    Renderer, Scaffold, Transform, above_every_item, ensure_lines, ensure_module_imports, rel,
};
use crate::templates::adapter;

pub(crate) struct AdapterOptions {
    pub name: String,
    pub path: Option<PathBuf>,
    /// The app to wire into (`--app`).
    pub app: Option<String>,
    pub dry_run: bool,
}

pub(crate) fn run(transport: Transport, opts: AdapterOptions) -> CliResult<()> {
    let ctx = Context::detect(&resolve_start(opts.path))?;
    let ws = ctx.workspace.clone().ok_or(CliError::NotNestrsWorkspace)?;
    let target = ctx.target_app(opts.app.as_deref())?;

    crate::naming::validate_feature_name(&opts.name).map_err(CliError::InvalidFeatureName)?;
    let names = Names::parse(&opts.name);
    if !ws.feature_exists(&names.snake) {
        return Err(CliError::FeatureNotFound {
            name: names.snake.clone(),
        });
    }

    let feature_root = ws.feature_root(&names.snake);
    let dir = feature_root.join(transport.folder());
    let stands = |path: PathBuf| CliError::AdapterExists {
        transport: transport.folder(),
        name: names.snake.clone(),
        path,
    };
    if dir.exists() {
        return Err(stands(dir));
    }

    let tmodule = names.module_for(transport);
    let is_graphql = transport == Transport::Graphql;
    let port = Port::read(&feature_root, &names)?;
    // A port may hold the edge in a file, `queue.rs`, or inline.
    if let Some(held) = port.child(transport.folder()) {
        return Err(stands(held.to_path_buf()));
    }
    let drained = if transport == Transport::Queue {
        port.queue(&names)?
    } else {
        None
    };
    let fact = if transport == Transport::Events {
        port.fact(&names)?
    } else {
        None
    };
    let crud_port = port.crud.is_some();
    // What an operation's posture names: the port's entity, or the capability
    // a port with none declares, written once by the first adapter gating on it.
    let gated_operation = matches!(transport, Transport::Graphql | Transport::Mcp);
    // Named for its kind, never its type: a port named by its own singular would
    // hold `blog/blog.rs`, a module of its own name.
    let capability_file = feature_root.join("capability.rs");
    let writes_capability =
        gated_operation && !port.has_entity && !port.holds_capability(&names.entity());
    // A type of this run's own never takes a name the port holds: beside a declaration or
    // a `use` it does not compile, and over a glob's it changes in silence what the name
    // means.
    let unheld = |index: &[&str], name: String| match port.holder(index, &name) {
        Some(file) => Err(CliError::PortTypeExists {
            feature: names.snake.clone(),
            path: file.to_path_buf(),
            name,
        }),
        None => Ok(()),
    };
    unheld(&[], tmodule.clone())?;
    if writes_capability {
        unheld(&[], names.entity())?;
    }
    if transport == Transport::Events && fact.is_none() {
        unheld(&[], names.event())?;
    }
    if transport == Transport::Queue && drained.is_none() {
        for name in [names.command(), names.queue()] {
            unheld(&[], name.clone())?;
            unheld(&["commands"], name)?;
        }
    }
    let mut r = adapter_renderer(&names, transport, crud_port, port.has_entity);
    if let Some(crud) = &port.crud {
        r = r.with("service", crud.service.clone());
    }
    if let Some(queue) = &drained {
        r = draining(r, queue);
    }
    if let Some(fact) = &fact {
        r = listening(r, fact);
    }
    let (handler_tmpl, module_tmpl) = templates_for(transport, crud_port);
    // A `#[crud]` handler runs every call in a unit of work, so the app gets the
    // data layer beside it, as `g resource` writes it: an app without is refused at
    // boot.
    let needs_unit_of_work = crud_port && matches!(transport, Transport::Http | Transport::Graphql);
    let mut s = Scaffold::new();
    s.create(dir.join(transport.handler_file()), r.render(handler_tmpl));

    // Every transport with an authz adapter scaffolds a guarded handler, which
    // imports that adapter, or the access graph fails the boot on the guards it
    // names.
    let mut module_rs = r.render(module_tmpl);
    let guarded = auth::authz_for(transport);
    if let Some(b) = guarded {
        module_rs = ensure_module_imports(&[(b.feature_path, b.module)])(&module_rs)
            .map_err(CliError::invalid_source(&dir.join("module.rs")))?
            .unwrap_or(module_rs);
    }
    s.create(dir.join("module.rs"), module_rs);
    s.create(dir.join("mod.rs"), r.render(adapter::MOD));

    // The transport's authz adapter, whenever the workspace has a policy to enforce:
    // without it `/graphql` installs no ability and `/mcp` is deny-all.
    let scaffolded_auth = guarded.is_some() && !auth::exists(&ws);
    let mut authz = guarded.filter(|b| !b.written_by_g_auth);
    if let Some(b) = authz
        && !scaffolded_auth
        && b.exists(&ws)?
    {
        authz = None;
    }
    let decls = authz.map_or_default(auth::AuthzAdapter::decls);
    if let Some(authz) = authz {
        authz.queue(&mut s, &ws);
    }
    let mut bootstrapped = None;
    if scaffolded_auth {
        // This run creates `authz/mod.rs`, so its index lines ride in its contents:
        // there is nothing on disk for an `edit` to resolve against.
        bootstrapped = Some(auth::queue(&mut s, &ws, decls)?);
    } else if authz.is_some() {
        s.edit(ws.features_root().join("authz/mod.rs"), ensure_lines(decls));
    }

    let mut port_lines = Vec::new();
    if writes_capability {
        s.create(
            capability_file,
            r.render(crate::templates::feature::CAPABILITY),
        );
        port_lines.push("mod capability;".to_string());
        port_lines.push(format!("pub use capability::{};", names.entity()));
    }
    // The payload and its `#[queue]` marker are a producer↔worker contract, so
    // they live at the port; re-exporting the marker keeps the typed
    // `push(Q, job, ..)` reachable from outside the private `queue::processor`.
    if transport == Transport::Queue && drained.is_none() {
        let commands = feature_root.join("commands");
        let module = names.command_mod();
        let exports = format!("{{{}, {}}}", names.command(), names.queue());
        s.create(
            commands.join(format!("{module}.rs")),
            r.render(adapter::QUEUE_COMMAND),
        );
        match port.index("commands") {
            Some(index) => {
                s.edit(
                    index,
                    ensure_lines(vec![
                        format!("mod {module};"),
                        format!("pub use {module}::{exports};"),
                    ]),
                );
            }
            None => {
                s.create(commands.join("mod.rs"), r.render(adapter::COMMANDS_MOD));
            }
        }
        port_lines.push("mod commands;".to_string());
        port_lines.push(format!("pub use commands::{exports};"));
    }
    // An event is a published fact, so it too is port vocabulary, with no plural
    // folder: `events/` is the edge. Its bus is the port's import, since the
    // service emitting the event injects it.
    let mut port_step = None;
    if transport == Transport::Events {
        let (listener, event) = (names.listener(), names.event());
        if let Some(fact) = &fact {
            port_step = Some(format!(
                "`{listener}` listens for `{}`, which {} declares already, so no event was \
                 written.",
                fact.event,
                rel(&fact.file, &ws.root),
            ));
        } else {
            let facts: Vec<String> = port
                .facts(&names)
                .iter()
                .map(|fact| format!("`{fact}`"))
                .collect();
            let beside = port.child("event").is_some() || !facts.is_empty();
            let module = if beside {
                names.event_mod()
            } else {
                "event".to_owned()
            };
            let file = feature_root.join(format!("{module}.rs"));
            port_step = beside.then(|| {
                let found = if facts.is_empty() {
                    "the port's `event` module, where this run read no type named `…Event`"
                        .to_owned()
                } else {
                    format!("{}, which the port declares already", sentence(&facts))
                };
                format!(
                    "`{event}` is written in {}, beside {found}: a listener takes one fact, \
                     `Clone` and with no generic parameter, that `{}/events/` can name. To \
                     listen for one of the port's own, name it in `{listener}` and delete that \
                     file and its two lines in {}.",
                    rel(&file, &ws.root),
                    names.snake,
                    rel(&feature_root.join("mod.rs"), &ws.root),
                )
            });
            s.create(file, r.render(adapter::EVENTS_EVENT));
            port_lines.push(format!("mod {module};"));
            port_lines.push(format!("pub use {module}::{event};"));
        }
        s.edit(
            feature_root.join("module.rs"),
            ensure_module_imports(&[("nest_rs::events::EventsModule", "EventsModule")]),
        );
    }

    let mut deps = adapter_deps(transport);
    if let Some(authz) = authz {
        deps.extend(authz.deps);
    }
    if is_graphql && let Some(crud) = &port.crud {
        deps.extend(graphql_port_deps());
        port_step = flag_entity(&mut s, &names, crud, &ws.root)?;
    }
    if let Some(queue) = &drained {
        port_step = Some(format!(
            "`{processor}` drains `{marker}`, which {file} declares already, so no payload was \
             written: each job fails, retried then dead-lettered, until `{processor}::handle` \
             does its work.",
            processor = names.processor(),
            marker = queue.marker,
            file = rel(&queue.file, &ws.root),
        ));
    }
    if scaffolded_auth {
        deps.extend(auth_deps());
    }
    // A queue beside the workspace's database arms the outbox, whose table the
    // framework's migration creates.
    let mut workspace_deps = deps.clone();
    let outbox = transport == Transport::Queue
        && queue_framework_entry(&mut s, &ws, &OUTBOX_MIGRATION, &mut workspace_deps)?;
    if !workspace_deps.is_empty() {
        s.edit_manifest(
            ws.root.join("Cargo.toml"),
            ensure_workspace_deps(workspace_deps),
        );
    }
    if !deps.is_empty() {
        s.edit_manifest(ws.features_cargo(), ensure_features_deps(deps));
    }

    // One edit per file: each `s.edit` re-reads the file from disk.
    let mut lib_lines = vec![format!("pub mod {};", names.snake)];
    if scaffolded_auth {
        lib_lines.extend(auth::lib_decls());
    }
    s.edit(ws.features_lib(), ensure_lines(lib_lines));

    // A handler that logs names its feature's target, declared here when the port has
    // none.
    port_lines.push(format!("pub mod {};", transport.folder()));
    port_lines.push(format!("pub use {}::{};", transport.folder(), tmodule));
    let log_target = (transport.logs() && port.holder(&[], "TARGET").is_none())
        .then(|| r.render(crate::templates::feature::TARGET));
    s.edit(
        feature_root.join("mod.rs"),
        ensure_target_and_lines(log_target, port_lines),
    );

    // The edge, and what it runs on that the app's root chooses: the data layer
    // under a `#[crud]` handler, a queue's backend, the token route of the auth
    // adapter this run wrote.
    let edge = Import::new(format!("features::{}::{}", names.snake, tmodule));
    let mut beside = Vec::new();
    if needs_unit_of_work {
        beside.push(data_layer());
    }
    if transport == Transport::Queue {
        beside.push(queue_backend());
    }
    if scaffolded_auth {
        beside.push(auth::app_import());
    }
    let wiring = wire_into_app(&target, &mut s, &edge, &beside)?;
    // The app crate needs the crate owning the binding it now names, or its
    // build fails with `E0433`.
    let host_deps = app_host_deps(transport);
    if let Wiring::Wired { root, .. } = &wiring
        && !host_deps.is_empty()
    {
        s.edit_manifest(root.join("Cargo.toml"), ensure_features_deps(host_deps));
    }

    finish(
        s,
        opts.dry_run,
        &ws.root,
        &format!("the {} adapter for `{}`", transport.folder(), names.snake),
    )?;
    let grant = gated_operation.then(|| {
        if is_graphql && crud_port {
            Grant::EveryAction(r.render("crate::{{snake}}::Entity"))
        } else {
            Grant::Read(r.render("{{granted}}"))
        }
    });
    let marker = drained.map_or_else(|| names.queue(), |queue| queue.marker);
    print_next_steps(
        transport,
        &marker,
        Placed {
            wiring: &wiring,
            edge: &edge,
            beside: &beside,
        },
        authz,
        grant,
        port_step.as_deref(),
    );
    if outbox {
        println!(
            "  The outbox's migration (`{}`) is registered in crates/migrations: its \
             table keeps a job pushed inside a transaction until the commit. Apply it \
             with `nestrs run db up`.",
            OUTBOX_MIGRATION.name()
        );
    }
    if let Some(secrets) = &bootstrapped {
        auth::print_bootstrapped(secrets);
    }
    Ok(())
}

/// Queue `#[expose(graphql)]`, which makes the entity `crud` names a GraphQL object,
/// and beside it the entity's service. Answers the next step it leaves, if any: for an
/// entity it cannot follow to a file or finds no attribute over, and for one a build
/// keeps out of the schema, where the adapter this run writes does not compile. An
/// `#[expose(...)]` that does not parse refuses the run: what it says of the schema
/// cannot be told from its saying nothing.
fn flag_entity(
    s: &mut Scaffold,
    names: &Names,
    crud: &CrudPort,
    base: &Path,
) -> CliResult<Option<String>> {
    let by_hand = |why: String| {
        Some(format!(
            "{why}: add `#[expose(graphql)]` to the entity, which the `#[crud]` resolver needs."
        ))
    };
    let source = match &crud.entity {
        Some(entity) => read_if_exists(entity)?,
        None => None,
    };
    let (Some(entity), Some(source)) = (&crud.entity, source) else {
        return Ok(by_hand(format!(
            "{} names an entity this run could not follow to its file",
            rel(&crud.file, base)
        )));
    };
    let service = format!("crate::{}::{}", names.snake, crud.service);
    let found = expose::flag(&source, &service).map_err(CliError::invalid_port_file(entity))?;
    Ok(match found {
        Exposure::Absent => by_hand(format!(
            "{} holds no `#[expose(...)]` for this run to flag",
            rel(entity, base)
        )),
        Exposure::InPart => Some(format!(
            "{} names `graphql` only under a condition: put that condition, as a `#[cfg]`, on \
             `pub mod graphql;` and `pub use graphql::{};` in crates/features/src/{}/mod.rs, or \
             the features crate does not compile without it.",
            rel(entity, base),
            names.module_for(Transport::Graphql),
            names.snake,
        )),
        Exposure::Whole => None,
        Exposure::Flagged(flagged) => {
            s.edit(entity, Box::new(move |_| Ok(Some(flagged.clone()))));
            None
        }
    })
}

/// What an adapter for `transport` over `names`' port is written with: the
/// port's names, the transport's, the handler a `CrudService` port takes, and
/// what its operation is gated on — the port's entity, or, over a port with
/// none, the `#[capability]` written beside its service.
pub(crate) fn adapter_renderer(
    names: &Names,
    transport: Transport,
    crud_port: bool,
    port_entity: bool,
) -> Renderer {
    let mut r = Renderer::new(names)
        .with("handler", names.handler_for(transport))
        .with("handler_mod", transport.handler_mod())
        .with("tmodule", names.module_for(transport))
        .with("queue_use", "crate::{{snake}}::{{{command}}, {{queue}}}")
        .with("job", "{{command}}")
        .with("job_body", adapter::QUEUE_JOB_SETTLED)
        .with("event_use", "crate::{{snake}}::{{event}}")
        .with("on", listener_method(&names.event()));
    for (key, value) in crate::templates::crud::crud_vars(crud_port, transport) {
        r = r.with(key, value);
    }
    if port_entity {
        let note = if transport == Transport::Mcp {
            [adapter::GATED_ON_ENTITY, adapter::ROWS_AS_JSON].join("\n")
        } else {
            adapter::GATED_ON_ENTITY.to_owned()
        };
        r.with("gated", "{{entity}}Entity")
            .with("gated_use", "Entity as {{entity}}Entity")
            .with("granted", "crate::{{snake}}::Entity")
            .with("posture_note", note)
    } else {
        r.with("gated", "{{entity}}")
            .with("gated_use", "{{entity}}")
            .with("granted", "crate::{{snake}}::{{entity}}")
            .with("posture_note", adapter::GATED_ON_CAPABILITY)
    }
}

/// `r` over the queue the port declares: its marker and its payload, imported from where
/// `queue/` names them, and each job failed until its work is written.
fn draining(r: Renderer, queue: &QueuePort) -> Renderer {
    let (named, job) = match &queue.payload {
        Some(payload) => (format!("{{{payload}, {}}}", queue.marker), payload.clone()),
        None => (
            queue.marker.clone(),
            format!("<{} as nest_rs::queue::Queue>::Job", queue.marker),
        ),
    };
    r.with("queue", queue.marker.clone())
        .with("queue_use", format!("{}::{named}", queue.from))
        .with("job", job)
        .with("job_body", adapter::QUEUE_JOB_FAILED)
}

/// `r` over the fact the port publishes, imported from where `events/` names it.
fn listening(r: Renderer, fact: &FactPort) -> Renderer {
    r.with("event", fact.event.clone())
        .with("event_use", format!("{}::{}", fact.from, fact.event))
        .with("on", listener_method(&fact.event))
}

/// `target` above every item of a port's `mod.rs`, below its `//!`, and `lines` in
/// place — one transform, since the file takes one edit.
fn ensure_target_and_lines(target: Option<String>, lines: Vec<String>) -> Transform {
    let lines = ensure_lines(lines);
    Box::new(move |current: &str| {
        let wired = lines(current)?;
        let Some(target) = &target else {
            return Ok(wired);
        };
        above_every_item(wired.as_deref().unwrap_or(current), target).map(Some)
    })
}

/// The handler skeleton, and the `module.rs` that serves it.
///
/// A `g resource` port's `CrudService` has no `count()`, so each transport has
/// a CRUD twin: GraphQL and HTTP the guarded `#[crud]` shape, the rest stubs,
/// since their reads need an ambient ability a skeleton must not fabricate.
pub(crate) fn templates_for(transport: Transport, crud_port: bool) -> (&'static str, &'static str) {
    match (transport, crud_port) {
        (Transport::Graphql, true) => (adapter::GRAPHQL_RESOLVER_CRUD, adapter::MODULE),
        (Transport::Http, true) => (crate::templates::resource::HTTP_CONTROLLER, adapter::MODULE),
        // The rest render one template either way; the differing handler arrives as
        // `crud_vars`.
        (Transport::Queue, _) => (adapter::QUEUE_PROCESSOR, adapter::MODULE),
        (Transport::Http, false) => (adapter::HTTP_CONTROLLER, adapter::MODULE),
        (Transport::Graphql, false) => (adapter::GRAPHQL_RESOLVER, adapter::MODULE),
        (Transport::Ws, _) => (adapter::WS_GATEWAY, adapter::MODULE),
        (Transport::Schedule, _) => (adapter::SCHEDULE_TASKS, adapter::MODULE),
        (Transport::Mcp, _) => (adapter::MCP_TOOL, adapter::MODULE),
        (Transport::Events, _) => (adapter::EVENTS_LISTENER, adapter::MODULE),
    }
}

/// What an app binds at its root to run a queue adapter's jobs: the backend
/// is the composition's choice, so no adapter imports it, and the generator
/// writes it into the root that binds none. It imports the connection it runs on.
fn queue_backend() -> Import {
    Import::new("nest_rs::redis::RedisQueueModule")
}

/// What a generated GraphQL or MCP adapter waits for in `authz/ability.rs`,
/// what it grants named by the path that resolves there.
enum Grant {
    /// The one operation of a single-operation template, under `Read`.
    Read(String),
    /// The `#[crud]` resolver's operations, each under its own action.
    EveryAction(String),
}

/// Where the adapter went: the wiring, the edge, and what was written or is to
/// be written beside it.
struct Placed<'a> {
    wiring: &'a Wiring,
    edge: &'a Import,
    beside: &'a [Import],
}

fn print_next_steps(
    transport: Transport,
    marker: &str,
    placed: Placed<'_>,
    authz: Option<&'static auth::AuthzAdapter>,
    grant: Option<Grant>,
    port_step: Option<&str>,
) {
    println!();
    println!("Next steps:");
    for line in wiring_lines(placed.wiring, placed.edge, placed.beside) {
        println!("  {line}");
    }
    if transport == Transport::Queue {
        println!(
            "  Push from a provider injecting Arc<nest_rs::queue::Jobs>: \
             `jobs.push({marker}, job)`. The app that pushes imports \
             nest_rs::redis::RedisQueueModule."
        );
    }
    match grant {
        Some(Grant::Read(granted)) => println!(
            "  The operation is gated on `{granted}`: it answers FORBIDDEN until \
             AuthzAbility grants it in crates/features/src/authz/ability.rs, \
             `ab.can(nest_rs::authz::Action::Read, {granted});`."
        ),
        Some(Grant::EveryAction(entity)) => println!(
            "  Each operation #[crud] writes is gated on `{entity}` under its own action: \
             each answers FORBIDDEN until AuthzAbility grants that action in \
             crates/features/src/authz/ability.rs, and \
             `ab.can(nest_rs::authz::Action::Manage, {entity});` grants them all."
        ),
        None => {}
    }
    if let Some(step) = port_step {
        println!("  {step}");
    }
    if let Some(authz) = authz {
        println!();
        println!(
            "Also created the {} authz adapter (crates/features/src/authz/{}/):",
            transport.folder(),
            authz.dir,
        );
        for line in authz.rationale {
            println!("  {line}");
        }
    }
}
