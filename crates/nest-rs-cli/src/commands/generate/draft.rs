//! `nestrs g migration <name>` where the migrations are files of SQL: drafted by the app's own
//! `draft` binary, which alone reads its entities, then dated, listed and written here.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

use super::migration::next_seq;
use crate::commands::doctor::{cascade_environment, process_env};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult, FileAction, read_if_exists};
use crate::migration_list::{MigrationList, add_migrations};
use crate::process;
use crate::scaffold::{Scaffold, rel, rustfmt};

/// What a developer answers to the questions of a draft, each as they typed it.
#[derive(Debug, Default)]
pub(crate) struct Answers {
    pub(crate) rename: Vec<String>,
    pub(crate) new: Vec<String>,
    pub(crate) keep: Vec<String>,
    pub(crate) drop: Vec<String>,
    pub(crate) reorder: Vec<String>,
}

impl Answers {
    pub(super) fn are_none(&self) -> bool {
        self.flags().is_empty()
    }

    fn flags(&self) -> Vec<&str> {
        let of = [
            ("--rename", &self.rename),
            ("--new", &self.new),
            ("--keep", &self.keep),
            ("--drop", &self.drop),
            ("--reorder", &self.reorder),
        ];
        let flags = of.into_iter().flat_map(|(flag, words)| {
            let words = words.iter();
            words.flat_map(move |word| [flag, word.as_str()])
        });
        flags.collect()
    }
}

/// What a migration written by hand opens with.
const EMPTY: &str = "\
-- to write: what applies it

-- down
-- to write: what undoes it; or, in place of the line above, why it cannot be undone
";

/// How a line only the developer can write is said.
const TO_WRITE: &str = "-- to write: ";

/// A file of a draft: its name, and its SQL.
pub(super) type Drafted = (String, String);

/// Write one file, to be filled by hand.
pub(super) fn empty(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    dry_run: bool,
) -> CliResult<()> {
    write(ws, list, vec![(name.to_owned(), EMPTY.to_owned())], dry_run)
}

/// Write what the entities say and no migration makes.
pub(super) fn draft(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    answers: &Answers,
    dry_run: bool,
) -> CliResult<()> {
    let folder = asked(ws, list, name, &answers.flags())?;
    match drafted(folder.path())? {
        files if files.is_empty() => Ok(()),
        files => {
            println!();
            write(ws, list, files, dry_run)
        }
    }
}

/// Have the app say what a draft would be, and end as it does where a migration is missing.
pub(super) fn check(ws: &NestrsWorkspace) -> CliResult<()> {
    Err(process::replaced_by(binary(ws)?.arg("--check"), "cargo"))
}

/// Run the app's own `draft` binary with these `flags`: the folder it wrote in. What it was made over
/// still stands then.
pub(super) fn asked(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    flags: &[&str],
) -> CliResult<TempDir> {
    let folder = tempfile::tempdir().map_err(|err| CliError::Anyhow(err.into()))?;
    let mut draft = binary(ws)?;
    draft.args([name, "--into"]).arg(folder.path()).args(flags);
    let before = sources(ws, &list.names)?;
    let status = process::run(&mut draft, "cargo")?;
    match status.success() {
        // It said why.
        false => Err(process::ended_as(status)),
        true if sources(ws, &list.names)? != before => Err(CliError::MigrationsEdited),
        true => Ok(folder),
    }
}

/// The source that holds the list, then the file of each of `names`; none for one that is not there.
pub(super) fn sources(ws: &NestrsWorkspace, names: &[String]) -> CliResult<Vec<Option<String>>> {
    let files = names.iter().map(|name| file(ws, name));
    let sources = [ws.migrations_lib()].into_iter().chain(files);
    sources.map(|path| read_if_exists(&path)).collect()
}

/// Where the SQL of the migration `name` is.
pub(super) fn file(ws: &NestrsWorkspace, name: &str) -> PathBuf {
    ws.migrations_sql().join(format!("{name}.sql"))
}

/// Print each of `files`, its name above it.
pub(super) fn print_sql(files: &[Drafted]) {
    for (name, sql) in files {
        println!("-- {name}.sql\n{}\n", sql.trim_end());
    }
}

/// The app's own `draft` binary, to be given its words.
fn binary(ws: &NestrsWorkspace) -> CliResult<Command> {
    let binary = ws.root.join("crates/seed/src/bin/draft.rs");
    if !binary.is_file() {
        return Err(CliError::NoDraft {
            path: binary.trim_prefix(&ws.root).to_path_buf(),
        });
    }
    let mut draft = in_environment(ws, environment()?);
    draft.args(["run", "-p", "seed", "--bin", "draft", "--"]);
    Ok(draft)
}

/// A `cargo` of the workspace, given the developer's terminal and run in `environment`.
pub(super) fn in_environment(ws: &NestrsWorkspace, environment: &str) -> Command {
    let mut cargo = Command::new("cargo");
    cargo
        .current_dir(&ws.root)
        .env(variable(), environment)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    cargo
}

fn variable() -> String {
    format!("{}_ENV", crate::context::env_prefix())
}

/// The environment the app's binaries run in here: the one the shell says, else, as `db.just` does,
/// the one whose `.env.development` names the services. None of a deployment.
pub(super) fn environment() -> CliResult<&'static str> {
    let variable = variable();
    let declared = process_env(&variable).unwrap_or_default();
    let declared = declared.to_string_lossy().trim().to_owned();
    match cascade_environment(Some(&declared)) {
        _ if declared.is_empty() => Ok("development"),
        "development" => Ok("development"),
        "test" => Ok("test"),
        _ => Err(CliError::DraftDeployed { variable, declared }),
    }
}

/// The files the process wrote in `folder`, in the order of their places.
fn drafted(folder: &Path) -> CliResult<Vec<Drafted>> {
    let read = CliError::file(FileAction::Read, folder);
    let entries = std::fs::read_dir(folder).and_then(Iterator::collect::<Result<Vec<_>, _>>);
    let mut paths: Vec<_> = entries
        .map_err(read)?
        .into_iter()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    let files = paths.into_iter().map(|path| {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let (_place, name) = stem.split_once('_').unwrap_or(("", &stem));
        let sql = std::fs::read_to_string(&path);
        Ok((
            name.to_owned(),
            sql.map_err(CliError::file(FileAction::Read, &path))?,
        ))
    });
    files.collect()
}

/// Date `files` after the last listed, list them and write them, in one transaction.
fn write(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    files: Vec<Drafted>,
    dry_run: bool,
) -> CliResult<()> {
    let files = dated(list, files);
    let names: Vec<_> = files.iter().map(|(name, _)| name.clone()).collect();
    if let (Some(last), Some(first)) = (list.names.last(), names.first())
        && first <= last
    {
        return Err(CliError::MigrationOutOfOrder {
            name: first.clone(),
            last: last.clone(),
        });
    }

    let mut s = Scaffold::new();
    let mut left = Vec::new();
    for (name, sql) in &files {
        let path = file(ws, name);
        left.extend(to_write(sql).map(|(line, what)| {
            let at = rel(&path, &ws.root);
            format!("  {at}:{line}: {what}")
        }));
        s.create(path, sql.clone());
    }
    let count = names.len();
    s.edit(ws.migrations_lib(), add_migrations(names));
    let what = match count {
        1 => "1 file".to_owned(),
        several => {
            format!("{several} files, so that the app keeps running while each is applied")
        }
    };
    wrote(ws, s, &what, &files, dry_run)?;
    if left.is_empty() {
        println!("Read them, then: nestrs run db up");
    } else {
        println!(
            "Left to you: write the SQL, then delete the `-- to write:` note, or the build is \
             refused:"
        );
        left.iter().for_each(|line| println!("{line}"));
        println!("Then: nestrs run db up");
    }
    Ok(())
}

/// `files`, each name dated after the last of `list`.
pub(super) fn dated(list: &MigrationList, files: Vec<Drafted>) -> Vec<Drafted> {
    let today = chrono::Utc::now().format("%Y%m%d").to_string();
    let day = list.names.last().and_then(|last| day(last));
    let day = day.map_or(today.as_str(), |last| last.max(&today));
    let first = next_seq(&list.names, &format!("{day}_"));
    let dated = files.into_iter().zip(first..);
    dated
        .map(|((name, sql), place)| (format!("{day}_{place:06}_{name}"), sql))
        .collect()
}

/// Commit `s`, and print it: it `did`, or on a dry run would do, `what`.
pub(super) fn written(
    ws: &NestrsWorkspace,
    s: Scaffold,
    [did, would]: [&'static str; 2],
    what: &str,
    dry_run: bool,
) -> CliResult<()> {
    let mut report = s.apply(dry_run)?;
    if !dry_run {
        rustfmt(&report.rust_files());
    }
    println!("{} {what}", report.verb(did, would));
    // The list holds the names of the files, which are printed already.
    for (_, added) in &mut report.modified {
        added.clear();
    }
    report.print(&ws.root);
    Ok(())
}

/// Commit `s`, which writes `files`, and print it as `what`, with their SQL on a dry run.
pub(super) fn wrote(
    ws: &NestrsWorkspace,
    s: Scaffold,
    what: &str,
    files: &[Drafted],
    dry_run: bool,
) -> CliResult<()> {
    written(ws, s, ["Wrote", "Would write"], what, dry_run)?;
    if dry_run {
        println!();
        print_sql(files);
    }
    Ok(())
}

/// The day `name` is dated, `20261229`, where it opens with one.
fn day(name: &str) -> Option<&str> {
    let (day, _) = name.split_once('_')?;
    (day.len() == 8 && day.chars().all(|c| c.is_ascii_digit())).then_some(day)
}

/// Each line `sql` leaves to the developer: its number, and what it is to say.
fn to_write(sql: &str) -> impl Iterator<Item = (usize, &str)> {
    let lines = sql.lines().zip(1..);
    lines.filter_map(|(line, nth)| Some((nth, line.split_once(TO_WRITE)?.1)))
}
