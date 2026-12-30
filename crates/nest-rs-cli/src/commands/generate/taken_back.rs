//! `nestrs g migration <name> --remove`: a migration that is a file of SQL, and each one listed after
//! it, which was written over it, taken back where the database of development holds none of them.

use std::fs;

use nest_rs_codegen::__private::{MigrationDown, MigrationFile};

use super::draft::{Drafted, environment, file, in_environment, print_sql, sources};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult, FileAction, read_if_exists};
use crate::migration_list::{MigrationList, remove_migrations, undated};
use crate::process;
use crate::scaffold::{Report, Scaffold, rel, rustfmt};

/// Take back the last listed that is `name`, dated or not. The list is shortened first, and the
/// database asked by the app that reads it: what it knows is then what no file would, and a file that
/// does not compile is no longer in the way. The files leave after that answer, and the list is put
/// back whatever else happens.
pub(super) fn take_back(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    dry_run: bool,
) -> CliResult<()> {
    let mut names = list.names.iter();
    let snake = crate::naming::Names::parse(name).snake;
    let first = names.rposition(|listed| listed == name || undated(listed) == snake);
    let unlisted = || CliError::MigrationUnlisted(name.to_owned());
    let names = &list.names[first.ok_or_else(unlisted)?..];
    environment()?;
    let before = sources(ws, names)?;
    let files = names.iter().zip(&before[1..]);
    // One whose file is gone leaves the list alone.
    let files = files.filter_map(|(name, sql)| Some((name.clone(), sql.clone()?)));
    let files: Vec<Drafted> = files.collect();
    if let Some((name, _)) = files.iter().find(|(_, sql)| stands_for_others(sql)) {
        return Err(CliError::MigrationStandsForOthers(name.clone()));
    }

    let lib = ws.migrations_lib();
    let listed = before[0].as_deref().ok_or_else(unlisted)?;
    let shortened = remove_migrations(names.to_vec())(listed);
    let shortened = shortened.map_err(CliError::invalid_source(&lib))?;
    let shortened = shortened.ok_or_else(unlisted)?;
    let write = |text: &str| fs::write(&lib, text).map_err(CliError::file(FileAction::Write, &lib));

    process::hold()?;
    let taken = write(&shortened).and_then(|()| {
        let mut expected = before.clone();
        expected[0] = Some(shortened.clone());
        delete(ws, names, &files, &expected, dry_run)
    });
    if dry_run || taken.is_err() {
        // What another wrote there meanwhile is theirs.
        let put = match read_if_exists(&lib)? == Some(shortened) {
            true => write(listed),
            false => Err(CliError::MigrationsEdited),
        };
        if let Err(met) = put {
            return Err(CliError::RollbackIncomplete {
                left: format!("`{}` ({met})", rel(&lib, &ws.root)),
                source: Box::new(taken.err().unwrap_or(CliError::MigrationsEdited)),
            });
        }
    }
    let mut report = taken?;
    report.modified.push((lib, Vec::new()));
    if !dry_run {
        rustfmt(&report.rust_files());
    }
    let several = if files.len() == 1 { "" } else { "s" };
    let removed = report.verb("Removed", "Would remove");
    println!("{removed} {} file{several}", files.len());
    report.print(&ws.root);
    Ok(())
}

/// Print `files`, then remove them, where the database holds none of `names` and the sources are still
/// those `expected`.
fn delete(
    ws: &NestrsWorkspace,
    names: &[String],
    files: &[Drafted],
    expected: &[Option<String>],
    dry_run: bool,
) -> CliResult<Report> {
    let held = held(ws, names)?;
    if let Some((name, why)) = files.iter().find_map(|(name, sql)| {
        let why = held.contains(&name).then(|| never(sql)).flatten();
        why.map(|why| (name.clone(), why))
    }) {
        return Err(CliError::MigrationKept { name, why });
    }
    if !held.is_empty() {
        return Err(CliError::MigrationsHeld(held.len()));
    }
    if sources(ws, names)? != expected {
        return Err(CliError::MigrationsEdited);
    }
    process::hold()?;
    print_sql(files);
    let mut s = Scaffold::new();
    for (name, _) in files {
        s.remove(file(ws, name));
    }
    s.apply(dry_run)
}

/// Whether a migration is written in place of others. Its file may not be one yet, so no more is read
/// of it.
fn stands_for_others(sql: &str) -> bool {
    let mut lines = sql.lines();
    lines.any(|line| line.trim_start().starts_with("-- replaces"))
}

/// Why a migration cannot be undone, where it says so.
fn never(sql: &str) -> Option<String> {
    match MigrationFile::read(sql).ok()?.down {
        MigrationDown::Never { why } => Some(why),
        MigrationDown::Sql(_) => None,
    }
}

/// Each of `names`, which are off the list, that the database of development holds, by the app's own
/// `migrate`: it says no name but those it was given and those the database knows. Where it does not
/// answer, it said why, and this command ends as it did.
fn held<'a>(ws: &NestrsWorkspace, names: &'a [String]) -> CliResult<Vec<&'a String>> {
    // `db.just` applies them there, whichever environment the shell says.
    let mut migrate = in_environment(ws, "development");
    migrate.args([
        "run",
        "-p",
        "migrations",
        "--bin",
        "migrate",
        "--",
        "status",
    ]);
    let (ended, status) = process::read(&mut migrate, "cargo")?;
    if !ended.success() {
        print!("{status}");
        return Err(process::ended_as(ended));
    }
    if !status.trim_end().ends_with(" pending") {
        return Err(CliError::StatusUnread);
    }
    let is_said = |name: &&String| status.split_whitespace().any(|word| word == *name);
    Ok(names.iter().filter(is_said).collect())
}
