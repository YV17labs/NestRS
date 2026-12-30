//! Discovery of the nestrs workspace root.
//!
//! A nestrs monorepo is identified purely by its root `Cargo.toml`
//! (`members = ["crates/*", "apps/*"]`) — no dedicated config file. Optional
//! overrides live in `[workspace.metadata.nestrs]`, read by [`Metadata`].

use std::path::{Path, PathBuf};

use semver::{Version, VersionReq};
use toml_edit::{DocumentMut, Item};

use crate::error::{CliError, CliResult, FileAction, read_if_exists, toml_refusal};

const NESTRS_WORKSPACE_MARKERS: &[&str] = &["crates/*", "apps/*"];

/// Default HTTP port handed to the first app in a fresh workspace.
pub(super) const DEFAULT_PORT_BASE: u16 = 3000;

/// The framework's own env-var prefix, and what a project gets unless the
/// environment names another — a literal, since the CLI links no crate an app runs.
pub(crate) const DEFAULT_ENV_PREFIX: &str = "NESTRS";

/// The variable the prefix is read from — the one name no prefix can rename.
pub(crate) const ENV_PREFIX_VAR: &str = "NESTRS_ENV_PREFIX";

#[derive(Debug, Clone)]
pub(crate) struct NestrsWorkspace {
    pub root: PathBuf,
    pub metadata: Metadata,
    /// Whether the root declares `[workspace.lints]`, which a member the CLI
    /// adds then inherits.
    pub lints: bool,
}

/// Opt-in `[workspace.metadata.nestrs]` overrides. Every field has a default,
/// so the table is never required.
#[derive(Debug, Clone)]
pub(crate) struct Metadata {
    /// Base port for app port allocation.
    pub port_base: u16,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            port_base: DEFAULT_PORT_BASE,
        }
    }
}

impl NestrsWorkspace {
    pub(crate) fn discover(start: &Path) -> CliResult<Option<Self>> {
        let mut dir = start
            .canonicalize()
            .map_err(CliError::file(FileAction::Resolve, start))?;
        loop {
            if let Some(ws) = Self::at(&dir)? {
                return Ok(Some(ws));
            }
            if !dir.pop() {
                return Ok(None);
            }
        }
    }

    /// The nestrs workspace whose root is `dir`, `None` when no manifest there names one.
    pub(crate) fn at(dir: &Path) -> CliResult<Option<Self>> {
        let Some(doc) = read_manifest(dir)? else {
            return Ok(None);
        };

        let Some(workspace) = doc.get("workspace").and_then(Item::as_table) else {
            return Ok(None);
        };

        let Some(members) = workspace.get("members").and_then(Item::as_array) else {
            return Ok(None);
        };

        let member_strings: Vec<String> = members
            .iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect();

        let is_nestrs = NESTRS_WORKSPACE_MARKERS
            .iter()
            .all(|marker| member_strings.iter().any(|member| member == marker));

        if !is_nestrs {
            return Ok(None);
        }

        Ok(Some(Self {
            root: dir.to_path_buf(),
            metadata: read_metadata(workspace),
            lints: workspace.contains_key("lints"),
        }))
    }

    pub(crate) fn require(start: &Path) -> CliResult<Self> {
        Self::discover(start)?.ok_or(CliError::NotNestrsWorkspace)
    }

    pub(crate) fn features_root(&self) -> PathBuf {
        self.root.join("crates/features/src")
    }

    pub(crate) fn features_lib(&self) -> PathBuf {
        self.root.join("crates/features/src/lib.rs")
    }

    pub(crate) fn features_cargo(&self) -> PathBuf {
        self.root.join("crates/features/Cargo.toml")
    }

    pub(crate) fn apps_root(&self) -> PathBuf {
        self.root.join("apps")
    }

    /// Every app's name — a directory under `apps/` holding a `Cargo.toml` —
    /// sorted; none when there is no `apps/`.
    pub(crate) fn app_names(&self) -> CliResult<Vec<String>> {
        let apps = self.apps_root();
        let entries = match std::fs::read_dir(&apps) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(CliError::file(FileAction::List, &apps)(e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let path = entry
                .map_err(CliError::file(FileAction::List, &apps))?
                .path();
            if path.join("Cargo.toml").is_file()
                && let Some(name) = path.file_name().and_then(|name| name.to_str())
            {
                names.push(name.to_owned());
            }
        }
        names.sort();
        Ok(names)
    }

    /// `crates/migrations/src` — the SeaORM migration crate's source dir.
    pub(crate) fn migrations_root(&self) -> PathBuf {
        self.root.join("crates/migrations/src")
    }

    /// `crates/migrations/sql` — the files a `migrations![…]` lists.
    pub(crate) fn migrations_sql(&self) -> PathBuf {
        self.root.join("crates/migrations/sql")
    }

    /// The migration crate's `lib.rs` (the `mod m…;` registry, or the `migrations![…]`).
    pub(crate) fn migrations_lib(&self) -> PathBuf {
        self.migrations_root().join("lib.rs")
    }

    /// The migration crate's `migrator.rs` (the `MigratorTrait` vec, regenerated
    /// from the `lib.rs` module list).
    pub(crate) fn migrations_migrator(&self) -> PathBuf {
        self.migrations_root().join("migrator.rs")
    }

    pub(crate) fn feature_root(&self, snake: &str) -> PathBuf {
        self.features_root().join(snake)
    }

    pub(crate) fn feature_exists(&self, snake: &str) -> bool {
        self.feature_root(snake).is_dir()
    }
}

/// The `nest-rs` version requirement a manifest pins — the framework line the
/// project builds against, which is not necessarily the one this CLI would
/// scaffold ([`crate::version::framework_req`]).
///
/// `None` covers both "no `nest-rs` entry" and an entry carrying no version (a
/// `path` dependency).
pub(crate) fn framework_pin(manifest_dir: &Path) -> CliResult<Option<String>> {
    Ok(
        match read_manifest(manifest_dir)?
            .as_ref()
            .and_then(framework_entry)
        {
            Some(FrameworkEntry::Version(req)) => Some(req),
            _ => None,
        },
    )
}

/// How a manifest names `nest-rs`.
enum FrameworkEntry {
    /// A requirement: a string, or a table's `version`.
    Version(String),
    /// No version, and `workspace = true`.
    Inherited,
    /// Neither: a `path` or `git` dependency.
    Unversioned,
}

/// A manifest's `nest-rs` entry, from `[workspace.dependencies]`, then
/// `[dependencies]`.
fn framework_entry(doc: &DocumentMut) -> Option<FrameworkEntry> {
    let item = dependency(doc, &["workspace", "dependencies"], "nest-rs")
        .or_else(|| dependency(doc, &["dependencies"], "nest-rs"))?;
    Some(
        match item
            .as_str()
            .or_else(|| item.get("version").and_then(Item::as_str))
        {
            Some(req) => FrameworkEntry::Version(req.to_owned()),
            None if item.get("workspace").and_then(Item::as_bool) == Some(true) => {
                FrameworkEntry::Inherited
            }
            None => FrameworkEntry::Unversioned,
        },
    )
}

/// Whether a manifest is a workspace root, above which Cargo reads nothing for it.
fn is_workspace_root(doc: &DocumentMut) -> bool {
    doc.as_table().contains_key("workspace")
}

/// Whether the manifest in `dir`, where there is one, is a workspace root.
pub(crate) fn opens_a_workspace(dir: &Path) -> CliResult<bool> {
    Ok(read_manifest(dir)?.as_ref().is_some_and(is_workspace_root))
}

/// The directory a manifest's `package.workspace` names as its workspace root,
/// resolved from `dir`, the manifest's own. `None` when it names none.
fn workspace_pointer(doc: &DocumentMut, dir: &Path) -> CliResult<Option<PathBuf>> {
    let Some(link) = doc
        .get("package")
        .and_then(|package| package.get("workspace"))
        .and_then(Item::as_str)
    else {
        return Ok(None);
    };
    let manifest = dir.join(link).join("Cargo.toml");
    let mut root = manifest
        .canonicalize()
        .map_err(CliError::file(FileAction::Resolve, &manifest))?;
    root.pop();
    Ok(Some(root))
}

/// Whether the `[workspace]` of the manifest in `root` leaves `manifest` out, as
/// Cargo decides it: an `exclude` entry is a path prefix of it and no `members`
/// entry is. Cargo expands no glob for this, so neither does this.
fn excludes(doc: &DocumentMut, root: &Path, manifest: &Path) -> bool {
    let holds = |key: &str| {
        doc.get("workspace")
            .and_then(|workspace| workspace.get(key))
            .and_then(Item::as_array)
            .is_some_and(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| entry.as_str())
                    .any(|entry| manifest.starts_with(root.join(entry)))
            })
    };
    holds("exclude") && !holds("members")
}

/// What a tree's manifests say of its `nest-rs`: the requirement one pins, or
/// nothing but its workspace root's lockfile.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FrameworkPin {
    /// A manifest giving it a version: that manifest, and the requirement.
    Requirement { manifest: PathBuf, req: String },
    /// A workspace root naming none: its manifest. Only its lockfile says what
    /// its members build.
    LockAlone { manifest: PathBuf },
}

/// What the tree `start` stands in says of its `nest-rs`, read off the two
/// manifests Cargo reads a package's dependencies from: the package's own (the
/// nearest `Cargo.toml` at or above `start`), then its workspace root's
/// ([`workspace_root`]). The first giving a version pins; an entry carrying
/// none (a `path`, a `git`) leaves no release to read (`None`), as does a tree
/// holding no manifest; a package and a root both naming none, or inheriting,
/// leave the root's lockfile alone. A manifest between the two is nothing to
/// Cargo, and is not read.
pub(crate) fn nearest_framework_pin(start: &Path) -> CliResult<Option<FrameworkPin>> {
    let start = start
        .canonicalize()
        .map_err(CliError::file(FileAction::Resolve, start))?;
    let Some(package) = start
        .ancestors()
        .find(|dir| dir.join("Cargo.toml").is_file())
    else {
        return Ok(None);
    };
    let root = workspace_root(&package.join("Cargo.toml"))?;
    for dir in [package, root.as_path()] {
        match read_manifest(dir)?.as_ref().and_then(framework_entry) {
            Some(FrameworkEntry::Version(req)) => {
                return Ok(Some(FrameworkPin::Requirement {
                    manifest: dir.join("Cargo.toml"),
                    req,
                }));
            }
            Some(FrameworkEntry::Unversioned) => return Ok(None),
            Some(FrameworkEntry::Inherited) | None => {}
        }
    }
    Ok(Some(FrameworkPin::LockAlone {
        manifest: root.join("Cargo.toml"),
    }))
}

/// The workspace root Cargo builds `manifest` in, where its lockfile is kept:
/// its own directory when it holds a `[workspace]`, the one its
/// `package.workspace` names, else the nearest above holding a `[workspace]`
/// that does not exclude it, or naming a root in turn, else its own.
fn workspace_root(manifest: &Path) -> CliResult<PathBuf> {
    let mut own = manifest.to_path_buf();
    own.pop();
    let mut dir = own.clone();
    loop {
        if let Some(doc) = read_manifest(&dir)? {
            if is_workspace_root(&doc) {
                if dir == own || !excludes(&doc, &dir, manifest) {
                    return Ok(dir);
                }
            } else if let Some(root) = workspace_pointer(&doc, &dir)? {
                return Ok(root);
            }
        }
        if !dir.pop() {
            return Ok(own);
        }
    }
}

/// The lockfile of the workspace `manifest` builds in ([`workspace_root`]), and
/// every release of `nest-rs` it holds, ascending. `None` without a lockfile
/// there, or with no release in it: a `nest-rs` the lock gives no `source` (a
/// `path`, a `[patch]`) or a `git+` one is a checkout, on no release line.
pub(crate) fn framework_lock_releases(
    manifest: &Path,
) -> CliResult<Option<(PathBuf, Vec<Version>)>> {
    let lock = workspace_root(manifest)?.join("Cargo.lock");
    let Some(source) = read_if_exists(&lock)? else {
        return Ok(None);
    };
    let doc = parse_toml(&lock, &source)?;
    let mut releases = Vec::new();
    for package in doc
        .get("package")
        .and_then(Item::as_array_of_tables)
        .into_iter()
        .flatten()
    {
        if package.get("name").and_then(Item::as_str) != Some("nest-rs") {
            continue;
        }
        let version = package
            .get("version")
            .and_then(Item::as_str)
            .and_then(|text| Version::parse(text).ok())
            .ok_or_else(|| {
                CliError::Anyhow(anyhow::anyhow!(
                    "cannot read `{}`: its `nest-rs` package carries no semver `version`",
                    lock.display()
                ))
            })?;
        let released = package
            .get("source")
            .and_then(Item::as_str)
            .is_some_and(|source| !source.starts_with("git+"));
        if released {
            releases.push(version);
        }
    }
    releases.sort();
    Ok((!releases.is_empty()).then_some((lock, releases)))
}

/// The lockfile resolving the `nest-rs` requirement `manifest` pins, and the
/// highest release it holds that the requirement admits: what the next build
/// compiles. `None` where [`framework_lock_releases`] is, when the requirement
/// admits none of them (a lock the next build rewrites), or when `semver`
/// cannot parse it.
pub(crate) fn framework_lock(manifest: &Path, req: &str) -> CliResult<Option<(PathBuf, Version)>> {
    let Ok(req) = VersionReq::parse(req) else {
        return Ok(None);
    };
    Ok(
        framework_lock_releases(manifest)?.and_then(|(lock, releases)| {
            releases
                .into_iter()
                .rfind(|version| req.matches(version))
                .map(|version| (lock, version))
        }),
    )
}

/// One dependency entry, from a table reached by `path`.
fn dependency(doc: &DocumentMut, path: &[&str], name: &str) -> Option<Item> {
    let mut table = doc.as_table().get(path.first()?)?;
    for key in &path[1..] {
        table = table.get(key)?;
    }
    table.get(name).cloned()
}

/// A directory's `Cargo.toml`, parsed. `None` when there is none.
pub(crate) fn read_manifest(dir: &Path) -> CliResult<Option<DocumentMut>> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(None);
    }
    let source =
        std::fs::read_to_string(&manifest).map_err(CliError::file(FileAction::Read, &manifest))?;
    parse_toml(&manifest, &source).map(Some)
}

/// `source`, read from `path`, as a TOML document, refused by where it stops
/// parsing: `toml_edit`'s `Display` quotes the offending line.
fn parse_toml(path: &Path, source: &str) -> CliResult<DocumentMut> {
    source.parse::<DocumentMut>().map_err(|refused| {
        CliError::Anyhow(anyhow::anyhow!(
            "cannot parse `{}`: {}",
            path.display(),
            toml_refusal(source, &refused)
        ))
    })
}

/// Read `[workspace.metadata.nestrs]` off the `workspace` table.
fn read_metadata(workspace: &toml_edit::Table) -> Metadata {
    let mut meta = Metadata::default();
    let Some(table) = workspace
        .get("metadata")
        .and_then(Item::as_table)
        .and_then(|m| m.get("nestrs"))
        .and_then(Item::as_table)
    else {
        return meta;
    };

    if let Some(port) = table.get("port-base").and_then(|v| v.as_integer())
        && let Ok(port) = u16::try_from(port)
    {
        meta.port_base = port;
    }
    meta
}

/// Where the CLI's idea of the prefix comes from — the same environment the app
/// will read; there is no project file to fall back on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum EnvPrefixSource {
    /// Nothing names one; every variable is built from `NESTRS`.
    #[default]
    Unset,
    /// The environment names it, and it is usable.
    Environment(String),
    /// The environment names something the *app* would abort on. Carries the
    /// validator's sentence.
    Invalid(String),
}

impl EnvPrefixSource {
    /// Read the environment this process was given.
    #[expect(
        clippy::disallowed_methods,
        reason = "the prefix is the bootstrap's own variable, read before any config"
    )]
    pub(crate) fn detect() -> Self {
        let Ok(value) = std::env::var(ENV_PREFIX_VAR) else {
            return Self::Unset;
        };
        if value.is_empty() {
            return Self::Unset;
        }
        match validate_env_prefix(&value) {
            Ok(()) => Self::Environment(value),
            Err(reason) => Self::Invalid(reason),
        }
    }

    /// The prefix to build names from — the default whenever there is no usable
    /// one, which is also what the app resolves in that case.
    pub(crate) fn prefix(&self) -> &str {
        match self {
            Self::Environment(prefix) => prefix,
            Self::Unset | Self::Invalid(_) => DEFAULT_ENV_PREFIX,
        }
    }
}

/// The prefix every name this CLI writes or checks must carry.
pub(crate) fn env_prefix() -> String {
    EnvPrefixSource::detect().prefix().to_owned()
}

/// A framework variable's full name, `<PREFIX>_<NAMESPACE>__<KEY>` — the CLI's
/// mirror of `nest_rs_config::var_name`, since it links no crate an app runs.
pub(crate) fn var_name(env_prefix: &str, namespace: &str, key: &str) -> String {
    format!("{env_prefix}_{namespace}__{key}")
}

/// The shape the runtime accepts, restated for the CLI (which links no
/// crate an app runs). Uppercase ASCII, digits and underscores, starting with a
/// letter and not ending in `_` — the framework supplies the separator.
pub(crate) fn validate_env_prefix(prefix: &str) -> Result<(), String> {
    let valid = !prefix.is_empty()
        && prefix.starts_with(|c: char| c.is_ascii_uppercase())
        && !prefix.ends_with('_')
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    valid.ok_or_else(|| {
        format!(
            "`{prefix}` is not a usable env prefix: use uppercase ASCII letters, digits and \
             underscores, starting with a letter and not ending in `_` (e.g. `ACME`, which \
             yields ACME_ENV and ACME_SEAORM__URL)"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_pin_is_the_workspace_s_for_a_member_inheriting_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"apps/*\"]\n\n[workspace.dependencies]\nnest-rs = \"7.0\"\n",
        )
        .unwrap();
        let app = root.join("apps/api");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(
            app.join("Cargo.toml"),
            "[package]\nname = \"api\"\n\n[dependencies]\nnest-rs.workspace = true\n",
        )
        .unwrap();

        let found = nearest_framework_pin(&app.join("src")).unwrap();

        let manifest = root.canonicalize().unwrap().join("Cargo.toml");
        assert_eq!(
            found,
            Some(FrameworkPin::Requirement {
                manifest,
                req: "7.0".to_owned()
            })
        );
    }

    #[test]
    fn a_tree_pinning_no_version_has_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\nnest-rs = { path = \"../nest-rs\" }\n",
        )
        .unwrap();

        assert_eq!(nearest_framework_pin(dir.path()).unwrap(), None);
    }

    /// A workspace pinning `nest-rs` 7.0 that excludes `try-main`.
    const OUTER: &str = "[workspace]\nmembers = []\nexclude = [\"try-main\"]\n\n[workspace.dependencies]\nnest-rs = \"7.0\"\n";

    fn manifest(dir: &Path, source: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), source).unwrap();
    }

    #[test]
    fn a_root_naming_nest_rs_without_a_version_pins_no_release() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path();
        manifest(outer, OUTER);
        manifest(
            &outer.join("try-main"),
            "[workspace]\nmembers = []\n\n[workspace.dependencies]\nnest-rs = { git = \"https://example.invalid/fork\", branch = \"main\" }\n",
        );

        assert_eq!(
            nearest_framework_pin(&outer.join("try-main")).unwrap(),
            None
        );
    }

    #[test]
    fn a_workspace_root_naming_no_nest_rs_reads_its_lock_alone() {
        let dir = tempfile::tempdir().unwrap();
        let outer = dir.path();
        manifest(outer, OUTER);
        manifest(&outer.join("other"), "[workspace]\nmembers = []\n");

        assert_eq!(
            nearest_framework_pin(&outer.join("other")).unwrap(),
            Some(FrameworkPin::LockAlone {
                manifest: outer.canonicalize().unwrap().join("other/Cargo.toml")
            })
        );
    }

    #[test]
    fn a_package_under_no_workspace_naming_no_nest_rs_is_its_own_root() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().canonicalize().unwrap();
        manifest(&dir, "[package]\nname = \"solo\"\n");
        std::fs::create_dir_all(dir.join("src")).unwrap();

        assert_eq!(
            nearest_framework_pin(&dir.join("src")).unwrap(),
            Some(FrameworkPin::LockAlone {
                manifest: dir.join("Cargo.toml")
            })
        );
    }

    #[test]
    fn a_member_inheriting_inline_reads_its_workspace_s_pin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        manifest(
            root,
            "[workspace]\nmembers = [\"apps/*\"]\n\n[workspace.dependencies]\nnest-rs = \"7.0\"\n",
        );
        let app = root.join("apps/api");
        manifest(
            &app,
            "[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = { workspace = true, features = [\"http\"] }\n",
        );

        let found = nearest_framework_pin(&app).unwrap();

        let pinning = root.canonicalize().unwrap().join("Cargo.toml");
        assert_eq!(
            found,
            Some(FrameworkPin::Requirement {
                manifest: pinning,
                req: "7.0".to_owned()
            })
        );
    }

    /// A workspace root pinning `nest-rs` 7.1 for its `apps/*`.
    const ROOT: &str =
        "[workspace]\nmembers = [\"apps/*\"]\n\n[workspace.dependencies]\nnest-rs = \"7.1\"\n";

    /// `dir/Cargo.lock`, holding each `(name, version)` from crates.io.
    fn lock(dir: &Path, packages: &[(&str, &str)]) {
        let mut source = "version = 4\n".to_owned();
        for (name, version) in packages {
            source.push_str(&format!(
                "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            ));
        }
        std::fs::write(dir.join("Cargo.lock"), source).unwrap();
    }

    #[test]
    fn the_lock_beside_a_workspace_root_resolves_its_pin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        lock(&root, &[("nest-rs-core", "7.2.3"), ("nest-rs", "7.2.3")]);

        assert_eq!(
            framework_lock(&root.join("Cargo.toml"), "7.1").unwrap(),
            Some((root.join("Cargo.lock"), Version::new(7, 2, 3)))
        );
    }

    #[test]
    fn a_lock_the_requirement_no_longer_admits_resolves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        lock(&root, &[("nest-rs-core", "7.2.3"), ("nest-rs", "7.2.3")]);

        assert_eq!(
            framework_lock(&root.join("Cargo.toml"), "8.0").unwrap(),
            None
        );
    }

    #[test]
    fn a_tree_with_no_lock_resolves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);

        assert_eq!(
            framework_lock(&root.join("Cargo.toml"), "7.1").unwrap(),
            None
        );
    }

    #[test]
    fn a_member_pinning_its_own_version_reads_its_workspace_s_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, "[workspace]\nmembers = [\"apps/*\"]\n");
        let app = root.join("apps/api");
        manifest(
            &app,
            "[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = \"7.1\"\n",
        );
        lock(&root, &[("nest-rs", "7.2.0")]);

        assert_eq!(
            framework_lock(&app.join("Cargo.toml"), "7.1").unwrap(),
            Some((root.join("Cargo.lock"), Version::new(7, 2, 0)))
        );
    }

    #[test]
    fn the_highest_version_the_requirement_admits_is_the_lock_s() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        lock(
            &root,
            &[
                ("nest-rs", "6.1.0"),
                ("nest-rs", "7.1.4"),
                ("nest-rs", "7.2.0"),
            ],
        );

        assert_eq!(
            framework_lock(&root.join("Cargo.toml"), "7.1").unwrap(),
            Some((root.join("Cargo.lock"), Version::new(7, 2, 0)))
        );
    }

    /// A workspace root pinning `nest-rs` 7.2 that excludes `examples/legacy`.
    const EXCLUDING: &str = "[workspace]\nmembers = [\"apps/*\"]\nexclude = [\"examples/legacy\"]\n\n[workspace.dependencies]\nnest-rs = \"7.2\"\n";

    /// A package pinning `nest-rs` 7.1, under `examples/legacy`.
    const LEGACY: &str = "[package]\nname = \"legacy\"\n\n[dependencies]\nnest-rs = \"7.1\"\n";

    #[test]
    fn an_excluded_package_reads_its_own_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, EXCLUDING);
        lock(&root, &[("nest-rs", "7.2.1")]);
        let legacy = root.join("examples/legacy");
        manifest(&legacy, LEGACY);
        lock(&legacy, &[("nest-rs", "7.1.4")]);

        assert_eq!(
            framework_lock(&legacy.join("Cargo.toml"), "7.1").unwrap(),
            Some((legacy.join("Cargo.lock"), Version::new(7, 1, 4)))
        );
    }

    #[test]
    fn an_excluded_package_naming_no_nest_rs_is_its_own_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, EXCLUDING);
        let legacy = root.join("examples/legacy");
        manifest(&legacy, "[package]\nname = \"legacy\"\n");

        assert_eq!(
            nearest_framework_pin(&legacy).unwrap(),
            Some(FrameworkPin::LockAlone {
                manifest: legacy.join("Cargo.toml")
            })
        );
    }

    #[test]
    fn a_member_s_own_version_comes_before_its_root_s() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        let app = root.join("apps/api");
        manifest(
            &app,
            "[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = \"7.2\"\n",
        );

        assert_eq!(
            nearest_framework_pin(&app).unwrap(),
            Some(FrameworkPin::Requirement {
                manifest: app.join("Cargo.toml"),
                req: "7.2".to_owned()
            })
        );
    }

    #[test]
    fn a_member_s_own_checkout_is_no_pin_under_a_pinning_root() {
        for entry in [
            "{ path = \"../../nestrs/crates/nest-rs\" }",
            "{ git = \"https://example.invalid/fork\", branch = \"main\" }",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            manifest(root, ROOT);
            let app = root.join("apps/api");
            manifest(
                &app,
                &format!("[package]\nname = \"api\"\n\n[dependencies]\nnest-rs = {entry}\n"),
            );

            assert_eq!(nearest_framework_pin(&app).unwrap(), None, "{entry}");
        }
    }

    #[test]
    fn a_manifest_between_a_package_and_its_root_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, "[workspace]\nmembers = [\"app\", \"app/inner\"]\n");
        manifest(
            &root.join("app"),
            "[package]\nname = \"app\"\n\n[dependencies]\nnest-rs = \"7.1\"\n",
        );
        let inner = root.join("app/inner");
        manifest(&inner, "[package]\nname = \"inner\"\n");

        assert_eq!(
            nearest_framework_pin(&inner).unwrap(),
            Some(FrameworkPin::LockAlone {
                manifest: root.join("Cargo.toml")
            })
        );
    }

    #[test]
    fn a_package_under_one_naming_its_workspace_builds_in_that_root() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().canonicalize().unwrap();
        manifest(
            &t.join("root"),
            "[workspace]\nmembers = [\"../app\", \"../app/inner\"]\n",
        );
        lock(&t.join("root"), &[("nest-rs", "7.2.0")]);
        manifest(
            &t.join("app"),
            "[package]\nname = \"app\"\nworkspace = \"../root\"\n",
        );
        let inner = t.join("app/inner");
        manifest(
            &inner,
            "[package]\nname = \"inner\"\n\n[dependencies]\nnest-rs = \"7.2\"\n",
        );

        assert_eq!(
            framework_lock(&inner.join("Cargo.toml"), "7.2").unwrap(),
            Some((t.join("root/Cargo.lock"), Version::new(7, 2, 0)))
        );
        assert_eq!(
            nearest_framework_pin(&t.join("app")).unwrap(),
            Some(FrameworkPin::LockAlone {
                manifest: t.join("root/Cargo.toml")
            })
        );
    }

    #[test]
    fn an_excluded_package_with_no_lock_of_its_own_resolves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, EXCLUDING);
        lock(&root, &[("nest-rs", "7.2.1")]);
        let legacy = root.join("examples/legacy");
        manifest(&legacy, LEGACY);

        assert_eq!(
            framework_lock(&legacy.join("Cargo.toml"), "7.1").unwrap(),
            None
        );
    }

    #[test]
    fn a_package_a_members_entry_names_is_not_excluded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(
            &root,
            "[workspace]\nmembers = [\"examples/legacy\"]\nexclude = [\"examples\"]\n",
        );
        lock(&root, &[("nest-rs", "7.1.4")]);
        let legacy = root.join("examples/legacy");
        manifest(&legacy, LEGACY);

        assert_eq!(
            framework_lock(&legacy.join("Cargo.toml"), "7.1").unwrap(),
            Some((root.join("Cargo.lock"), Version::new(7, 1, 4)))
        );
    }

    #[test]
    fn a_package_naming_its_workspace_reads_that_root_s_lock() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().canonicalize().unwrap();
        manifest(&t.join("root"), "[workspace]\nmembers = [\"../app\"]\n");
        lock(&t.join("root"), &[("nest-rs", "7.1.4")]);
        let app = t.join("app");
        manifest(
            &app,
            "[package]\nname = \"app\"\nworkspace = \"../root\"\n\n[dependencies]\nnest-rs = \"7.1\"\n",
        );

        assert_eq!(
            framework_lock(&app.join("Cargo.toml"), "7.1").unwrap(),
            Some((t.join("root/Cargo.lock"), Version::new(7, 1, 4)))
        );
    }

    #[test]
    fn a_member_naming_its_workspace_reads_that_root_s_pin() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().canonicalize().unwrap();
        manifest(
            &t.join("root"),
            "[workspace]\nmembers = [\"../app\"]\n\n[workspace.dependencies]\nnest-rs = \"7.1\"\n",
        );
        let app = t.join("app");
        manifest(
            &app,
            "[package]\nname = \"app\"\nworkspace = \"../root\"\n\n[dependencies]\nnest-rs.workspace = true\n",
        );

        assert_eq!(
            nearest_framework_pin(&app).unwrap(),
            Some(FrameworkPin::Requirement {
                manifest: t.join("root/Cargo.toml"),
                req: "7.1".to_owned()
            })
        );
    }

    #[test]
    fn a_workspace_named_where_no_manifest_stands_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path().canonicalize().unwrap();
        let app = t.join("app");
        manifest(
            &app,
            "[package]\nname = \"app\"\nworkspace = \"../gone\"\n\n[dependencies]\nnest-rs.workspace = true\n",
        );

        let error = nearest_framework_pin(&app).unwrap_err();

        let printed = crate::error::chain(&error);
        assert!(printed.starts_with("cannot resolve"), "{printed}");
        assert!(printed.contains("gone"), "{printed}");
    }

    #[test]
    fn every_release_a_lock_holds_is_read_ascending() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, "[workspace]\nmembers = []\n");
        lock(
            &root,
            &[
                ("nest-rs", "7.2.0"),
                ("nest-rs-core", "7.2.0"),
                ("nest-rs", "6.1.3"),
            ],
        );

        assert_eq!(
            framework_lock_releases(&root.join("Cargo.toml")).unwrap(),
            Some((
                root.join("Cargo.lock"),
                vec![Version::new(6, 1, 3), Version::new(7, 2, 0)]
            ))
        );
    }

    #[test]
    fn a_checkout_in_the_lock_is_no_release() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        std::fs::write(
            root.join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"nest-rs\"\nversion = \"7.2.0\"\n\n[[package]]\nname = \"nest-rs\"\nversion = \"7.3.0\"\nsource = \"git+https://example.invalid/fork#0123\"\n",
        )
        .unwrap();

        assert_eq!(
            framework_lock_releases(&root.join("Cargo.toml")).unwrap(),
            None
        );
        assert_eq!(
            framework_lock(&root.join("Cargo.toml"), "7.1").unwrap(),
            None
        );
    }

    #[test]
    fn a_lock_whose_nest_rs_carries_no_semver_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        manifest(&root, ROOT);
        lock(&root, &[("nest-rs", "seven")]);

        let error = framework_lock(&root.join("Cargo.toml"), "7.1").unwrap_err();

        let printed = crate::error::chain(&error);
        assert!(printed.contains("Cargo.lock"), "{printed}");
        assert!(!printed.contains("seven"), "{printed}");
    }
}
