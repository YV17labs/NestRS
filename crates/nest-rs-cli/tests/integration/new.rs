//! `nestrs new` — the greenfield workspace, and adding an app to an existing
//! one.

use crate::harness::{
    assert_env_example_points_test_overrides_somewhere_loaded, files_under, run_err, run_ok,
    write_fake_workspace,
};
use std::fs;
use std::path::Path;
use std::process::Command;

/// The `cov` recipe asks for no manual install.
#[track_caller]
fn assert_cov_asks_for_no_manual_install(test_just: &str) {
    assert!(test_just.contains("cov:"), "{test_just}");
    assert!(
        !test_just.contains("rustup component add") && !test_just.contains("cargo install"),
        "the `cov` recipe sends the developer off to install something by hand — \
         `cargo-llvm-cov` is bootstrapped and `llvm-tools-preview` is pinned in \
         `rust-toolchain.toml`: {test_just}",
    );
    assert!(
        test_just.contains("rust-toolchain.toml"),
        "…and it says where the LLVM tools come from: {test_just}",
    );
    assert!(
        test_just.contains("LLVM_COV") && test_just.contains("LLVM_PROFDATA"),
        "…keeping the escape hatch for a toolchain that ignores that file: {test_just}",
    );
}

/// `just --list` renders the **last** comment line above a recipe and nothing
/// else, so that line must open a sentence: the block is one line, or the line
/// before it closed one.
#[track_caller]
fn assert_every_recipe_is_listed_by_a_whole_sentence(test_just: &str) {
    let lines: Vec<&str> = test_just.lines().map(str::trim).collect();
    for (index, line) in lines.iter().enumerate() {
        // A recipe header, and not `_default`, which `--list` hides.
        if line.starts_with('#') || line.starts_with('_') || !line.contains(':') || index < 2 {
            continue;
        }
        let (doc, before) = (lines[index - 1], lines[index - 2]);
        if !doc.starts_with('#') || !before.starts_with('#') {
            continue;
        }
        assert!(
            before.ends_with('.'),
            "`just --list` documents `{line}` with `{doc}`, which continues the \
             line before it — put the one-sentence summary last in the block",
        );
    }
}

/// `clippy` and `rustfmt` are in rustup's default profile only by chance, and
/// `llvm-tools-preview` must follow `channel`: `llvm-profdata` reads only a
/// `.profraw` from the LLVM rustc was built with.
#[track_caller]
fn assert_toolchain_pins_what_the_recipes_shell_out_to(root: &std::path::Path) {
    let toolchain = fs::read_to_string(root.join("rust-toolchain.toml")).unwrap();
    for component in ["clippy", "rustfmt", "llvm-tools-preview"] {
        assert!(
            toolchain.contains(&format!("\"{component}\"")),
            "`rust-toolchain.toml` pins no `{component}`, so a recipe that shells \
             out to it fails on a toolchain that does not happen to carry it: \
             {toolchain}",
        );
    }
}

/// `AGENTS.md` is the only place a generated project states its layout and
/// Asserts the load-bearing parts rather than the prose, and a fully rendered
/// span target.
#[track_caller]
fn assert_agents_md_carries_the_conventions(root: &std::path::Path) {
    let agents = fs::read_to_string(root.join("AGENTS.md")).expect("AGENTS.md is scaffolded");
    assert!(agents.contains("## Layout — two homes"), "{agents}");
    // Claude Code reads CLAUDE.md alone; a symlink would need Developer Mode on
    // Windows.
    let claude = fs::read_to_string(root.join("CLAUDE.md")).expect("CLAUDE.md is scaffolded");
    assert!(claude.contains("@AGENTS.md"), "{claude}");
    // A marker that appears in neither file passes whatever either grows into.
    assert!(
        !claude.contains("## Reserved vocabulary"),
        "CLAUDE.md is the pointer — duplicating the conventions is what drifts:\n{claude}"
    );
    // Right after the opening paragraph, and true whatever the pin moves to: no
    // version and no URL. That it names no page, and links the site in no form,
    // is asked in `templates::tests`.
    let paragraphs: Vec<&str> = agents.split("\n\n").collect();
    assert!(
        paragraphs[1].starts_with("How this project is laid out"),
        "{agents}"
    );
    let docs = paragraphs[2];
    assert!(!docs.chars().any(|c| c.is_ascii_digit()), "{docs}");
    assert!(!docs.contains("://"), "{docs}");
    assert!(!docs.contains("nestrs info"), "{docs}");
    let said = docs.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("a newer CLI still prints its upgrade guides, which the refusal names"),
        "{docs}"
    );
    for command in ["`nestrs docs`", "`nestrs docs <page>`"] {
        assert!(
            docs.contains(command),
            "AGENTS.md must send an agent to {command}, right after its opening paragraph:\n{agents}"
        );
        assert!(
            !claude.contains(command),
            "CLAUDE.md is the pointer, and imports AGENTS.md's {command}:\n{claude}"
        );
    }
    for rule in [
        "## Names — five levels",
        "## Modules — two files, two jobs",
        "## Providers — three questions",
        "## Several of the same role",
        "## Reserved vocabulary",
        "`*_module.rs`",
        "`config.rs`",
    ] {
        assert!(
            agents.contains(rule),
            "AGENTS.md is missing {rule}:\n{agents}"
        );
    }
    assert!(
        agents.contains("## Crates — a type, and a direction"),
        "the crate-type table is what says which crate may depend on which:\n{agents}"
    );
    assert!(
        agents.contains("features::users"),
        "the span-target example must be rendered:\n{agents}"
    );
    assert!(
        !agents.contains("{{"),
        "an unrendered placeholder shipped into AGENTS.md:\n{agents}"
    );
}

#[test]
fn new_workspace_greenfield() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "acme"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let root = dir.path().join("acme");
    assert!(root.join("Cargo.toml").is_file());
    assert!(
        root.join("crates/features/src/hello/http/controller.rs")
            .is_file()
    );
    assert!(root.join("apps/hello/src/module.rs").is_file());
    assert!(!root.join("apps/hello/src/controller.rs").exists());
    assert_the_app_s_main_installs_telemetry(&root.join("apps/hello"));
    // The greeting logs nothing, so its feature declares no log target.
    let hello = fs::read_to_string(root.join("crates/features/src/hello/mod.rs")).unwrap();
    assert!(!hello.contains("TARGET"), "{hello}");
    // An empty `e2e` suite beside it so the nextest filtersets resolve.
    assert!(root.join("apps/hello/tests/integration/main.rs").is_file());
    assert!(root.join("apps/hello/tests/e2e/main.rs").is_file());
    let smoke = fs::read_to_string(root.join("apps/hello/tests/integration/main.rs")).unwrap();
    assert!(
        !smoke.contains("with_test_telemetry"),
        "that builder method is behind an optional feature the scaffold does not enable"
    );
    assert!(root.join("crates/migrations/src/bin/migrate.rs").is_file());
    assert!(root.join("crates/migrations/src/migrator.rs").is_file());
    assert!(root.join("crates/seed/src/main.rs").is_file());
    assert_agents_md_carries_the_conventions(&root);
    assert!(!root.join(".dockerignore").exists());
    assert!(root.join("Justfile").is_file());
    let justfile = fs::read_to_string(root.join("Justfile")).unwrap();
    assert!(justfile.contains("dev app=\"hello\""));
    assert!(!justfile.contains("build-all"));
    assert!(justfile.contains(r#"if app == "--all""#));
    assert!(justfile.contains("mod test"));
    assert!(justfile.contains("mod db"));
    let bacon = fs::read_to_string(root.join("bacon.toml")).unwrap();
    assert!(bacon.contains("\nwatch = [\"locales\"]"), "{bacon}");
    assert_toolchain_pins_what_the_recipes_shell_out_to(&root);

    let test_just = fs::read_to_string(root.join("test.just")).unwrap();
    assert!(test_just.contains("unit:"));
    assert!(test_just.contains("e2e:"));
    assert!(test_just.contains("cargo test --workspace --doc"));
    assert_cov_asks_for_no_manual_install(&test_just);
    assert_every_recipe_is_listed_by_a_whole_sentence(&test_just);
    let db_just = fs::read_to_string(root.join("db.just")).unwrap();
    assert!(db_just.contains("up:"));
    assert!(db_just.contains("reset: fresh seed"));

    let module = fs::read_to_string(root.join("apps/hello/src/module.rs")).unwrap();
    assert!(module.contains("HelloHttpModule"));
    assert!(module.contains("features::hello"));
    assert_the_app_s_own_settings(&root.join("apps/hello"), 3000);

    // The service URLs are read in development and test, so `nestrs run db up`
    // and the e2e suites work out of the box; production reads none.
    let env = fs::read_to_string(root.join(".env")).unwrap();
    assert!(!env.contains("NESTRS_HTTP__PORT"));
    assert!(!env.contains("://"), "{env}");
    for profile in [".env.development", ".env.test"] {
        let file = fs::read_to_string(root.join(profile)).unwrap();
        assert!(file.contains("NESTRS_SEAORM__URL=postgres://"), "{file}");
        assert!(file.contains("NESTRS_REDIS__URL=redis://"), "{file}");
    }
    assert!(
        db_just.contains("export NESTRS_ENV := \"development\""),
        "the db recipes read `.env.development`: {db_just}"
    );
    assert_env_example_points_test_overrides_somewhere_loaded(&root);

    let cargo = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("members = [\"crates/*\", \"apps/*\"]"));
    assert_feature_code_can_log_and_fail(&cargo, &root);
}

/// The features crate declares `tracing` and `anyhow`: the docs write both in
/// feature code. Text-level here; `scaffold.rs` compiles a feature that uses both.
fn assert_feature_code_can_log_and_fail(workspace: &str, root: &std::path::Path) {
    let features = fs::read_to_string(root.join("crates/features/Cargo.toml")).unwrap();
    for dep in ["anyhow", "tracing"] {
        assert!(
            workspace.contains(&format!("\n{dep} = ")),
            "`[workspace.dependencies]` must declare `{dep}`: {workspace}"
        );
        assert!(
            features.contains(&format!("{dep}.workspace = true")),
            "the features crate must declare `{dep}`: {features}"
        );
    }
}

#[test]
fn new_app_inside_nestrs_workspace() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "demo-api"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let app = dir.path().join("apps/demo-api");
    assert!(app.join("src/module.rs").is_file());
    assert!(app.join("src/main.rs").is_file());
    assert!(!app.join("src/controller.rs").exists());

    let module = fs::read_to_string(app.join("src/module.rs")).unwrap();
    assert_the_app_s_own_settings(&app, 3000);

    let feature = dir.path().join("crates/features/src/demo_api");
    assert!(feature.join("service.rs").is_file());
    let controller = fs::read_to_string(feature.join("http/controller.rs")).unwrap();
    assert!(
        controller.contains(r#"#[controller(path = "/")]"#) && controller.contains("#[public]"),
        "the scaffolded app must mount a public GET /: {controller}"
    );
    assert!(
        module.contains("DemoApiHttpModule") && module.contains("features::demo_api"),
        "and the app must import it: {module}"
    );

    let lib = fs::read_to_string(dir.path().join("crates/features/src/lib.rs")).unwrap();
    assert!(lib.contains("pub mod demo_api;"), "features lib.rs: {lib}");
    assert!(lib.contains("pub mod users;"), "features lib.rs: {lib}");

    assert!(app.join("tests/integration/main.rs").is_file());
}

/// `nestrs new posts` where a `posts` feature already exists would clobber
/// product code.
#[test]
fn new_app_refuses_to_reuse_an_existing_feature_name() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    fs::create_dir_all(dir.path().join("crates/features/src/users")).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "users"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(!dir.path().join("apps/users").exists());
}

#[test]
fn new_app_never_writes_its_feature_beside_a_file_of_its_name() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    fs::write(dir.path().join("crates/features/src/posts.rs"), "").unwrap();
    let before = files_under(dir.path());

    let refused = run_err(dir.path(), &["new", "posts"]);

    assert!(
        refused.contains("module `posts` already exists at")
            && refused.contains("crates/features/src/posts.rs"),
        "{refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
}

#[test]
fn new_app_refuses_a_name_rust_gives_a_file_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let before = files_under(dir.path());
    for name in ["lib", "main"] {
        let refused = run_err(dir.path(), &["new", name]);
        assert!(
            refused.contains(&format!("`{name}` is reserved")),
            "{refused}"
        );
        assert_eq!(files_under(dir.path()), before, "{name}");
    }
}

#[test]
fn new_app_picks_next_http_port() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    fs::create_dir_all(dir.path().join("apps/auth/src")).unwrap();
    fs::write(dir.path().join("apps/auth/src/module.rs"), "HttpModule").unwrap();
    fs::write(
        dir.path().join("apps/auth/.env"),
        "NESTRS_HTTP__PORT=3001\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "blog"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_the_app_s_own_settings(&dir.path().join("apps/blog"), 3002);
}

#[test]
fn new_app_inside_workspace_already_exists() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    fs::create_dir_all(dir.path().join("apps/blog")).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "blog"])
        .current_dir(dir.path())
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("already exists"));
    assert!(stderr.contains("blog"));
}

#[test]
fn new_workspace_app_scaffold() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());

    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["new", "blog", "-o"])
        .arg(dir.path())
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let app = dir.path().join("apps/blog");
    assert!(app.join("src/module.rs").is_file());
    assert!(app.join("src/lib.rs").is_file());
    assert!(!app.join("src/controller.rs").exists());
    assert!(dir.path().join(".env").is_file());
    assert!(dir.path().join(".env.development").is_file());
    assert!(dir.path().join("Justfile").is_file());
    assert!(dir.path().join(".gitignore").is_file());
    assert!(dir.path().join("compose.yml").is_file());

    let env = fs::read_to_string(dir.path().join(".env")).unwrap();
    assert!(!env.contains("NESTRS_HTTP__PORT"));

    assert_the_app_s_main_installs_telemetry(&app);
    assert_the_app_s_own_settings(&app, 3000);
}

/// `apps.md`: a deployed app exports OTLP, so `main` holds the one line that
/// installs the exporter and the app's manifest the feature that builds it;
/// the root imports no module for it, and its suite calls nothing.
#[track_caller]
fn assert_the_app_s_main_installs_telemetry(app: &Path) {
    let main = fs::read_to_string(app.join("src/main.rs")).unwrap();
    assert!(
        main.contains("    let _otel = OpenTelemetry::init()?;\n"),
        "{main}"
    );
    assert!(
        main.contains("use nest_rs::opentelemetry::OpenTelemetry;"),
        "{main}"
    );
    let manifest = fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(
        manifest.contains(r#"nest-rs = { workspace = true, features = ["opentelemetry"] }"#),
        "{manifest}"
    );
    let module = fs::read_to_string(app.join("src/module.rs")).unwrap();
    assert!(!module.contains("OpenTelemetryModule"), "{module}");
}

/// The port sits in the app's own `.env`, never pinned in code: a pin would cut
/// the app's whole HTTP namespace off the cascade. The root names no transport,
/// which its HTTP adapter imports. Beside it, the issuer and the audience every
/// token the app mints or verifies names (RFC 9068 §2.2, §4): its own origin,
/// so an app that grows a guard boots with nothing more to write.
#[track_caller]
fn assert_the_app_s_own_settings(app: &Path, port: u16) {
    let module = fs::read_to_string(app.join("src/module.rs")).unwrap();
    assert!(!module.contains("HttpModule::for_root"), "{module}");
    assert!(!module.contains("HttpConfig"), "{module}");
    let own = fs::read_to_string(app.join(".env")).unwrap();
    for setting in [
        format!("NESTRS_HTTP__PORT={port}\n"),
        format!("NESTRS_AUTHN__ISSUER=http://localhost:{port}\n"),
        format!("NESTRS_AUTHN__AUDIENCE=http://localhost:{port}\n"),
    ] {
        assert!(own.contains(&setting), "{setting}{own}");
    }
}

/// The smoke test boots the narrowest module that serves the greeting, so a
/// wired `SeaOrmDatabaseModule` never reaches it.
#[test]
fn the_scaffolded_smoke_test_boots_the_feature_not_the_app_root() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);

    let smoke =
        fs::read_to_string(dir.path().join("acme/apps/hello/tests/integration/main.rs")).unwrap();
    assert!(
        smoke.contains("HelloHttpModule"),
        "the smoke test must boot the feature's HTTP module: {smoke}",
    );
    assert!(
        !smoke.contains("module::<HelloModule>"),
        "booting the app root drags in every connection it later imports: {smoke}",
    );
}

/// `#[config]` carries the `Validate` derive through the framework, so the
/// scaffold writes no `validator` entry: a pin would put a second copy in the
/// graph.
#[test]
fn the_scaffold_leaves_validator_to_the_framework() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let cargo = fs::read_to_string(dir.path().join("acme/Cargo.toml")).unwrap();
    assert!(!cargo.contains("validator"), "{cargo}");
}

/// Cargo warns of any other at each command.
#[test]
fn a_new_workspace_declares_no_dependency_a_member_does_not_name() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");
    let manifest = |path: &Path| -> toml_edit::DocumentMut {
        fs::read_to_string(root.join(path))
            .unwrap()
            .parse()
            .unwrap()
    };
    let members: Vec<_> = files_under(&root)
        .into_keys()
        .filter(|path| path.ends_with("Cargo.toml") && path != Path::new("Cargo.toml"))
        .map(|path| manifest(&path))
        .collect();
    let named = |name: &str| {
        members.iter().any(|member| {
            ["dependencies", "dev-dependencies"]
                .iter()
                .any(|table| member.get(table).is_some_and(|it| it.get(name).is_some()))
        })
    };
    let workspace = manifest(Path::new("Cargo.toml"));
    let declared = workspace["workspace"]["dependencies"].as_table().unwrap();
    let unnamed: Vec<&str> = declared
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !named(name))
        .collect();
    assert_eq!(unnamed, [""; 0]);
}

/// The libraries the transport runs on are its own, and so was the library it
/// replaced: no manifest the scaffold writes names one, so an app reaches HTTP
/// through `nest-rs` alone.
#[test]
fn no_generated_manifest_names_the_server_library() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");
    run_ok(&root, &["new", "blog"]);

    let files = files_under(&root);
    let manifests: Vec<_> = files
        .iter()
        .filter(|(path, _)| path.file_name().is_some_and(|name| name == "Cargo.toml"))
        .collect();
    assert!(manifests.len() > 3, "{:?}", files.keys());
    for (manifest, bytes) in manifests {
        let text = String::from_utf8_lossy(bytes);
        for library in ["poem", "hyper", "multer", "async-compression"] {
            assert!(!text.contains(library), "{}: {text}", manifest.display());
        }
    }
}

/// Raw SQL is the injection class, so a new workspace's clippy names every call
/// writing it where it is written, beside `Repo`'s refusal when it runs, each saying
/// what to write, and says where the opening goes when a derive expands to one.
#[test]
fn a_new_workspace_refuses_raw_sql_through_its_clippy_config() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);

    let written = fs::read_to_string(dir.path().join("acme/clippy.toml")).unwrap();
    assert!(
        written.contains("the opening goes on the module holding the entity"),
        "{written}",
    );
    let config = written.parse::<toml_edit::DocumentMut>().unwrap();
    let held = |key: &str| -> Vec<String> {
        config[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let entry = entry.as_inline_table().unwrap();
                let reason = entry.get("reason").and_then(|reason| reason.as_str());
                assert!(
                    reason.is_some_and(|reason| reason.contains("open it with #[expect]")),
                    "{entry}",
                );
                entry
                    .get("path")
                    .and_then(|path| path.as_str())
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(
        held("disallowed-methods"),
        [
            "sea_query::Expr::cust",
            "sea_query::Expr::cust_with_values",
            "sea_query::Expr::cust_with_expr",
            "sea_query::Expr::cust_with_exprs",
            "sea_query::Expr::Custom",
            "sea_query::Expr::CustomWithExpr",
            "sea_query::Expr::custom_keyword",
            "sea_query::Keyword::Custom",
            "sea_query::Func::cust",
            "sea_query::Func::cast_as",
            "sea_query::ExprTrait::cast_as",
            "sea_query::ExprTrait::as_enum",
            "sea_query::Expr::AsEnum",
            "sea_query::Expr::Constant",
            "sea_query::OptionEnum::None",
            "sea_query::ArrayType::Enum",
            "sea_query::BinOper::Custom",
            "sea_query::PgFunc::json_exists",
            "sea_query::PgFunc::json_value",
            "sea_query::PgFunc::json_query",
            "sea_query::PgFunc::json_table",
            "sea_query::Order::Field",
            "sea_query::SelectStatement::order_by_customs",
            "sea_query::SelectStatement::order_by_customs_with_nulls",
            "sea_query::UpdateStatement::order_by_customs",
            "sea_query::UpdateStatement::order_by_customs_with_nulls",
            "sea_query::DeleteStatement::order_by_customs",
            "sea_query::DeleteStatement::order_by_customs_with_nulls",
            "sea_query::OnConflict::constraint",
            "sea_query::WindowStatement::order_by_customs",
            "sea_query::WindowStatement::order_by_customs_with_nulls",
            "sea_query::WindowStatement::partition_by_custom",
            "sea_query::OverStatement::partition_by_customs",
            "sea_query::OrderedStatement::order_by_customs",
            "sea_query::OrderedStatement::order_by_customs_with_nulls",
        ],
    );
    assert_eq!(held("disallowed-types"), ["sea_query::Enum"]);

    // A migration is DDL an operator runs: the crate's own file replaces that one.
    let migrations = fs::read_to_string(dir.path().join("acme/crates/migrations/clippy.toml"))
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert!(migrations.is_empty(), "{migrations}");
}

/// A value its type marks `#[must_use]` is never discarded in a new workspace:
/// the root denies `clippy::let_underscore_must_use`, and every member the CLI
/// writes inherits it, a second app included.
#[test]
fn every_member_of_a_new_workspace_refuses_a_discarded_must_use_value() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");
    run_ok(&root, &["new", "blog"]);

    let manifest = |path: &str| {
        fs::read_to_string(root.join(path))
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap()
    };
    let workspace = manifest("Cargo.toml");
    let denied = ["workspace", "lints", "clippy", "let_underscore_must_use"]
        .iter()
        .try_fold(workspace.as_item(), |item, key| item.get(key))
        .and_then(toml_edit::Item::as_str);
    assert_eq!(denied, Some("deny"), "{workspace}");
    for member in [
        "crates/features/Cargo.toml",
        "crates/migrations/Cargo.toml",
        "crates/seed/Cargo.toml",
        "apps/hello/Cargo.toml",
        "apps/blog/Cargo.toml",
    ] {
        let doc = manifest(member);
        let inherits = doc
            .get("lints")
            .and_then(|lints| lints.get("workspace"))
            .and_then(toml_edit::Item::as_bool);
        assert_eq!(inherits, Some(true), "{member}: {doc}");
    }
}

/// A workspace an older `nestrs new` wrote declares no lints, and inheriting a
/// table that does not exist fails the build: what the CLI adds to it inherits
/// none.
#[test]
fn what_joins_a_workspace_declaring_no_lints_inherits_none() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    run_ok(dir.path(), &["new", "blog"]);
    run_ok(
        dir.path(),
        &[
            "g",
            "migration",
            "create_widget",
            "-p",
            dir.path().to_str().unwrap(),
        ],
    );

    for member in [
        "apps/blog/Cargo.toml",
        "crates/migrations/Cargo.toml",
        "crates/seed/Cargo.toml",
    ] {
        let manifest = fs::read_to_string(dir.path().join(member)).unwrap();
        assert!(!manifest.contains("[lints]"), "{member}: {manifest}");
    }
}

/// The test harness is a dev-dependency of each app, never a feature of the
/// workspace's `nest-rs`: a release build of any app links none of it.
#[test]
fn the_test_harness_reaches_the_test_suites_alone() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");
    run_ok(&root, &["new", "blog"]);

    let manifest = |path: &str| {
        fs::read_to_string(root.join(path))
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap()
    };
    let features = |doc: &toml_edit::DocumentMut, table: &[&str]| -> Vec<String> {
        let entry = table
            .iter()
            .try_fold(doc.as_item(), |item, key| item.get(key))
            .and_then(|table| table.get("nest-rs"))
            .unwrap_or_else(|| panic!("`{}` names `nest-rs`", table.join(".")));
        entry
            .get("features")
            .and_then(toml_edit::Item::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(|f| f.as_str().map(str::to_owned))
                    .collect()
            })
    };

    let workspace = manifest("Cargo.toml");
    assert!(
        !features(&workspace, &["workspace", "dependencies"]).contains(&"testing".to_owned()),
        "the workspace's `nest-rs` reaches every release build: {workspace}"
    );
    for app in ["apps/hello/Cargo.toml", "apps/blog/Cargo.toml"] {
        let doc = manifest(app);
        assert_eq!(
            features(&doc, &["dev-dependencies"]),
            ["testing"],
            "{app} enables the harness for its suites: {doc}"
        );
    }
}
