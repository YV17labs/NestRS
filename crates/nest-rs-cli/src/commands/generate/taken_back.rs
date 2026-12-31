//! `nestrs g migration <name> --remove`: a migration that is a file of SQL, and each one listed after
//! it, which was written over it, taken back where the database of development holds none of them.

use nest_rs_codegen::__private::{MigrationDown, MigrationFile, unfinished_variable};

use super::draft::{Drafted, environment, file, in_environment, print_sql, sources, written};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult};
use crate::migration_list::{MigrationList, remove_migrations, undated};
use crate::process;
use crate::scaffold::Scaffold;

/// Take back the last listed that is `name`, dated or not, once the app said that the database holds
/// none of them. It is asked with the list as it stands: no source changes before it answers.
pub(super) fn take_back(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    dry_run: bool,
) -> CliResult<()> {
    let mut names = list.names.iter();
    let snake = crate::naming::Names::parse(name).snake;
    let first = names.rposition(|listed| listed == name || undated(listed) == snake);
    let first = first.ok_or_else(|| CliError::MigrationUnlisted(name.to_owned()))?;
    environment()?;
    let before = sources(ws, &list.names)?;
    let listed = list.names.iter().zip(&before[1..]);
    let unfinished = listed.clone().filter(|(_, sql)| {
        let sql = sql.as_deref();
        sql.is_some_and(MigrationFile::is_unfinished)
    });
    let unfinished: Vec<_> = unfinished.map(|(name, _)| name.as_str()).collect();
    let files = listed.skip(first);
    // The app does not compile where the file of one is gone, and says which.
    let files = files.filter_map(|(name, sql)| Some((name.clone(), sql.clone()?)));
    let files: Vec<Drafted> = files.collect();
    if let Some((name, _)) = files
        .iter()
        .find(|(_, sql)| MigrationFile::stands_for_others(sql))
    {
        return Err(CliError::MigrationStandsForOthers(name.clone()));
    }

    let status = status(ws, !unfinished.is_empty())?;
    let mut held = 0;
    for (name, sql) in &files {
        let said = status.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            let state = words.next()?;
            (words.next() == Some(name)).then_some((state, line))
        });
        let (state, line) = said.ok_or(CliError::StatusUnread)?;
        if state == "pending" {
            continue;
        }
        if let Some(why) = never(sql, line) {
            let name = name.clone();
            return Err(CliError::MigrationKept { name, why });
        }
        held += 1;
    }
    if held > 0 {
        return Err(match unfinished.join(", ") {
            none if none.is_empty() => CliError::MigrationsHeld(held),
            unfinished => CliError::MigrationsHeldUnfinished { held, unfinished },
        });
    }
    if sources(ws, &list.names)? != before {
        return Err(CliError::MigrationsEdited);
    }

    // The list first: it never names a file that is gone.
    let mut s = Scaffold::new();
    s.edit(
        ws.migrations_lib(),
        remove_migrations(list.names[first..].to_vec()),
    );
    for (name, _) in &files {
        s.remove(file(ws, name));
    }
    let what = match files.len() {
        1 => "1 file".to_owned(),
        several => format!("{several} files"),
    };
    written(ws, s, ["Removed", "Would remove"], &what, dry_run)?;
    println!();
    print_sql(&files);
    Ok(())
}

/// Why a migration the database holds, as `line` of the status says, cannot be undone there.
fn never(sql: &str, line: &str) -> Option<String> {
    if let Some((_, by)) = line.split_once("replaced by ") {
        return Some(format!("`{by}` replaced it there"));
    }
    match MigrationFile::read(sql).ok()?.down {
        MigrationDown::Never { why } => Some(why),
        MigrationDown::Sql(_) => None,
    }
}

/// Where each migration listed stands on the database of development, as the app's own `migrate`
/// says it. Where it does not answer, it said why, and this command ends as it did.
fn status(ws: &NestrsWorkspace, is_unfinished: bool) -> CliResult<String> {
    // `db.just` applies them there, whichever environment the shell says.
    let mut migrate = in_environment(ws, "development");
    // Only where one is unfinished: the developer's own build is else the one that answers.
    if is_unfinished {
        migrate.env(unfinished_variable(), "listed");
    }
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
    if ended.success() {
        return Ok(status);
    }
    print!("{status}");
    Err(process::ended_as(ended))
}
