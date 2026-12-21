//! `nestrs docs` — the pages a release ships, and the pin that lets them print.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::harness::{run_ok, write_fake_app, write_fake_workspace};

/// This CLI's release line, `(major, minor)`.
fn cli_line() -> (u64, u64) {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    let major = parts.next().unwrap().parse().unwrap();
    let minor = parts.next().unwrap().parse().unwrap();
    (major, minor)
}

/// Pin `nest-rs` to `req` in the root manifest `write_fake_workspace` wrote.
fn pin(root: &Path, req: &str) {
    let manifest = root.join("Cargo.toml");
    let mut source = fs::read_to_string(&manifest).unwrap();
    source.push_str(&format!(
        "\n[workspace.dependencies]\nnest-rs = \"{req}\"\n"
    ));
    fs::write(manifest, source).unwrap();
}

/// A page as the repository holds it, the bytes the CLI must print.
fn shipped(file: &str) -> Vec<u8> {
    fs::read(format!(
        "{}/{file}",
        concat!(env!("CARGO_MANIFEST_DIR"), "/docs")
    ))
    .unwrap()
}

/// The bytes `nestrs <args>` writes to stdout, asserting success.
fn printed(dir: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "args {args:?} stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// Run `nestrs <args>` asserting it fails having written nothing to stdout, and
/// hand back its stderr.
fn refused(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "args {args:?} stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stdout.is_empty(),
        "args {args:?} wrote to stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8_lossy_owned(output.stderr)
}

#[test]
fn docs_lists_every_page_under_this_cli_s_version() {
    let dir = tempfile::tempdir().unwrap();

    let stdout = run_ok(dir.path(), &["docs"]);

    let first = stdout.lines().next().unwrap();
    assert!(
        first.contains(&format!("NestRS {}", env!("CARGO_PKG_VERSION"))),
        "{first}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("getting-started ") && line.ends_with("Getting started")),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("fundamentals/modules ")),
        "{stdout}"
    );
    assert!(
        !stdout
            .lines()
            .any(|line| line.split_whitespace().next() == Some("404")),
        "{stdout}"
    );
}

#[test]
fn docs_prints_a_page_as_its_release_wrote_it() {
    let dir = tempfile::tempdir().unwrap();

    let page = printed(dir.path(), &["docs", "getting-started"]);

    assert_eq!(page, shipped("getting-started.mdx"));
}

#[test]
fn a_page_is_named_as_a_link_names_it() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        printed(dir.path(), &["docs", "/getting-started/#prerequisites"]),
        shipped("getting-started.mdx"),
    );
    assert_eq!(
        printed(dir.path(), &["docs", "cli"]),
        shipped("cli/index.mdx")
    );
    assert_eq!(
        printed(dir.path(), &["docs", "cli/"]),
        shipped("cli/index.mdx")
    );
    let url = format!(
        "{}/getting-started/#prerequisites",
        env!("CARGO_PKG_HOMEPAGE")
    );
    assert_eq!(
        printed(dir.path(), &["docs", &url]),
        shipped("getting-started.mdx")
    );
    for line in ["main", "8.x"] {
        let url = format!(
            "{}/{line}/getting-started/#prerequisites",
            env!("CARGO_PKG_HOMEPAGE")
        );
        assert_eq!(
            printed(dir.path(), &["docs", &url]),
            shipped("getting-started.mdx"),
            "{url}"
        );
    }
}

#[test]
fn a_project_this_cli_scaffolds_reads_its_docs() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");

    for at in [root.clone(), root.join("apps/hello")] {
        assert_eq!(
            printed(&at, &["docs", "getting-started"]),
            shipped("getting-started.mdx"),
            "from {}",
            at.display()
        );
    }
}

/// `file` beside the workspace root `dir`, as a refusal names it.
fn named(dir: &Path, file: &str) -> String {
    dir.canonicalize().unwrap().join(file).display().to_string()
}

/// A workspace pinning `req`, and its `apps/api`, where the command runs.
fn pinned_project(req: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    pin(dir.path(), req);
    let app = write_fake_app(dir.path(), "api");
    (dir, app)
}

#[track_caller]
fn assert_another_line_is_refused(pinned: &str) {
    let (major, minor) = cli_line();
    let (dir, app) = pinned_project(pinned);

    for args in [
        &["docs"][..],
        &["docs", "getting-started"][..],
        &["docs", "upgrading"][..],
    ] {
        let stderr = refused(&app, args);
        assert!(
            stderr.trim_end().ends_with(&format!(
                "`cargo install --locked nest-rs-cli --version '~{pinned}'`"
            )),
            "{stderr}"
        );
        assert!(
            stderr.contains(&format!("docs of nest-rs {major}.{minor}")),
            "{stderr}"
        );
        assert!(
            stderr.contains(&format!("is on nest-rs {pinned}")),
            "{stderr}"
        );
        // No lock: the manifest is the file the line was read from.
        assert!(
            stderr.contains(&format!("(`{}`)", named(dir.path(), "Cargo.toml"))),
            "{stderr}"
        );
    }
}

#[test]
fn the_project_is_read_at_the_path_given() {
    let (major, minor) = cli_line();
    let other = format!("{major}.{}", minor + 1);
    let (_dir, app) = pinned_project(&other);
    let outside = tempfile::tempdir().unwrap();

    let stderr = refused(outside.path(), &["docs", "-p", app.to_str().unwrap()]);
    assert!(
        stderr.contains(&format!("is on nest-rs {other}")),
        "{stderr}"
    );

    assert_eq!(
        printed(
            &app,
            &[
                "docs",
                "--path",
                outside.path().to_str().unwrap(),
                "getting-started"
            ]
        ),
        shipped("getting-started.mdx")
    );
}

#[test]
fn a_project_on_a_line_published_before_the_command_is_named_no_cli() {
    let (dir, app) = pinned_project("6.1");

    let stderr = refused(&app, &["docs"]);

    assert!(stderr.contains("is on nest-rs 6.1"), "{stderr}");
    assert!(
        stderr.contains(&format!("(`{}`)", named(dir.path(), "Cargo.toml"))),
        "{stderr}"
    );
    assert!(stderr.contains("no CLI ships that line's docs"), "{stderr}");
    assert!(!stderr.contains("cargo install"), "{stderr}");
}

#[test]
fn an_upgrade_guide_prints_in_a_project_on_an_earlier_line() {
    let (_dir, app) = pinned_project("6.1");

    assert_eq!(
        printed(&app, &["docs", "upgrading"]),
        shipped("upgrading.mdx")
    );
    let url = format!(
        "{}/upgrading/#what-fails-if-you-get-it-wrong",
        env!("CARGO_PKG_HOMEPAGE")
    );
    assert_eq!(printed(&app, &["docs", &url]), shipped("upgrading.mdx"));
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["docs", "upgrading"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    for args in [
        &["docs"][..],
        &["docs", "getting-started"][..],
        &["docs", "upgrading-no_page"][..],
    ] {
        let stderr = refused(&app, args);
        assert!(stderr.contains("is on nest-rs 6.1"), "{stderr}");
        assert!(
            stderr.contains("; this CLI's upgrade guides print all the same: "),
            "{stderr}"
        );
        assert!(stderr.contains("`nestrs docs upgrading`"), "{stderr}");
    }
}

/// The `source` a lockfile gives a package from crates.io.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// `root/Cargo.lock`, holding a `nest-rs` per `(version, source)`, its `source`
/// line written only when one is given.
fn lock_of(root: &Path, packages: &[(&str, Option<&str>)]) {
    let mut source = "version = 4\n".to_owned();
    for (version, from) in packages {
        source.push_str(&format!(
            "\n[[package]]\nname = \"nest-rs\"\nversion = \"{version}\"\n"
        ));
        if let Some(from) = from {
            source.push_str(&format!("source = \"{from}\"\n"));
        }
    }
    fs::write(root.join("Cargo.lock"), source).unwrap();
}

/// `root/Cargo.lock`, resolving `nest-rs` to `version` from crates.io.
fn lock(root: &Path, version: &str) {
    lock_of(root, &[(version, Some(CRATES_IO))]);
}

#[test]
fn a_lock_that_is_not_toml_is_refused_by_its_name_alone() {
    let (major, minor) = cli_line();
    let (dir, app) = pinned_project(&format!("{major}.{minor}"));
    fs::write(
        dir.path().join("Cargo.lock"),
        format!(
            "version = 4\n\n[[package]]\nname = \"nest-rs\"\nversion = {major}.{minor}.987654\nsource = \"{CRATES_IO}\"\n"
        ),
    )
    .unwrap();

    for at in [dir.path(), app.as_path()] {
        let stderr = refused(at, &["docs"]);
        assert!(
            stderr.contains(&format!("`{}`", named(dir.path(), "Cargo.lock"))),
            "{stderr}"
        );
        assert!(!stderr.contains("987654"), "{stderr}");
    }
}

#[test]
fn a_root_naming_no_nest_rs_and_its_member_read_one_line() {
    let (major, minor) = cli_line();
    let other = format!("{major}.{}", minor + 1);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_fake_workspace(root);
    let app = write_fake_app(root, "api");
    fs::write(
        app.join("Cargo.toml"),
        format!("[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = \"{other}\"\n"),
    )
    .unwrap();
    lock(root, &format!("{other}.0"));

    for at in [root, app.as_path()] {
        for args in [&["docs"][..], &["docs", "getting-started"][..]] {
            let stderr = refused(at, args);
            assert!(
                stderr.contains(&format!("is on nest-rs {other}")),
                "{stderr}"
            );
            assert!(
                stderr.contains(&format!("(`{}`)", named(root, "Cargo.lock"))),
                "{stderr}"
            );
            assert!(
                stderr
                    .trim_end()
                    .ends_with(&format!("--version '~{other}'`")),
                "{stderr}"
            );
        }
    }
}

#[test]
fn a_root_naming_none_reads_its_lock_alone_and_a_member_its_own_requirement() {
    let (major, minor) = cli_line();
    let member = |root: &Path, req: &str| {
        write_fake_workspace(root);
        let app = write_fake_app(root, "api");
        fs::write(
            app.join("Cargo.toml"),
            format!("[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = \"{req}\"\n"),
        )
        .unwrap();
        app
    };

    // Never built: no lockfile.
    let dir = tempfile::tempdir().unwrap();
    let other = format!("{major}.{}", minor + 1);
    let app = member(dir.path(), &other);
    let stderr = refused(&app, &["docs"]);
    assert!(
        stderr.contains(&format!(
            "is on nest-rs {other} (`{}`)",
            named(&app, "Cargo.toml")
        )),
        "{stderr}"
    );
    assert_eq!(
        printed(dir.path(), &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );

    // A lock the member's requirement no longer admits.
    let dir = tempfile::tempdir().unwrap();
    let app = member(dir.path(), &format!("{major}.{minor}"));
    lock(dir.path(), &format!("{}.0.0", major + 1));
    assert_eq!(
        printed(&app, &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
    let stderr = refused(dir.path(), &["docs"]);
    assert!(
        stderr.contains(&format!(
            "is on nest-rs {}.0 (`{}`)",
            major + 1,
            named(dir.path(), "Cargo.lock")
        )),
        "{stderr}"
    );
}

#[test]
fn a_member_naming_no_nest_rs_reads_its_root_s_lock() {
    let (major, minor) = cli_line();
    let other = format!("{major}.{}", minor + 1);
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let app = write_fake_app(dir.path(), "api");
    lock(dir.path(), &format!("{other}.0"));

    let stderr = refused(&app, &["docs"]);

    assert!(
        stderr.contains(&format!("is on nest-rs {other}")),
        "{stderr}"
    );
}

#[test]
fn a_root_naming_no_nest_rs_on_this_cli_s_line_reads_its_docs() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    lock(dir.path(), env!("CARGO_PKG_VERSION"));

    assert_eq!(
        printed(dir.path(), &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}

/// Where the project's line is not known, the listing and an upgrade guide
/// alike: a guide prints only on a line known to be below the CLI's.
const UNKNOWN_LINE_REFUSES: [&[&str]; 2] = [&["docs"], &["docs", "upgrading"]];

#[test]
fn a_root_whose_lock_holds_several_lines_is_refused() {
    let (major, minor) = cli_line();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_fake_workspace(root);
    let next_major = format!("{}.0.0", major + 1);
    lock_of(
        root,
        &[
            (env!("CARGO_PKG_VERSION"), Some(CRATES_IO)),
            (&next_major, Some(CRATES_IO)),
        ],
    );

    for args in UNKNOWN_LINE_REFUSES {
        let stderr = refused(root, args);

        assert!(
            stderr.contains(&format!(
                "several release lines ({major}.{minor}, {}.0)",
                major + 1
            )),
            "{stderr}"
        );
        assert!(stderr.contains(&named(root, "Cargo.lock")), "{stderr}");
        assert!(stderr.contains(&named(root, "Cargo.toml")), "{stderr}");
        assert!(!stderr.contains("cargo install"), "{stderr}");
    }
}

#[test]
fn a_root_whose_lock_holds_only_a_checkout_reads_this_cli_s() {
    let (major, minor) = cli_line();
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let path_checkout = format!("{major}.{}.0", minor + 1);
    let git_checkout = format!("{}.0.0", major + 1);
    lock_of(
        dir.path(),
        &[
            (&path_checkout, None),
            (
                &git_checkout,
                Some(
                    "git+https://example.invalid/fork?branch=main#0123456789abcdef0123456789abcdef01234567",
                ),
            ),
        ],
    );

    assert_eq!(
        printed(dir.path(), &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}

#[test]
fn a_project_whose_lock_resolves_this_cli_s_line_reads_its_docs() {
    let (major, _) = cli_line();
    let (dir, app) = pinned_project(&format!(">=0.1, <{}.0", major + 1));
    lock(dir.path(), env!("CARGO_PKG_VERSION"));

    assert_eq!(
        printed(&app, &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}

#[test]
fn a_project_whose_lock_resolves_another_line_is_refused_by_its_lock() {
    let (major, minor) = cli_line();
    let (dir, app) = pinned_project(&format!("{major}.{minor}"));
    lock(dir.path(), &format!("{major}.{}.0", minor + 1));

    let stderr = refused(&app, &["docs"]);

    let locked = format!("{major}.{}", minor + 1);
    assert!(
        stderr.contains(&format!("is on nest-rs {locked}")),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("(`{}`)", named(dir.path(), "Cargo.lock"))),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("--version '~{locked}'")),
        "{stderr}"
    );
}

/// `dir/src/lib.rs` and a `dir/Cargo.toml` naming the package `name`, `extra`
/// written inside its `[package]`, and, when `requirement`, requiring any
/// `nest-rs` below this CLI's next major.
fn package(dir: &Path, name: &str, extra: &str, requirement: bool) {
    let (major, _) = cli_line();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "").unwrap();
    let mut source =
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{extra}");
    if requirement {
        source.push_str(&format!(
            "\n[dependencies]\nnest-rs = \">=0.1, <{}.0\"\n",
            major + 1
        ));
    }
    fs::write(dir.join("Cargo.toml"), source).unwrap();
}

/// The workspace root Cargo itself finds for the package in `dir`.
#[expect(
    clippy::disallowed_methods,
    reason = "CARGO is the cargo that runs the suite, set by cargo itself"
)]
fn cargo_root(dir: &Path) -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
    manifest.parent().unwrap().canonicalize().unwrap()
}

#[test]
fn the_lock_read_is_the_one_at_the_root_cargo_finds() {
    let (major, minor) = cli_line();
    for requirement in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().canonicalize().unwrap();
        let layouts = [
            (
                t.join("excluded/w"),
                "[workspace]\nmembers = [\"apps/*\"]\nexclude = [\"examples/legacy\"]\n",
                t.join("excluded/w/examples/legacy"),
                "",
                None,
            ),
            (
                t.join("listed/w"),
                "[workspace]\nmembers = [\"examples/legacy\"]\nexclude = [\"examples\"]\n",
                t.join("listed/w/examples/legacy"),
                "",
                None,
            ),
            (
                t.join("pointed/root"),
                "[workspace]\nmembers = [\"../app\"]\n",
                t.join("pointed/app"),
                "workspace = \"../root\"\n",
                None,
            ),
            (
                t.join("nested/root"),
                "[workspace]\nmembers = [\"../app\", \"../app/inner\"]\n",
                t.join("nested/app/inner"),
                "",
                Some((t.join("nested/app"), "workspace = \"../root\"\n")),
            ),
        ];

        for (workspace, source, package_dir, extra, between) in layouts {
            fs::create_dir_all(&workspace).unwrap();
            fs::write(workspace.join("Cargo.toml"), source).unwrap();
            package(&package_dir, "legacy", extra, requirement);
            let mut dirs = vec![workspace, package_dir.clone()];
            if let Some((dir, extra)) = between {
                package(&dir, "between", extra, false);
                dirs.push(dir);
            }
            let root = cargo_root(&package_dir);
            for at in &dirs {
                if *at == root {
                    lock(at, &format!("{major}.{}.0", minor + 1));
                } else {
                    lock(at, env!("CARGO_PKG_VERSION"));
                }
            }

            let stderr = refused(&package_dir, &["docs"]);

            assert!(
                stderr.contains(&format!("(`{}`)", root.join("Cargo.lock").display())),
                "requirement {requirement}, {}: {stderr}",
                package_dir.display()
            );
        }
    }
}

#[test]
fn a_project_pinning_another_minor_reads_none_of_them() {
    let (major, minor) = cli_line();
    assert_another_line_is_refused(&format!("{major}.{}", minor + 1));
}

#[test]
fn a_project_pinning_another_major_reads_none_of_them() {
    let (major, minor) = cli_line();
    assert_another_line_is_refused(&format!("{}.{minor}", major + 1));
}

#[test]
fn a_pin_naming_no_one_line_is_refused() {
    let (dir, app) = pinned_project(">=6.0, <8.0");

    for args in UNKNOWN_LINE_REFUSES {
        let stderr = refused(&app, args);

        assert_pin_unreadable(&stderr, dir.path(), ">=6.0, <8.0");
    }
}

/// `stderr` is the refusal of `root`'s requirement `req`, naming no one line.
#[track_caller]
fn assert_pin_unreadable(stderr: &str, root: &Path, req: &str) {
    let (major, minor) = cli_line();
    assert_eq!(
        stderr.trim_end(),
        format!(
            "error: `{}` pins nest-rs `{req}`, which names no one release line, and no \
             `Cargo.lock` resolves it to one, so no docs are known to be its own: pin \
             `<major>.<minor>` — this CLI ships the docs of {major}.{minor}",
            named(root, "Cargo.toml")
        )
    );
}

#[test]
fn a_pin_naming_no_one_line_that_its_lock_does_not_resolve_is_refused() {
    let (major, _) = cli_line();
    let req = format!(">={major}.0, <{}.0", major + 1);
    let (dir, app) = pinned_project(&req);
    lock(dir.path(), &format!("{}.0.0", major + 1));

    for args in UNKNOWN_LINE_REFUSES {
        let stderr = refused(&app, args);

        assert_pin_unreadable(&stderr, dir.path(), &req);
    }
}

#[test]
fn a_pin_cargo_spells_otherwise_reads_its_line() {
    let (major, minor) = cli_line();
    let (_dir, app) = pinned_project(&format!("={major}.{minor}.0"));

    assert_eq!(
        printed(&app, &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}

#[test]
fn a_project_pinning_no_version_reads_this_cli_s() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let app = write_fake_app(dir.path(), "api");

    assert_eq!(
        printed(&app, &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}

#[test]
fn a_route_the_site_moved_prints_the_page_it_leads_to() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        printed(dir.path(), &["docs", "rate-limiting"]),
        shipped("throttler/index.mdx")
    );
    let url = format!("{}/rate-limiting/#limits", env!("CARGO_PKG_HOMEPAGE"));
    assert_eq!(
        printed(dir.path(), &["docs", &url]),
        shipped("throttler/index.mdx")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["docs", "rate-limiting"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let index = run_ok(dir.path(), &["docs"]);
    assert!(
        !index
            .lines()
            .any(|line| line.split_whitespace().next() == Some("rate-limiting")),
        "{index}"
    );
}

#[test]
fn a_page_the_release_does_not_hold_is_named() {
    let (major, minor) = cli_line();
    let dir = tempfile::tempdir().unwrap();

    for page in ["no_page", "404"] {
        let stderr = refused(dir.path(), &["docs", page]);
        assert!(
            stderr.contains(&format!(
                "the docs of nest-rs {major}.{minor} hold no page `{page}` — `nestrs docs` lists them"
            )),
            "{stderr}"
        );
    }
}

#[test]
fn docs_is_listed_in_help() {
    let dir = tempfile::tempdir().unwrap();

    let help = run_ok(dir.path(), &["--help"]);

    let command = |name: &str| {
        help.lines()
            .position(|line| line.trim_start().starts_with(&format!("{name} ")))
    };
    let info = command("info").unwrap_or_else(|| panic!("{help}"));
    let docs = command("docs").unwrap_or_else(|| panic!("{help}"));
    assert!(info < docs, "{help}");
}

#[test]
fn docs_help_says_which_release_and_which_links_it_reads() {
    let dir = tempfile::tempdir().unwrap();

    let help = run_ok(dir.path(), &["docs", "--help"]);

    let words = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "at the release the project builds",
        "read off `Cargo.lock` (off `Cargo.toml` before a first build)",
        "the page's nestrs.dev URL with or without `https://`, works as written",
    ] {
        assert!(words.contains(said), "{said:?} in {help}");
    }
}

#[test]
fn docs_help_says_an_upgrade_guide_prints_on_an_earlier_line() {
    let dir = tempfile::tempdir().unwrap();

    let help = run_ok(dir.path(), &["docs", "--help"]);

    let words = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let said = "An upgrade guide (`upgrading`, `upgrading-<name>`) also prints in a project on \
                an earlier line";
    assert!(words.contains(said), "{said:?} in {help}");
}

#[test]
fn what_a_scaffold_s_agents_md_names_prints_in_that_scaffold() {
    let dir = tempfile::tempdir().unwrap();
    run_ok(dir.path(), &["new", "acme"]);
    let root = dir.path().join("acme");

    let agents = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    assert!(agents.contains("`nestrs docs <page>`"), "{agents}");

    let list = run_ok(&root.join("apps/hello"), &["docs"]);
    assert!(
        list.lines()
            .any(|line| line.starts_with("getting-started ")),
        "{list}"
    );
    assert_eq!(
        printed(&root, &["docs", "getting-started"]),
        shipped("getting-started.mdx")
    );
}
