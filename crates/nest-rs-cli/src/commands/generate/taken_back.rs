//! `nestrs g migration <name> --remove`: a migration that is a file of SQL, and each one listed after
//! it, which was written over it, taken back where the database of development holds none of them.

use std::process::Stdio;

use super::draft::{environment, in_environment};
use crate::context::NestrsWorkspace;
use crate::error::{CliError, CliResult};
use crate::migration_list::{MigrationList, remove_migrations, undated};
use crate::process;
use crate::scaffold::{Scaffold, rustfmt};

pub(super) fn take_back(
    ws: &NestrsWorkspace,
    list: &MigrationList,
    name: &str,
    dry_run: bool,
) -> CliResult<()> {
    let mut names = list.names.iter();
    let first = names.rposition(|listed| undated(listed) == name);
    let first = first.ok_or_else(|| CliError::MigrationUnlisted(name.to_owned()))?;
    let names = &list.names[first..];
    environment()?;
    let held = held(ws, names)?;
    if held > 0 {
        return Err(CliError::MigrationsHeld(held));
    }

    let mut s = Scaffold::new();
    for name in names {
        s.remove(ws.migrations_sql().join(format!("{name}.sql")));
    }
    s.edit(ws.migrations_lib(), remove_migrations(names.to_vec()));
    let report = s.apply(dry_run)?;
    if !dry_run {
        rustfmt(&report.rust_files());
    }
    let files = if names.len() == 1 { "file" } else { "files" };
    let removed = report.verb("Removed", "Would remove");
    println!("{removed} {} {files}", names.len());
    report.print(&ws.root);
    Ok(())
}

/// How many of `names` the database of development holds, by the app's own `migrate`. Where that does
/// not answer, it said why, and this command ends as it did.
fn held(ws: &NestrsWorkspace, names: &[String]) -> CliResult<usize> {
    // `db.just` applies them there, whichever environment the shell says.
    let mut migrate = in_environment(ws, "development");
    migrate
        .args([
            "run",
            "-p",
            "migrations",
            "--bin",
            "migrate",
            "--",
            "status",
        ])
        .stdout(Stdio::piped());
    let answered = process::read(&mut migrate, "cargo")?;
    let status = String::from_utf8_lossy(&answered.stdout);
    if !answered.status.success() {
        print!("{status}");
        return Err(process::ended_as(answered.status));
    }
    let names = names.iter();
    Ok(names.filter(|name| !is_pending(&status, name)).count())
}

/// Whether `status` says that `name` is still to be applied. One it says anything else of, or
/// nothing, may be held.
fn is_pending(status: &str, name: &str) -> bool {
    status.lines().any(|line| {
        let said = line.trim_start().strip_prefix("pending ");
        let after = said.and_then(|said| said.trim_start().strip_prefix(name));
        after.is_some_and(|after| after.is_empty() || after.starts_with(' '))
    })
}
