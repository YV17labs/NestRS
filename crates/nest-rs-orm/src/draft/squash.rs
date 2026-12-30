//! [`squashed`] — what a database holds as `pg_dump` says it, for the one migration that stands for
//! all that made it.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use nest_rs_core::__private::LineSafe;
use nest_rs_core::error_message;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer};
use sqlx::postgres::{PgConnection, PgRow};
use sqlx::{AssertSqlSafe, Executor as _, FromRow};
use tokio::process::Command;
use tokio::time::timeout;

use super::answer::shell;
use super::run::nothing;
use crate::ended::Ended;
use crate::migrations::{Migration, SEAORM_OWNER, SEAORM_READ, another_role};
use crate::scratch_database::ScratchDatabase;

/// How long `pg_dump` may take: a lock another session holds is waited for.
const WAIT: Duration = Duration::from_secs(10 * 60);

/// What a dump says of any database: nothing of who owns it nor of its server's disks, neither of
/// the two records, and the key that marks its text for `psql`.
const DUMP: [&str; 8] = [
    "--no-owner",
    "--no-tablespaces",
    "--no-table-access-method",
    "--no-statistics",
    "--encoding=UTF8",
    "--restrict-key=nestrs",
    "--exclude-table=seaql_migrations",
    "--exclude-table=nestrs_migrations",
];

/// The statement that counts the rows of each table, where there is one, an extension's left out.
const COUNT: &str = "\
SELECT pg_catalog.string_agg(pg_catalog.format(
    'SELECT %L::pg_catalog.text, (SELECT pg_catalog.count(*) FROM %2$I.%3$I)',
    pg_catalog.format('%I.%I', n.nspname, c.relname), n.nspname, c.relname),
    ' UNION ALL '::pg_catalog.text ORDER BY n.nspname, c.relname)
FROM pg_catalog.pg_class c
JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) c.relnamespace
WHERE c.relkind OPERATOR(pg_catalog.=) 'r'
  AND n.nspname OPERATOR(pg_catalog.!~~) 'pg\\_%'
  AND n.nspname OPERATOR(pg_catalog.<>) 'information_schema'
  AND c.relname OPERATOR(pg_catalog.<>) ALL ('{seaql_migrations,nestrs_migrations}')
  AND NOT EXISTS (
      SELECT FROM pg_catalog.pg_depend d
      WHERE d.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
        AND d.objid OPERATOR(pg_catalog.=) c.oid AND d.deptype OPERATOR(pg_catalog.=) 'e')";

/// What fills each materialized view that is filled, one after those it may read. A dump of the
/// schema alone leaves them all unfilled, and a query of one is then refused.
const FILLED: &str = "\
SELECT pg_catalog.format('REFRESH MATERIALIZED VIEW %I.%I;', n.nspname, c.relname)
FROM pg_catalog.pg_class c
JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) c.relnamespace
WHERE c.relkind OPERATOR(pg_catalog.=) 'm' AND c.relispopulated
ORDER BY c.oid";

/// Write in `into` what one migration is made of: `dump.sql`, and in `replaces.txt` each name it
/// stands for, one a line. They are those of `list`, or, where it lists none, those SeaORM applied
/// on the database `config` names. Answers what the command prints.
pub(super) async fn squashed(
    config: DatabaseConfig,
    list: &'static [Migration],
    into: &Path,
) -> Result<String, Ended> {
    let (dump, names, said) = if list.is_empty() {
        left_by_seaorm(&config).await?
    } else {
        let database = ScratchDatabase::alone(config, list).await;
        let database = database.map_err(nothing)?;
        let (dialer, mut session) = opened(database.config()).await?;
        // A migration wrote each of its rows.
        let dump = dump(&dialer, &mut session, "--inserts").await?;
        let names = list.iter().map(|migration| migration.name.to_owned());
        (dump, names.collect(), String::new())
    };
    let write = |name, text: &str| fs::write(into.join(name), text);
    write("dump.sql", &dump)
        .and_then(|()| write("replaces.txt", &names.join("\n")))
        .map_err(|met| Ended::unwritten(error_message(&met)))?;
    Ok(said)
}

/// The same of the database SeaORM's migrations made: its dump, their names, and what is printed.
/// No row of it is dumped, since nothing says whether a migration wrote it or someone did.
async fn left_by_seaorm(config: &DatabaseConfig) -> Result<(String, Vec<String>, String), Ended> {
    let (dialer, mut session) = opened(config).await?;
    let (table, owned) = SEAORM_OWNER;
    let owner: Vec<(String, bool)> = rows(&mut session, owned).await?;
    let names: Vec<(String,)> = match owner.into_iter().next() {
        None => Vec::new(),
        Some((_, true)) => rows(&mut session, SEAORM_READ).await?,
        Some((owner, false)) => return Err(another_role(Ended::unwritten, table, &owner)),
    };
    let mut names: Vec<_> = names.into_iter().map(|(name,)| name).collect();
    names.sort_unstable();
    let database = dialer.database();
    let made_by = match names.len() {
        0 => {
            return Err(Ended::unwritten(format!(
                "nothing is listed, and {database} holds no `{table}`: there is nothing to squash"
            )));
        }
        1 => "1 migration".to_owned(),
        several => format!("{several} migrations"),
    };
    let mut dump = dump(&dialer, &mut session, "--schema-only").await?;
    for (fill,) in rows::<(String,)>(&mut session, FILLED).await? {
        dump += &format!("{fill}\n");
    }
    let mut said = format!("The schema of {database}, which SeaORM made in {made_by}.\n");
    let count: Vec<(Option<String>,)> = rows(&mut session, COUNT).await?;
    let mut held: Vec<(String, i64)> = match count.into_iter().find_map(|(count,)| count) {
        Some(count) => rows(&mut session, &count).await?,
        None => Vec::new(),
    };
    held.retain(|(_, count)| *count > 0);
    if !held.is_empty() {
        let tables = held
            .iter()
            .map(|(table, count)| format!("{table} ({count})"));
        let named = held.iter().map(|(table, _)| format!("-t {}", shell(table)));
        said += &format!(
            "Rows are left where they are: {}. If a migration wrote them, add them to the file:\n  \
             pg_dump --data-only --inserts --no-owner {}\n",
            LineSafe(&tables.collect::<Vec<_>>().join(", ")),
            LineSafe(&named.collect::<Vec<_>>().join(" ")),
        );
    }
    Ok((dump, names, said))
}

async fn opened(config: &DatabaseConfig) -> Result<(DirectDialer, PgConnection), Ended> {
    let dialer = DirectDialer::new(config, "nestrs draft");
    let dialer = dialer.map_err(|met| Ended::unwritten(error_message(&met)))?;
    let opened = dialer.open().await;
    let (session, _) = opened.map_err(|met| Ended::unwritten(error_message(met.as_ref())))?;
    Ok((dialer, session))
}

/// What `session` answers to `asked`.
async fn rows<T>(session: &mut PgConnection, asked: &str) -> Result<Vec<T>, Ended>
where
    T: for<'r> FromRow<'r, PgRow>,
{
    let answered = session.fetch_all(sqlx::raw_sql(AssertSqlSafe(asked))).await;
    let read = answered.and_then(|rows| rows.iter().map(T::from_row).collect());
    read.map_err(|met| Ended::failed("nothing was written").because_of(&met))
}

/// What the database `session` is on holds, its rows as `with` says.
async fn dump(
    dialer: &DirectDialer,
    session: &mut PgConnection,
    with: &str,
) -> Result<String, Ended> {
    let server: Vec<(String,)> = rows(session, "SHOW server_version").await?;
    let server = server.iter().find_map(|(said,)| version(said));
    let found = Command::new("pg_dump").arg("--version").output().await;
    let found = found.map(|said| version(&String::from_utf8_lossy(&said.stdout)));
    may_dump(server.unwrap_or_default(), found)?;

    let mut tool = Command::new("pg_dump");
    tool.args(DUMP).arg(with);
    dialer.lends(tool.as_std_mut());
    let ran = tool
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .output();
    let Ok(ran) = timeout(WAIT, ran).await else {
        let why = format!("`pg_dump` was still not done after {WAIT:?}");
        return Err(Ended::unwritten(why));
    };
    let ran = ran.map_err(|met| Ended::unwritten(error_message(&met)))?;
    if !ran.status.success() {
        return Err(Ended::unwritten("`pg_dump` failed, and said why above"));
    }
    let dump = String::from_utf8(ran.stdout);
    let mut dump = dump.map_err(|met| {
        Ended::unwritten(format!("`pg_dump` said no UTF-8: {}", met.utf8_error()))
    })?;
    // The line that closes it for `psql` ends no statement: the next one would be read as its own.
    dump.truncate(dump.rfind("\\unrestrict").unwrap_or(dump.len()));
    Ok(dump)
}

/// The major and the minor `said` holds first: `pg_dump (PostgreSQL) 18.7 (Debian …)`.
fn version(said: &str) -> Option<(u32, u32)> {
    let digit = |c: char| c.is_ascii_digit();
    let number = said
        .split_whitespace()
        .find(|word| word.starts_with(digit))?;
    let mut parts = number.split(|c| !digit(c)).map(str::parse);
    Some((parts.next()?.ok()?, parts.next()?.unwrap_or(0)))
}

/// Whether the `pg_dump` that was `found` may dump the `server`. One older by a minor alone takes
/// for the app's what the server came to keep of its own beside a column.
fn may_dump(server: (u32, u32), found: io::Result<Option<(u32, u32)>>) -> Result<(), Ended> {
    let (major, minor) = server;
    let found = match found {
        Ok(Some(found)) if found >= server => return Ok(()),
        Ok(Some((major, minor))) => format!("this one is {major}.{minor}"),
        Ok(None) => "this one does not say which it is".to_owned(),
        Err(met) if met.kind() == ErrorKind::NotFound => "none is there".to_owned(),
        Err(met) => format!("this one does not run: {}", error_message(&met)),
    };
    Err(Ended::unwritten(format!(
        "the server is {major}.{minor}, so `pg_dump` {major}.{minor} or later is needed on the \
         PATH, and {found}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dump_is_taken_by_a_tool_as_recent_as_the_server() {
        let said = |said: &str| Ok(version(said));
        let server = version("18.7 (Debian 18.7-1.pgdg13+5)").expect("a version");
        for recent in [
            "pg_dump (PostgreSQL) 18.7",
            "pg_dump (PostgreSQL) 18.10 (Homebrew)\n",
            "pg_dump (PostgreSQL) 19beta1",
        ] {
            may_dump(server, said(recent)).expect(recent);
        }
        for (found, why) in [
            (
                said("pg_dump (PostgreSQL) 18.6 (Debian 18.6-1)"),
                "this one is 18.6",
            ),
            (said("pg_dump (PostgreSQL) 9.6.24"), "this one is 9.6"),
            (said("pg_dump"), "this one does not say which it is"),
            (Err(ErrorKind::NotFound.into()), "none is there"),
            (
                Err(ErrorKind::PermissionDenied.into()),
                "this one does not run: permission denied",
            ),
        ] {
            let refused = may_dump(server, found).expect_err(why);
            assert_eq!(
                refused.field("why"),
                Some(&*format!(
                    "the server is 18.7, so `pg_dump` 18.7 or later is needed on the PATH, and {why}"
                ))
            );
        }
    }
}
