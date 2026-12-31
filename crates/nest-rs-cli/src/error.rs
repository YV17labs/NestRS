use std::fmt;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::templates::migration::DRAFT_BIN;

/// What a command was doing to a file when the system refused it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    /// Reading its contents.
    Read,
    /// Writing its contents.
    Write,
    /// Creating it as a directory, with its parents.
    CreateDir,
    /// Listing a directory's entries.
    List,
    /// Removing it.
    Remove,
    /// Resolving it to an absolute path.
    Resolve,
}

impl fmt::Display for FileAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::CreateDir => "create the directory",
            Self::List => "list",
            Self::Remove => "remove",
            Self::Resolve => "resolve",
        })
    }
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum CliError {
    #[error("path already exists: {}", .0.display())]
    AlreadyExists(PathBuf),

    /// A module's file a run writes, where that module stands already in either form
    /// rustc reads it by.
    #[error(
        "module `{name}` already exists at {}, and this run writes it — declare yours if no \
         `mod` line does yet, else rename it or delete it, then re-run",
        path.display()
    )]
    ModuleExists { name: String, path: PathBuf },

    #[error("app `{name}` already exists at {path}")]
    AppExists { name: String, path: PathBuf },

    /// `--app` named no app of the workspace.
    #[error("no app `{name}` in this workspace — its apps: {apps}")]
    AppNotFound { name: String, apps: String },

    #[error(
        "not inside a nestrs workspace (expected root Cargo.toml with members = [\"crates/*\", \"apps/*\"])"
    )]
    NotNestrsWorkspace,

    #[error("feature `{name}` already exists at {path}")]
    FeatureExists { name: String, path: PathBuf },

    #[error("feature `{name}` not found — create it first with `nestrs g feature {name}`")]
    FeatureNotFound { name: String },

    /// `nestrs docs` in a project on a release line other than this CLI's; on a
    /// line below this CLI's it names the upgrade guides that print all the same.
    #[error(
        "this CLI ships the docs of nest-rs {cli}, and the project is on nest-rs {project} (`{}`): install that line's CLI with `cargo install --locked {} --version '~{project}'`{}",
        file.display(),
        env!("CARGO_PKG_NAME"),
        upgrade_guides_clause(guides)
    )]
    DocsOfAnotherLine {
        cli: String,
        project: String,
        file: PathBuf,
        guides: Vec<String>,
    },

    /// `nestrs docs` in a project on a line whose CLI was published without the
    /// command; on a line below this CLI's it names the upgrade guides that
    /// print all the same.
    #[error(
        "this CLI ships the docs of nest-rs {cli}, and the project is on nest-rs {project} (`{}`): no CLI ships that line's docs — `nestrs docs` joined the published CLI after nest-rs {}{}",
        file.display(),
        crate::version::FrameworkLine::LAST_WITHOUT_DOCS,
        upgrade_guides_clause(guides)
    )]
    DocsOfALineShippingNone {
        cli: String,
        project: String,
        file: PathBuf,
        guides: Vec<String>,
    },

    /// `nestrs docs` in a project whose `nest-rs` requirement names no one line
    /// and that no lock resolves.
    #[error(
        "`{}` pins nest-rs `{pin}`, which names no one release line, and no `Cargo.lock` resolves it to one, so no docs are known to be its own: pin `<major>.<minor>` — this CLI ships the docs of {cli}",
        manifest.display()
    )]
    DocsPinUnreadable {
        pin: String,
        cli: String,
        manifest: PathBuf,
    },

    /// `nestrs docs` under a workspace root naming no `nest-rs`, whose lockfile
    /// holds releases of several lines.
    #[error(
        "`{}` resolves nest-rs to several release lines ({lines}) and `{}` pins none, so no docs are known to be the workspace's: run `nestrs docs` from a member that pins nest-rs, or name one with `-p` — this CLI ships the docs of {cli}",
        lock.display(),
        manifest.display()
    )]
    DocsOfSeveralLines {
        lines: String,
        cli: String,
        lock: PathBuf,
        manifest: PathBuf,
    },

    /// `nestrs docs <page>` naming a page this CLI's docs do not hold.
    #[error("the docs of nest-rs {cli} hold no page `{page}` — `nestrs docs` lists them")]
    DocsPageNotFound { page: String, cli: String },

    /// `g entity` adding a second entity to a feature whose lone `entity.rs`
    /// cannot move to `entities/` with certainty: a reference the move would
    /// break, or what holds the file where it stands, by file and line.
    #[error(
        "feature `{feature}` keeps its entity in `entity.rs`, and a second one moves it to \
         `entities/{stem}.rs` — but `{at}` holds {what}, which the move cannot rewrite with \
         certainty. {remedy}, then re-run"
    )]
    EntityMoveUncertain {
        feature: String,
        stem: String,
        at: String,
        what: &'static str,
        remedy: String,
    },

    /// `g entity` on a port whose `#[capability]` holds the entity's name, where
    /// a file the retirement rewrites is no longer what the generator wrote.
    #[error(
        "feature `{feature}` gates its operations on `{name}`, the `#[capability]` in \
         `capability.rs`, and the entity takes that name — but `{file}` is no longer \
         what the generator wrote, so `g entity` leaves it to you: gate on \
         `crate::{feature}::Entity` what `{name}` gates, delete `capability.rs` and its \
         two lines in `{feature}/mod.rs`, then re-run"
    )]
    CapabilityEdited {
        feature: String,
        name: String,
        file: String,
    },

    /// A column list the grammar does not read.
    #[error("{0}")]
    InvalidColumn(String),

    /// A migration name the migrations crate already registers.
    #[error(
        "a migration named `{name}` is registered already: `{}`. A change to its table takes \
         a name of its own (`add_<column>_to_<table>`){or}",
        path.display()
    )]
    MigrationExists {
        name: String,
        path: PathBuf,
        /// What else may be done, where the migrations are files of SQL.
        or: String,
    },

    /// A migration to take back, which the list does not hold.
    #[error("no migration listed is named `{0}`")]
    MigrationUnlisted(String),

    /// How many migrations to take back the database of development holds.
    #[error(
        "nothing was removed: the database of `development` holds {0} of these. Undo {them} first: \
         nestrs run db down {0}",
        them = if *.0 == 1 { "it" } else { "them" }
    )]
    MigrationsHeld(usize),

    /// The same, where a file listed has a line left to write: nothing undoes them before.
    #[error(
        "nothing was removed: the database of `development` holds {held} of these, and the list \
         compiles once each line left to write is written, in: {unfinished}. Then undo {them} first: \
         nestrs run db down {held}",
        them = if *.held == 1 { "it" } else { "them" }
    )]
    MigrationsHeldUnfinished { held: usize, unfinished: String },

    /// A migration to take back, which the database of development holds for good.
    #[error(
        "nothing was removed: the database of `development` holds `{name}`, which cannot be undone: \
         {why}. Go on from it with a migration of its own"
    )]
    MigrationKept { name: String, why: String },

    /// A migration to take back, written in place of others.
    #[error(
        "nothing was removed: `{0}` stands for the migrations it replaced, and this gives none of \
         them back. Git does"
    )]
    MigrationStandsForOthers(String),

    /// An answer of the app's `migrate` that is none.
    #[error(
        "nothing was removed: `migrate status` did not say what the database of `development` holds"
    )]
    StatusUnread,

    /// A name of the framework's own, for a migration that is a file of SQL.
    #[error("`{0}` starts with `nestrs_`, which names the framework's own: take another name")]
    ReservedMigration(String),

    /// What only a list of SQL files takes, asked of a workspace whose migrations are not.
    #[error(
        "`--rename`, `--new`, `--keep`, `--drop`, `--reorder`, `--empty`, `--squash`, `--remove` and \
         `--check` belong to a list of SQL files, `migrations![…]`, and `{}` holds none",
        path.display()
    )]
    NoMigrationList { path: PathBuf },

    /// Several lists of SQL files, and no word for which one a draft joins.
    #[error(
        "`{}` holds {lists} lists `migrations![…]`, and a draft goes at the end of one: keep one",
        path.display()
    )]
    MigrationLists { path: PathBuf, lists: usize },

    /// A list whose last name no date written today stands after.
    #[error(
        "`{name}` would stand before `{last}`, the last listed: the list is in the order of its \
         names"
    )]
    MigrationOutOfOrder { name: String, last: String },

    /// A workspace whose entities no binary links for a draft to read.
    #[error(
        "`{}` is missing, and the draft runs in it. It holds:\n\n{DRAFT_BIN}",
        path.display()
    )]
    NoDraft { path: PathBuf },

    /// A dump no migration can be made of.
    #[error("nothing was written: what `pg_dump` says is no migration, which {0}")]
    NoSquash(String),

    /// The list, or a file of it, is no longer what the app was run over.
    #[error("nothing was written: the migrations were edited meanwhile: run it again")]
    MigrationsEdited,

    /// A draft, or one to take back, asked for in a deployed environment.
    #[error(
        "nothing was written: `{variable}` is `{declared}` here, and what drafts a migration or takes \
         one back works on the server this shell names. Run it where `{variable}` is `development`, or \
         unset"
    )]
    DraftDeployed { variable: String, declared: String },

    /// `g migration create_<table>` over a table a registered `create_`
    /// migration creates.
    #[error(
        "a migration creates the table `{table}` already: `{}`. A change to it takes a \
         migration of its own name (`add_<column>_to_{table}`)",
        path.display()
    )]
    TableMigrated { table: String, path: PathBuf },

    /// `g resource` over a table a registered `create_` migration creates,
    /// where it would write the table's migration itself.
    #[error(
        "a migration creates the table `{table}` already: `{}`, and `g resource` writes its \
         table's migration from the columns it takes. To regenerate the resource, delete that \
         file and its two registrations — its `mod` line in `crates/migrations/src/lib.rs` and \
         its entry in `migrator.rs` — rolling it back first wherever a database applied it; to \
         keep it, write the feature and its entity alone: `nestrs g feature {resource}`, then \
         `nestrs g entity {resource}`",
        path.display()
    )]
    ResourceTableMigrated {
        resource: String,
        table: String,
        path: PathBuf,
    },

    #[error(
        "`{0}` is not a `<feature>` or `<feature>/<entity>` target — one optional `/`, no more"
    )]
    InvalidEntityTarget(String),

    #[error(
        "`{0}` names no feature and no mail in it: write `<feature>/<name>`, `posts/post_published`"
    )]
    InvalidMailTarget(String),

    /// `g mail` in a feature whose one mail stands in `mail.rs`.
    #[error(
        "`{}` holds the feature's one mail, and several stand in `mails/`: move it to \
         `mails/<name>.rs`, with its HTML and its line of `mod.rs`, then run this again",
        .0.display()
    )]
    LoneMail(PathBuf),

    #[error("{0}")]
    InvalidFeatureName(String),

    /// `g entity` adding to `entities/` an entity whose table names no module there.
    #[error(
        "an entity in `entities/` is a module named for its table, and no module there can be \
         `{0}`: pick the domain word around it"
    )]
    InvalidEntityName(String),

    /// A port's file `syn` does not read: what it would have said of the port cannot
    /// be told from its absence, so a generator writes nothing over a guess.
    #[error("cannot read the port off `{}`, line {line}", path.display())]
    InvalidPortFile {
        path: PathBuf,
        line: usize,
        #[source]
        source: syn::Error,
    },

    /// A manifest a generator edits that it cannot read as one: an edit over a
    /// guess would leave it as it was while the run said it succeeded.
    #[error("cannot edit the manifest `{}`, {reason}", path.display())]
    InvalidManifest { path: PathBuf, reason: String },

    /// A Rust source a generator edits that `syn` does not read: a line added over a
    /// guess could land inside a declaration; or one that makes a line the run adds in a
    /// form serving none of it.
    #[error("cannot edit the source `{}`, line {line}", path.display())]
    InvalidSource {
        path: PathBuf,
        line: usize,
        #[source]
        source: syn::Error,
    },

    /// A migration's name, or the table a migration, a resource or an entity
    /// writes, taking the framework's `nestrs_` prefix for a migration the
    /// framework does not ship.
    #[error(
        "`{name}` claims the `nestrs_` prefix, which names the framework's own tables: \
         `nestrs g migration` registers under it only a migration the framework ships — \
         {accepted}"
    )]
    ReservedPrefix { name: String, accepted: String },

    #[error("{transport} adapter for `{name}` already exists at {path}")]
    AdapterExists {
        transport: &'static str,
        name: String,
        path: PathBuf,
    },

    /// A type a run writes at a port under a name the port holds already.
    #[error(
        "`{feature}` already names `{name}`, in {}: this run writes a type of that name \
         at the port — rename yours, and its file where that is named for it, or drop the \
         `use` that brings it, then re-run",
        path.display()
    )]
    PortTypeExists {
        feature: String,
        name: String,
        path: PathBuf,
    },

    /// A port's own `#[queue]` marker, standing where no processor of its can import it.
    #[error(
        "`{feature}` declares its queue `{marker}` in {}, where `{feature}/queue/` cannot name \
         it — make it `pub` and re-export it from `{feature}/mod.rs`, then re-run",
        path.display()
    )]
    QueueUnreachable {
        feature: String,
        marker: String,
        path: PathBuf,
    },

    /// A port's own `<Entity>ChangedEvent`, which no listener of its can take.
    #[error(
        "`{feature}` declares its fact `{event}` in {}, which no listener under \
         `{feature}/events/` can take — derive `Clone` on it, with no generic parameter, make it \
         `pub` and re-export it from `{feature}/mod.rs`, or rename it, and its file where that \
         is named for it, then re-run",
        path.display()
    )]
    FactUntaken {
        feature: String,
        event: String,
        path: PathBuf,
    },

    /// A file the command reads or writes, named with what it was doing.
    #[error("cannot {action} `{}`", path.display())]
    File {
        action: FileAction,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A program the command starts, which did not start.
    #[error("cannot run `{program}`")]
    Spawn {
        program: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// What it ran failed and said why: the CLI ends with its code, and says nothing.
    #[error("the command it ran exited with {0}")]
    Ended(i32),

    /// A commit refused midway, whose rollback could not reverse every step.
    #[error("the scaffold stopped midway, and its rollback left these as written: {left}")]
    RollbackIncomplete {
        left: String,
        #[source]
        source: Box<CliError>,
    },

    #[error(transparent)]
    Anyhow(#[from] anyhow::Error),
}

impl CliError {
    /// The [`CliError::File`] an io error on `path` becomes, for a `map_err`.
    pub(crate) fn file(action: FileAction, path: &Path) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::File {
            action,
            path: path.to_path_buf(),
            source,
        }
    }

    /// The [`CliError::InvalidPortFile`] `syn`'s refusal of `path` becomes, for a
    /// `map_err`.
    pub(crate) fn invalid_port_file(path: &Path) -> impl FnOnce(syn::Error) -> Self {
        move |source| Self::InvalidPortFile {
            path: path.to_path_buf(),
            line: source.span().start().line,
            source,
        }
    }

    /// The [`CliError::InvalidSource`] `syn`'s refusal of an edited `path` becomes, for a
    /// `map_err`.
    pub(crate) fn invalid_source(path: &Path) -> impl FnOnce(syn::Error) -> Self {
        move |source| Self::InvalidSource {
            path: path.to_path_buf(),
            line: source.span().start().line,
            source,
        }
    }

    /// The [`CliError::Spawn`] an io error starting `program` becomes.
    pub(crate) fn spawn(program: &'static str) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::Spawn { program, source }
    }
}

pub type CliResult<T> = Result<T, CliError>;

/// `error` and every cause below it, joined by `: ` — what `main` prints, so a
/// failure reads down to the system's own answer.
pub fn chain(error: &dyn std::error::Error) -> String {
    let mut line = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        line.push_str(": ");
        line.push_str(&next.to_string());
        cause = next.source();
    }
    line
}

/// `path`'s contents, or `None` when there is no such file; any other
/// refusal names the file.
pub(crate) fn read_if_exists(path: &Path) -> CliResult<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(contents) => Ok(Some(contents)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(CliError::file(FileAction::Read, path)(e)),
    }
}

/// How a refusal by the line goes on where upgrade guides print all the same:
/// each guide as the command printing it. Empty for none.
fn upgrade_guides_clause(guides: &[String]) -> String {
    if guides.is_empty() {
        return String::new();
    }
    let commands: Vec<String> = guides
        .iter()
        .map(|guide| format!("`nestrs docs {guide}`"))
        .collect();
    format!(
        "; this CLI's upgrade guides print all the same: {}",
        commands.join(", ")
    )
}

/// Where `content` stopped parsing and why, by line and column as a compiler
/// says it, without quoting the file.
pub(crate) fn toml_refusal(content: &str, refused: &toml_edit::TomlError) -> String {
    let Some(span) = refused.span() else {
        return format!("it does not parse as TOML: {}", refused.message());
    };
    let before = content.get(..span.start).unwrap_or(content);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    format!(
        "line {line}, column {column}: it does not parse as TOML: {}",
        refused.message()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_error_reads_down_to_the_system_s_answer() {
        let err = CliError::file(FileAction::Read, Path::new("apps/blog/src/module.rs"))(
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        );
        let printed = chain(&err);
        assert!(
            printed.starts_with("cannot read `apps/blog/src/module.rs`: "),
            "{printed}"
        );
        assert!(printed.contains("ermission denied"), "{printed}");
    }

    #[test]
    fn an_anyhow_context_keeps_its_cause() {
        let cause = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let err = CliError::Anyhow(anyhow::Error::new(cause).context("cannot read `.env.test`"));
        let printed = chain(&err);
        assert!(
            printed.starts_with("cannot read `.env.test`: "),
            "{printed}"
        );
        assert!(printed.contains("ermission denied"), "{printed}");
    }

    #[test]
    fn a_missing_file_is_none_and_a_directory_is_named() {
        let dir = tempfile::tempdir().expect("a temp dir");
        assert!(
            read_if_exists(&dir.path().join("absent.rs"))
                .expect("absent")
                .is_none()
        );
        let refused = read_if_exists(dir.path()).expect_err("a directory is no file");
        assert!(
            chain(&refused).contains(&dir.path().display().to_string()),
            "{}",
            chain(&refused)
        );
    }
}
