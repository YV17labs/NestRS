use std::path::Path;

use crate::commands::{Registered, queue_db_crates};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult};
use crate::naming::Names;
use crate::port::next_http_port;
use crate::scaffold::{Renderer, Scaffold, ensure_lines, rustfmt};
use crate::templates::{hello, shared, workspace};

use super::run::with_env_prefix;
use super::{queue_agent_files, queue_env_files};

const HELLO_APP_PORT: u16 = 3000;

pub(super) fn scaffold_root(
    output: &Path,
    names: &Names,
    env_prefix: &str,
    dry_run: bool,
) -> CliResult<()> {
    let root = output.join(&names.kebab);
    if root.exists() {
        return Err(CliError::AlreadyExists(root));
    }

    let r = with_env_prefix(Renderer::new(names), env_prefix);
    let mut s = Scaffold::new();

    s.create(root.join("Cargo.toml"), r.render(workspace::ROOT_CARGO));
    s.create(
        root.join("rust-toolchain.toml"),
        r.render(shared::RUST_TOOLCHAIN),
    );
    s.create(root.join("clippy.toml"), r.render(shared::CLIPPY_TOML));
    s.create(root.join("README.md"), r.render(workspace::README));
    // A workspace writes its domain logic in the shared feature library, so the
    // span-target example is rooted there rather than at the app.
    queue_agent_files(&mut s, &root, &r);
    s.create(
        root.join("crates/features/Cargo.toml"),
        r.render(workspace::FEATURES_CARGO),
    );
    queue_db_crates(&mut s, &root, &Registered::default(), true);
    queue_root_files(&mut s, &root, names, env_prefix)?;

    // The first app is always `hello`, whatever the workspace is called.
    let hello_names = Names::parse("hello");
    let hello_r = Renderer::new(&hello_names);
    s.create(
        root.join("crates/features/src/lib.rs"),
        hello_r.render(workspace::FEATURES_LIB),
    );
    queue_hello_feature(
        &mut s,
        &root.join("crates/features/src").join(&hello_names.snake),
        &hello_names,
    );
    queue_app(
        &mut s,
        &root.join("apps").join(&hello_names.kebab),
        &hello_names,
        HELLO_APP_PORT,
        env_prefix,
        true,
    );

    let report = s.apply(dry_run)?;
    if !dry_run {
        rustfmt(&report.rust_files());
    }

    println!(
        "{} nestrs workspace at {}",
        report.verb("Created", "Would create"),
        root.display()
    );
    report.print(output);
    print_root_next_steps(&root);
    Ok(())
}

pub(super) fn scaffold_app(ws: &NestrsWorkspace, names: &Names, dry_run: bool) -> CliResult<()> {
    let root = ws.apps_root().join(&names.kebab);
    if root.exists() {
        return Err(CliError::AppExists {
            name: names.kebab.clone(),
            path: root,
        });
    }
    // A feature already owning the app's name would be clobbered, so refuse.
    if ws.feature_exists(&names.snake) {
        return Err(CliError::FeatureExists {
            name: names.snake.clone(),
            path: ws.feature_root(&names.snake),
        });
    }

    let port = next_http_port(ws)?;
    let mut s = Scaffold::new();
    queue_hello_feature(&mut s, &ws.feature_root(&names.snake), names);
    s.edit(
        ws.features_lib(),
        ensure_lines(vec![
            format!("pub mod {};", names.snake),
            format!("pub use {}::{};", names.snake, names.http_module()),
        ]),
    );
    // The prefix belongs to the environment that runs the app, so it is read
    // from there.
    let env_prefix = crate::context::env_prefix();
    queue_app(&mut s, &root, names, port, &env_prefix, ws.lints);
    queue_root_files(&mut s, &ws.root, names, &env_prefix)?;

    let report = s.apply(dry_run)?;
    if !dry_run {
        rustfmt(&report.rust_files());
    }

    println!(
        "{} workspace app `{}` at {}",
        report.verb("Created", "Would create"),
        names.kebab,
        root.display()
    );
    // A claim about a file on disk, so it is only true once one is.
    println!(
        "HTTP port: {port} ({} in .env)",
        report.verb("set", "would be set"),
    );
    report.print(&ws.root);
    print_app_next_steps(ws, names, port);
    Ok(())
}

/// The app's `hello` feature — port (module + service) plus its HTTP adapter,
/// the shared [`hello`] templates in the workspace's feature layout.
fn queue_hello_feature(s: &mut Scaffold, feature_root: &Path, names: &Names) {
    let r = Renderer::new(names);
    s.create(feature_root.join("mod.rs"), r.render(hello::FEATURE_MOD));
    s.create(
        feature_root.join("module.rs"),
        r.render(hello::FEATURE_MODULE),
    );
    s.create(feature_root.join("service.rs"), r.render(hello::SERVICE));
    s.create(
        feature_root.join("http/mod.rs"),
        r.render(hello::FEATURE_HTTP_MOD),
    );
    s.create(
        feature_root.join("http/module.rs"),
        r.render(hello::FEATURE_HTTP_MODULE),
    );
    s.create(
        feature_root.join("http/controller.rs"),
        r.render(hello::CONTROLLER),
    );
}

/// Queue the app crate at `app_root`; `lints` says whether its workspace
/// declares the lints its manifest inherits.
fn queue_app(
    s: &mut Scaffold,
    app_root: &Path,
    names: &Names,
    port: u16,
    env_prefix: &str,
    lints: bool,
) {
    let r = with_env_prefix(Renderer::new(names), env_prefix).with("port", port.to_string());
    let mut manifest = r.render(workspace::APP_CARGO);
    if lints {
        manifest.push_str(workspace::INHERITED_LINTS);
    }
    s.create(app_root.join("Cargo.toml"), manifest);
    s.create(app_root.join(".env"), r.render(workspace::APP_ENV));
    s.create(app_root.join("src/lib.rs"), r.render(workspace::APP_LIB));
    s.create(app_root.join("src/main.rs"), r.render(workspace::APP_MAIN));
    s.create(
        app_root.join("src/module.rs"),
        r.render(workspace::APP_MODULE),
    );

    // The feature's HTTP module, not the app root, so the suite stays
    // infrastructure-free however the app grows.
    let smoke = r
        .clone()
        .with(
            "smoke_use",
            format!("features::{}::{}", names.snake, names.http_module()),
        )
        .with("smoke_module", names.http_module());
    s.create(
        app_root.join("tests/integration/main.rs"),
        smoke.render(shared::SMOKE),
    );
    // Empty, but present: the test recipes filter on `binary(e2e)`, which
    // nextest refuses to parse when no such binary exists.
    s.create(app_root.join("tests/e2e/main.rs"), r.render(shared::E2E));
}

fn queue_root_files(
    s: &mut Scaffold,
    base: &Path,
    names: &Names,
    env_prefix: &str,
) -> CliResult<()> {
    // Seeded: the Justfile sets the prefix on every process `nestrs run` starts.
    let r = with_env_prefix(Renderer::new(names), env_prefix);
    queue_env_files(s, base, &r)?;
    s.create_if_missing(base.join("Justfile"), r.render(workspace::JUSTFILE));
    s.create_if_missing(base.join("bacon.toml"), workspace::BACON);
    s.create_if_missing(base.join("test.just"), r.render(workspace::TEST_JUSTFILE));
    s.create_if_missing(base.join("db.just"), r.render(shared::DB_JUSTFILE));
    s.create_if_missing(base.join("compose.yml"), r.render(shared::COMPOSE));
    s.create_if_missing(base.join(".gitignore"), r.render(shared::GITIGNORE));
    Ok(())
}

fn print_root_next_steps(root: &Path) {
    println!();
    println!("Mode: workspace (crates/features/ + apps/*)");
    println!();
    println!("Next steps:");
    println!("  cd {}", root.display());
    println!("  nestrs run dev hello");
    println!("  Open http://localhost:{HELLO_APP_PORT}/ in your browser");
    println!();
    println!("Add another app:  nestrs new <name>");
    println!("Add a feature:    nestrs g feature <name>   (then g http <name>)");
    println!("DB-backed CRUD:   nestrs g resource <name>");
}

fn print_app_next_steps(ws: &NestrsWorkspace, names: &Names, port: u16) {
    println!();
    println!("Next steps:");
    println!("  cd {}", ws.root.display());
    println!("  nestrs run dev {}", names.kebab);
    println!("  Open http://localhost:{port}/ in your browser");
}
