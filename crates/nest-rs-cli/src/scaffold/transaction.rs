//! Transactional file scaffolding.
//!
//! A [`Scaffold`] collects every file a command wants to create, move, edit or
//! remove, then commits them **all-or-nothing**: validation runs first (no
//! `create` or move may clobber an existing file, nor write a module beside its
//! other form, every `edit` target, move source and removed file must exist),
//! and a write the system refuses
//! mid-commit rolls back every one before it, so a failure never leaves a
//! half-written tree.
//! `--dry-run` runs the exact same pipeline but writes nothing and returns
//! the [`Report`] of what *would* change.

use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use super::manifest::ManifestEdit;
use super::wiring::Transform;
use crate::error::{CliError, CliResult, FileAction};
use crate::process;

enum Action {
    Create {
        path: PathBuf,
        contents: String,
    },
    /// Like `Create`, but a no-op when the file already exists (shared root
    /// files such as `Justfile`/`.gitignore` when adding an app to a workspace).
    CreateIfMissing {
        path: PathBuf,
        contents: String,
    },
    Edit {
        path: PathBuf,
        edit: Edit,
        /// The edit writes a secret: the report shows each added assignment's
        /// name, never its value.
        secret: bool,
    },
    /// `from` becomes `to`, its contents passed through `transform` (`None`:
    /// unchanged); `to` may not exist.
    Move {
        from: PathBuf,
        to: PathBuf,
        transform: Transform,
    },
    /// The file goes; the rollback puts its bytes back.
    Remove {
        path: PathBuf,
    },
}

/// What an edit does to a file: a [`Transform`] of its text, or a
/// [`ManifestEdit`] of the TOML document it parses to, which refuses one that
/// does not parse.
enum Edit {
    Text(Transform),
    Manifest(ManifestEdit),
}

#[derive(Debug, Default)]
pub(crate) struct Report {
    pub created: Vec<PathBuf>,
    pub moved: Vec<(PathBuf, PathBuf)>,
    pub removed: Vec<PathBuf>,
    pub modified: Vec<(PathBuf, Vec<String>)>,
    pub unchanged: Vec<PathBuf>,
    pub dry_run: bool,
}

#[derive(Default)]
pub(crate) struct Scaffold {
    actions: Vec<Action>,
}

impl Scaffold {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Queue a brand-new file. Fails at `apply` time if it already exists, or, for a
    /// module's, if that module stands in its other form.
    pub(crate) fn create(
        &mut self,
        path: impl Into<PathBuf>,
        contents: impl Into<String>,
    ) -> &mut Self {
        self.actions.push(Action::Create {
            path: path.into(),
            contents: contents.into(),
        });
        self
    }

    /// Queue a file that is only written when absent (shared root files).
    pub(crate) fn create_if_missing(
        &mut self,
        path: impl Into<PathBuf>,
        contents: impl Into<String>,
    ) -> &mut Self {
        self.actions.push(Action::CreateIfMissing {
            path: path.into(),
            contents: contents.into(),
        });
        self
    }

    /// Queue an idempotent edit on an existing file.
    pub(crate) fn edit(&mut self, path: impl Into<PathBuf>, transform: Transform) -> &mut Self {
        self.actions.push(Action::Edit {
            path: path.into(),
            edit: Edit::Text(transform),
            secret: false,
        });
        self
    }

    /// Queue an idempotent edit of the manifest at `path`, read as the TOML
    /// document it parses to: one that does not parse refuses the run naming
    /// it, where a text edit would leave it as it was.
    pub(crate) fn edit_manifest(
        &mut self,
        path: impl Into<PathBuf>,
        edit: ManifestEdit,
    ) -> &mut Self {
        self.actions.push(Action::Edit {
            path: path.into(),
            edit: Edit::Manifest(edit),
            secret: false,
        });
        self
    }

    /// Queue an idempotent edit that adds a secret: the report prints each added
    /// `KEY=value` as `KEY=<redacted>`, so a terminal or a CI log never holds it.
    pub(crate) fn edit_secret(
        &mut self,
        path: impl Into<PathBuf>,
        transform: Transform,
    ) -> &mut Self {
        self.actions.push(Action::Edit {
            path: path.into(),
            edit: Edit::Text(transform),
            secret: true,
        });
        self
    }

    /// Queue a move of `from` to `to`, rewritten by `transform` on the way.
    /// Fails at `apply` time where [`create`](Self::create) would for `to`.
    pub(crate) fn move_to(
        &mut self,
        from: impl Into<PathBuf>,
        to: impl Into<PathBuf>,
        transform: Transform,
    ) -> &mut Self {
        self.actions.push(Action::Move {
            from: from.into(),
            to: to.into(),
            transform,
        });
        self
    }

    /// Queue the removal of a file that exists.
    pub(crate) fn remove(&mut self, path: impl Into<PathBuf>) -> &mut Self {
        self.actions.push(Action::Remove { path: path.into() });
        self
    }

    /// Validate everything, then commit (unless `dry_run`).
    pub(crate) fn apply(self, dry_run: bool) -> CliResult<Report> {
        // Phase 1 — validate creates and moves up front so we fail before any
        // write.
        for action in &self.actions {
            let target = match action {
                Action::Create { path, .. } => path,
                Action::Move { to, .. } => to,
                Action::Remove { path } if !path.is_file() => {
                    return Err(CliError::file(FileAction::Remove, path)(
                        std::io::ErrorKind::NotFound.into(),
                    ));
                }
                Action::CreateIfMissing { .. } | Action::Edit { .. } | Action::Remove { .. } => {
                    continue;
                }
            };
            if let Some(path) = standing(target) {
                return Err(match module_at(target) {
                    Some(name) => CliError::ModuleExists { name, path },
                    None => CliError::AlreadyExists(path),
                });
            }
        }

        // Phase 2 — resolve edits against current file contents.
        let mut planned: Vec<PlannedWrite> = Vec::new();
        let mut report = Report {
            dry_run,
            ..Report::default()
        };

        for action in self.actions {
            match action {
                Action::Create { path, contents } => {
                    report.created.push(path.clone());
                    planned.push(PlannedWrite::Write { path, contents });
                }
                Action::CreateIfMissing { path, contents } => {
                    if path.exists() {
                        report.unchanged.push(path);
                    } else {
                        report.created.push(path.clone());
                        planned.push(PlannedWrite::Write { path, contents });
                    }
                }
                Action::Move {
                    from,
                    to,
                    transform,
                } => {
                    let current = fs::read_to_string(&from)
                        .map_err(CliError::file(FileAction::Read, &from))?;
                    let contents = transform(&current)
                        .map_err(CliError::invalid_source(&from))?
                        .unwrap_or(current);
                    report.moved.push((from.clone(), to.clone()));
                    planned.push(PlannedWrite::Write { path: to, contents });
                    planned.push(PlannedWrite::Remove { path: from });
                }
                Action::Remove { path } => {
                    report.removed.push(path.clone());
                    planned.push(PlannedWrite::Remove { path });
                }
                Action::Edit { path, edit, secret } => {
                    let current = fs::read_to_string(&path)
                        .map_err(CliError::file(FileAction::Read, &path))?;
                    let edited = match &edit {
                        Edit::Text(transform) => {
                            transform(&current).map_err(CliError::invalid_source(&path))?
                        }
                        Edit::Manifest(manifest) => manifest.apply(&current).map_err(|reason| {
                            CliError::InvalidManifest {
                                path: path.clone(),
                                reason,
                            }
                        })?,
                    };
                    match edited {
                        Some(updated) => {
                            let mut added = added_lines(&current, &updated);
                            if secret {
                                added = added.into_iter().map(redact_assignment).collect();
                            }
                            report.modified.push((path.clone(), added));
                            planned.push(PlannedWrite::Write {
                                path,
                                contents: updated,
                            });
                        }
                        None => report.unchanged.push(path),
                    }
                }
            }
        }

        // Phase 3 — commit, undoing every step taken when one is refused.
        if !dry_run {
            process::hold()?;
            let mut undo = Vec::new();
            for write in planned {
                if let Err(refused) = write.commit(&mut undo) {
                    return Err(roll_back(undo, refused));
                }
            }
        }

        Ok(report)
    }
}

/// The file a module written at `target` would meet: `target` itself, or the other form
/// rustc reads that module by, `<name>.rs` beside `<name>/mod.rs`.
pub(crate) fn standing(target: &Path) -> Option<PathBuf> {
    if target.exists() {
        return Some(target.to_path_buf());
    }
    if target.extension()? != "rs" {
        return None;
    }
    let other = if target.file_name()? == "mod.rs" {
        target.parent()?.with_extension("rs")
    } else {
        target.with_extension("").join("mod.rs")
    };
    other.is_file().then_some(other)
}

/// The module a file at `path` holds, `None` for a file of another kind.
fn module_at(path: &Path) -> Option<String> {
    if path.extension()? != "rs" {
        return None;
    }
    let name = if path.file_name()? == "mod.rs" {
        path.parent()?.file_name()?
    } else {
        path.file_stem()?
    };
    Some(name.to_string_lossy().into_owned())
}

enum PlannedWrite {
    Write { path: PathBuf, contents: String },
    Remove { path: PathBuf },
}

/// What restores the tree to before one committed step.
enum Undo {
    /// Delete a file the commit created, or was refused creating.
    Delete(PathBuf),
    /// Put back the bytes a file held.
    Restore(PathBuf, Vec<u8>),
    /// Remove a directory the commit created.
    RemoveDir(PathBuf),
}

impl PlannedWrite {
    /// Commit this step, pushing onto `undo` what reverses each part done.
    fn commit(self, undo: &mut Vec<Undo>) -> CliResult<()> {
        match self {
            Self::Write { path, contents } => {
                if let Some(parent) = path.parent() {
                    let created: Vec<PathBuf> = parent
                        .ancestors()
                        .take_while(|dir| !dir.is_empty() && !dir.exists())
                        .map(Path::to_path_buf)
                        .collect();
                    fs::create_dir_all(parent)
                        .map_err(CliError::file(FileAction::CreateDir, parent))?;
                    undo.extend(created.into_iter().rev().map(Undo::RemoveDir));
                }
                match fs::read(&path) {
                    Ok(before) => undo.push(Undo::Restore(path.clone(), before)),
                    Err(e) if e.kind() == ErrorKind::NotFound => {
                        undo.push(Undo::Delete(path.clone()));
                    }
                    Err(e) => return Err(CliError::file(FileAction::Read, &path)(e)),
                }
                write_whole(&path, contents.as_bytes())
                    .map_err(CliError::file(FileAction::Write, &path))
            }
            Self::Remove { path } => {
                let before = fs::read(&path).map_err(CliError::file(FileAction::Read, &path))?;
                fs::remove_file(&path).map_err(CliError::file(FileAction::Remove, &path))?;
                undo.push(Undo::Restore(path, before));
                Ok(())
            }
        }
    }
}

/// Have the file at `path` hold `contents`, or what it held: never a part of either, but
/// where no other file can take its place, one mounted alone, which is written over.
fn write_whole(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    // The file a link names is what changes, and the link stays.
    let Ok(path) = path.canonicalize() else {
        return fs::write(path, contents);
    };
    // One the system lets no one write is not renamed over.
    drop(fs::OpenOptions::new().write(true).open(&path)?);
    let Some(mut new) = unless_full(made_alike(&path))? else {
        return fs::write(&path, contents);
    };
    new.write_all(contents)?;
    match unless_full(new.persist(&path).map_err(|refused| refused.error))? {
        Some(_) => Ok(()),
        None => fs::write(&path, contents),
    }
}

/// An empty file beside the one at `path`, which can take its place: its owner's, under
/// its permissions.
fn made_alike(path: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let old = fs::metadata(path)?;
    let new = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, fchown};
        /// Whom the kernel names where a user namespace maps no owner: not the file's.
        const UNMAPPED: u32 = 65534;
        let owner = (old.uid(), old.gid());
        if old.nlink() > 1 || owner.0 == UNMAPPED || owner.1 == UNMAPPED {
            return Err(ErrorKind::Unsupported.into());
        }
        let made = new.as_file().metadata()?;
        // Root in a container writes the files of whoever mounted them.
        if (made.uid(), made.gid()) != owner {
            fchown(new.as_file(), Some(owner.0), Some(owner.1))?;
        }
    }
    new.as_file().set_permissions(old.permissions())?;
    Ok(new)
}

/// What the system refused as `None`, but a full disk, which would cut a file written over.
fn unless_full<T>(tried: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match tried {
        Ok(done) => Ok(Some(done)),
        Err(met)
            if matches!(
                met.kind(),
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded
            ) =>
        {
            Err(met)
        }
        Err(_) => Ok(None),
    }
}

/// Reverse every committed step, last first, and hand back `refused`; a step
/// that will not reverse is named beside it rather than dropped.
fn roll_back(undo: Vec<Undo>, refused: CliError) -> CliError {
    let mut left = Vec::new();
    for step in undo.iter().rev() {
        let (path, outcome) = match step {
            // A refused write may have created nothing: the file is already absent.
            Undo::Delete(path) => (
                path,
                fs::remove_file(path).or_else(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => Ok(()),
                    _ => Err(e),
                }),
            ),
            Undo::Restore(path, bytes) if fs::read(path).is_ok_and(|held| held == *bytes) => {
                (path, Ok(()))
            }
            Undo::Restore(path, bytes) => (path, write_whole(path, bytes)),
            Undo::RemoveDir(path) => (path, fs::remove_dir(path)),
        };
        if let Err(e) = outcome {
            left.push(format!("`{}` ({e})", path.display()));
        }
    }
    if left.is_empty() {
        refused
    } else {
        CliError::RollbackIncomplete {
            left: left.join(", "),
            source: Box::new(refused),
        }
    }
}

/// A `.env` assignment with its value withheld; a comment or any other line as is.
fn redact_assignment(line: String) -> String {
    match line.split_once('=') {
        Some((name, _)) if !line.trim_start().starts_with('#') => format!("{name}=<redacted>"),
        _ => line,
    }
}

/// Lines present in `new` but not in `old` (used for the wiring diff).
fn added_lines(old: &str, new: &str) -> Vec<String> {
    let old_lines: Vec<&str> = old.lines().collect();
    new.lines()
        .filter(|l| !l.trim().is_empty() && !old_lines.contains(l))
        .map(str::to_string)
        .collect()
}

impl Report {
    /// The tense to announce this report in — `verb("Created", "Would create")`.
    ///
    /// Read off the report rather than the caller's `dry_run` flag: only the commit
    /// knows which it was.
    pub(crate) fn verb(&self, past: &'static str, conditional: &'static str) -> &'static str {
        if self.dry_run { conditional } else { past }
    }

    /// Print the human-facing summary (`+ created`, `~ modified` + diff).
    pub(crate) fn print(&self, base: &Path) {
        if self.dry_run {
            println!("Dry run — no files written.\n");
        }
        for path in &self.created {
            println!("  + {}", rel(path, base));
        }
        for (from, to) in &self.moved {
            println!("  > {} → {}", rel(from, base), rel(to, base));
        }
        for path in &self.removed {
            println!("  - {}", rel(path, base));
        }
        for (path, added) in &self.modified {
            println!("  ~ {}", rel(path, base));
            for line in added {
                println!("      {}", line.trim_end());
            }
        }
    }

    /// Every `.rs` file the report touched — for best-effort formatting.
    pub(crate) fn rust_files(&self) -> Vec<PathBuf> {
        self.created
            .iter()
            .chain(self.moved.iter().map(|(_, to)| to))
            .chain(self.modified.iter().map(|(p, _)| p))
            .filter(|p| p.extension().is_some_and(|e| e == "rs"))
            .cloned()
            .collect()
    }
}

/// `path` as a reader standing at `base` names it: relative when under it.
pub(crate) fn rel(path: &Path, base: &Path) -> String {
    path.trim_prefix(base).display().to_string()
}

/// Run `rustfmt` over the given files, best-effort: a missing or failing
/// rustfmt never fails the command (the scaffold already wrote valid code).
pub(crate) fn rustfmt(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let mut rustfmt = std::process::Command::new("rustfmt");
    rustfmt
        .arg("--edition")
        .arg("2024")
        .args(paths)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // It writes the files in place: Ctrl-C is not its own.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut rustfmt, 0);
    let outcome = rustfmt.status();
    match outcome {
        Ok(status) if status.success() => {}
        Ok(status) => {
            eprintln!("note: generated code left unformatted: rustfmt exited with {status}")
        }
        Err(e) => eprintln!("note: generated code left unformatted: {e}"),
    }
}

/// `source` as the `rustfmt` [`rustfmt`] runs would leave it, `None` when it
/// cannot run: what a generator wrote, to compare a file on disk with.
pub(crate) fn rustfmt_source(source: &str) -> Option<String> {
    use std::io::Write;

    let mut child = std::process::Command::new("rustfmt")
        .arg("--edition")
        .arg("2024")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(source.as_bytes()).ok()?;
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaffold::ensure_decl;

    #[test]
    fn create_is_transactional_on_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("a.txt");
        fs::write(&existing, "keep").unwrap();

        let mut s = Scaffold::new();
        s.create(dir.path().join("new.txt"), "x");
        s.create(&existing, "overwrite"); // conflict → whole apply fails

        let err = s.apply(false).unwrap_err();
        assert!(matches!(err, CliError::AlreadyExists(_)));
        assert!(!dir.path().join("new.txt").exists());
        assert_eq!(fs::read_to_string(&existing).unwrap(), "keep");
    }

    #[test]
    fn dry_run_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Scaffold::new();
        s.create(dir.path().join("new.txt"), "x");
        let report = s.apply(true).unwrap();
        assert_eq!(report.created.len(), 1);
        assert!(!dir.path().join("new.txt").exists());
    }

    #[test]
    fn an_edit_holding_a_secret_reports_its_variable_and_never_its_value() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(".env.local");
        fs::write(&f, "APP_LOG=debug\n").unwrap();

        let mut s = Scaffold::new();
        s.edit_secret(
            &f,
            Box::new(|content: &str| Ok(Some(format!("{content}# a key\nAPP_KEY=s3cr3t\n")))),
        );
        let report = s.apply(true).unwrap();

        let (_, added) = &report.modified[0];
        assert_eq!(added, &["# a key", "APP_KEY=<redacted>"]);
    }

    #[test]
    fn a_move_rewrites_the_file_on_its_way_and_a_dry_run_moves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("entity.rs");
        let to = dir.path().join("entities/post.rs");
        fs::write(&from, "use super::service::PostsService;\n").unwrap();
        let rooted = || -> Transform {
            Box::new(|c: &str| Ok(Some(c.replace("super::", "crate::posts::"))))
        };

        let mut s = Scaffold::new();
        s.move_to(&from, &to, rooted());
        let report = s.apply(true).unwrap();
        assert_eq!(report.moved, vec![(from.clone(), to.clone())]);
        assert!(from.is_file() && !to.exists(), "a dry run moves nothing");

        let mut s = Scaffold::new();
        s.move_to(&from, &to, rooted());
        s.apply(false).unwrap();
        assert!(!from.exists());
        assert_eq!(
            fs::read_to_string(&to).unwrap(),
            "use crate::posts::service::PostsService;\n"
        );
    }

    #[test]
    fn a_refused_write_rolls_back_every_step_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("entity.rs");
        let edited = dir.path().join("mod.rs");
        fs::write(&from, "pub struct Model;\n").unwrap();
        fs::write(&edited, "mod entity;\n").unwrap();
        // A file where the last write needs a directory: the commit is refused there.
        fs::write(dir.path().join("blocked"), "").unwrap();

        let mut s = Scaffold::new();
        s.move_to(
            &from,
            dir.path().join("entities/post.rs"),
            Box::new(|_| Ok(None)),
        );
        s.edit(&edited, ensure_decl("mod entities;"));
        s.create(dir.path().join("fresh/new.rs"), "x");
        s.create(dir.path().join("blocked/late.rs"), "x");
        let refused = s.apply(false).unwrap_err();

        assert!(
            crate::error::chain(&refused).contains("blocked"),
            "{}",
            crate::error::chain(&refused)
        );
        assert_eq!(fs::read_to_string(&from).unwrap(), "pub struct Model;\n");
        assert_eq!(fs::read_to_string(&edited).unwrap(), "mod entity;\n");
        for gone in ["entities", "fresh"] {
            assert!(!dir.path().join(gone).exists(), "{gone} is rolled back");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_write_of_a_new_file_rolls_back_whole_and_reports_the_refusal_alone() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let edited = dir.path().join("mod.rs");
        fs::write(&edited, "mod service;\n").unwrap();
        let locked = dir.path().join("notes");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();

        let mut s = Scaffold::new();
        s.edit(&edited, ensure_decl("mod entity;"));
        s.create(locked.join("entity.rs"), "pub struct Model;\n");
        let refused = s.apply(false).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            matches!(
                &refused,
                CliError::File {
                    action: FileAction::Write,
                    ..
                }
            ),
            "the write is the refusal, and the rollback left nothing: {}",
            crate::error::chain(&refused)
        );
        assert_eq!(fs::read_to_string(&edited).unwrap(), "mod service;\n");
        assert!(!locked.join("entity.rs").exists());
    }

    #[test]
    fn a_move_onto_an_existing_file_is_refused_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("entity.rs");
        let to = dir.path().join("post.rs");
        fs::write(&from, "a").unwrap();
        fs::write(&to, "b").unwrap();

        let mut s = Scaffold::new();
        s.create(dir.path().join("new.rs"), "x");
        s.move_to(&from, &to, Box::new(|_| Ok(None)));
        assert!(matches!(
            s.apply(false).unwrap_err(),
            CliError::ModuleExists { .. }
        ));
        assert!(!dir.path().join("new.rs").exists());
        assert_eq!(fs::read_to_string(&to).unwrap(), "b");
    }

    /// rustc reads a module from `<name>.rs` or from `<name>/mod.rs`, and refuses both.
    #[test]
    fn a_module_is_never_written_beside_its_other_form() {
        for (standing, target, module) in [
            ("queue.rs", "queue/mod.rs", "queue"),
            ("event/mod.rs", "event.rs", "event"),
            ("event.rs", "event.rs", "event"),
        ] {
            for (moves, dry_run) in [(false, true), (false, false), (true, true), (true, false)] {
                let dir = tempfile::tempdir().unwrap();
                let at = |file: &str| dir.path().join(file);
                fs::create_dir_all(at(standing).parent().unwrap()).unwrap();
                fs::write(at(standing), "keep").unwrap();
                fs::write(at("from.rs"), "moved").unwrap();

                let mut s = Scaffold::new();
                s.create(at("beside.rs"), "x");
                if moves {
                    s.move_to(at("from.rs"), at(target), Box::new(|_| Ok(None)));
                } else {
                    s.create(at(target), "overwrite");
                }
                let refused = s.apply(dry_run).unwrap_err();

                assert!(
                    matches!(&refused, CliError::ModuleExists { name, path }
                        if name == module && *path == at(standing)),
                    "{standing} under {target}: {refused}"
                );
                assert!(!at("beside.rs").exists());
                assert!(standing == target || !at(target).exists());
                assert_eq!(fs::read_to_string(at(standing)).unwrap(), "keep");
                assert_eq!(fs::read_to_string(at("from.rs")).unwrap(), "moved");
            }
        }
    }

    #[test]
    fn a_removed_file_comes_back_when_a_later_step_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let capability = dir.path().join("capability.rs");
        fs::write(&capability, "pub struct Post;\n").unwrap();
        fs::write(dir.path().join("blocked"), "").unwrap();

        let mut s = Scaffold::new();
        s.remove(&capability);
        let report = s.apply(true).unwrap();
        assert_eq!(report.removed, vec![capability.clone()]);
        assert!(capability.is_file(), "a dry run removes nothing");

        let mut s = Scaffold::new();
        s.remove(&capability);
        s.create(dir.path().join("blocked/late.rs"), "x");
        s.apply(false).unwrap_err();
        assert_eq!(
            fs::read_to_string(&capability).unwrap(),
            "pub struct Post;\n"
        );

        let mut s = Scaffold::new();
        s.remove(dir.path().join("absent.rs"));
        assert!(matches!(
            s.apply(false).unwrap_err(),
            CliError::File {
                action: FileAction::Remove,
                ..
            }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_modified_file_is_replaced_whole_and_keeps_its_link_and_its_permissions() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let dir = tempfile::tempdir().unwrap();
        let (file, link) = (dir.path().join("list.rs"), dir.path().join("lib.rs"));
        fs::write(&file, "one\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&file, &link).unwrap();
        let old = fs::File::open(&link).unwrap();

        let mut s = Scaffold::new();
        s.edit(&link, Box::new(|text| Ok(Some(format!("{text}two\n")))));
        s.apply(false).unwrap();

        // Never written over: whoever holds it still reads all of it.
        assert_eq!(std::io::read_to_string(old).unwrap(), "one\n");
        assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n");
        assert!(link.is_symlink());
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);

        fs::set_permissions(&file, fs::Permissions::from_mode(0o440)).unwrap();
        let mut s = Scaffold::new();
        s.edit(&link, Box::new(|text| Ok(Some(format!("{text}three\n")))));
        s.apply(false).unwrap_err();
        assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    /// Another file would leave the other name with the old text.
    #[cfg(unix)]
    #[test]
    fn a_file_of_two_names_is_written_in_place_under_both() {
        let dir = tempfile::tempdir().unwrap();
        let (file, other) = (dir.path().join("lib.rs"), dir.path().join("other.rs"));
        fs::write(&file, "one\n").unwrap();
        fs::hard_link(&file, &other).unwrap();

        let mut s = Scaffold::new();
        s.edit(&file, Box::new(|text| Ok(Some(format!("{text}two\n")))));
        s.apply(false).unwrap();

        assert_eq!(fs::read_to_string(&other).unwrap(), "one\ntwo\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_full_disk_is_never_written_over() {
        for full in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded] {
            let refused = unless_full::<()>(Err(full.into())).unwrap_err();
            assert_eq!(refused.kind(), full);
        }
        for met in [ErrorKind::InvalidInput, ErrorKind::PermissionDenied] {
            assert!(unless_full::<()>(Err(met.into())).unwrap().is_none());
        }
    }

    /// A folder that takes no other file, as one mounted alone takes no other name.
    #[cfg(unix)]
    #[test]
    fn a_file_nothing_may_be_renamed_over_is_written_in_place() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        fs::write(&file, "one\n").unwrap();
        let folder = |mode| {
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
        };
        folder(0o555);
        let mut s = Scaffold::new();
        s.edit(&file, Box::new(|text| Ok(Some(format!("{text}two\n")))));
        let applied = s.apply(false);
        folder(0o755);
        applied.unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    }

    #[test]
    fn edit_records_unchanged_when_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("lib.rs");
        fs::write(&f, "pub mod posts;\n").unwrap();

        let mut s = Scaffold::new();
        s.edit(&f, ensure_decl("pub mod posts;"));
        let report = s.apply(false).unwrap();
        assert_eq!(report.unchanged.len(), 1);
        assert!(report.modified.is_empty());
    }
}
