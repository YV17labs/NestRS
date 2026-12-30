//! A workspace `nestrs new` writes, the generators run over it, and the cargo
//! that builds it against this working tree — what the integration suite's
//! scaffold tests and the e2e suite's tutorial replay share.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The repository root, from this crate's manifest directory.
pub(crate) fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repo root resolves")
}

/// Run `nestrs <args…>` with cwd at `dir` and `env` on the process, asserting
/// success, and hand back what it printed.
///
/// The environment is explicit: the CLI reads the project's env prefix from its
/// own.
pub(crate) fn nestrs(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(args)
        .current_dir(dir)
        .envs(env.iter().copied())
        .output()
        .expect("the nestrs binary runs");
    assert!(
        output.status.success(),
        "`nestrs {}` failed:\n{}{}",
        args.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    String::from_utf8_lossy_owned(output.stdout)
}

/// Point the generated `nest-rs` requirement at this working tree.
///
/// The version under development is not on crates.io, and the registry would
/// prove yesterday's release. The umbrella alone is enough: its siblings resolve
/// through the repo's paths.
pub(crate) fn patch_to_working_tree(workspace: &Path) {
    let manifest = workspace.join("Cargo.toml");
    let mut raw = std::fs::read_to_string(&manifest).expect("the generated manifest is readable");
    raw.push_str(&format!(
        "\n[patch.crates-io]\nnest-rs = {{ path = \"{}\" }}\n",
        repo().join("crates/nest-rs").display(),
    ));
    std::fs::write(&manifest, raw).expect("the manifest is writable");
}

/// The target directory every scaffold builds into, and the lock that takes them one at a time:
/// nextest runs each test in its own process.
///
/// The tree takes a copy of the repository's cargo config: cargo reads one only above
/// where it runs, and a generated tree sits outside the repository.
pub(crate) fn target_of(workspace: &Path) -> Result<(PathBuf, File), String> {
    let config = workspace.join(".cargo");
    std::fs::create_dir_all(&config)
        .and_then(|()| {
            std::fs::copy(
                repo().join(".cargo/config.toml"),
                config.join("config.toml"),
            )
        })
        .map_err(|err| format!("no cargo config: {err}"))?;
    let target = repo().join("target/scaffold-check");
    std::fs::create_dir_all(&target).map_err(|err| format!("no target dir: {err}"))?;
    let lock =
        File::create(target.join("scaffold.lock")).map_err(|err| format!("no lock file: {err}"))?;
    lock.lock()
        .map_err(|err| format!("the lock is not taken: {err}"))?;
    Ok((target, lock))
}

/// `cargo <args>` over the generated tree, with `env` on its process.
pub(crate) fn cargo(
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<Output, String> {
    let (target, _lock) = target_of(workspace)?;
    cargo_in(&target, workspace, args, env)
}

/// The same, whose caller holds the lock of `target`.
#[expect(
    clippy::disallowed_methods,
    reason = "CARGO is the cargo that runs the suite, set by cargo itself"
)]
pub(crate) fn cargo_in(
    target: &Path,
    workspace: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<Output, String> {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(args)
        .current_dir(workspace)
        .env("CARGO_TARGET_DIR", target)
        .envs(env.iter().copied())
        .output()
        .map_err(|err| format!("cargo did not run: {err}"))
}

/// `cargo clippy --workspace --all-targets --all-features -- -D warnings` over the generated
/// tree — **the gate the generated project sets for itself**.
pub(crate) fn cargo_check(workspace: &Path) -> Result<(), String> {
    let output = cargo(
        workspace,
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--",
            "-D",
            "warnings",
        ],
        &[],
    )?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy_owned(output.stderr))
}

/// Every column type `g resource`'s grammar reads, once, the last one
/// nullable: what the scaffold suite compiles and the tutorial replay runs.
pub(crate) const EVERY_COLUMN_TYPE: [&str; 10] = [
    "title:string",
    "body:text",
    "views:integer",
    "total:bigint",
    "score:float",
    "published:boolean",
    "author_id:uuid",
    "due_on:date",
    "published_at:datetime",
    "bio:text:nullable",
];
