//! [`Record`] — a row of `nestrs_migrations`, one per migration the database holds and one per
//! name another stands for, and the statements that keep it. The table is found on the session's own
//! search path.
//!
//! Another role may create on that path, and what it left there runs as this one where the server
//! finds it first (CVE-2018-1058). So a text of ours says the schema of each table, function,
//! operator and type of the server's, `IN` and `LIKE`, which take none, being written by what they
//! stand for. The path itself stays: a trigger of the app's own, on a table dropped or a right
//! revoked, runs on it.

use nest_rs_config::Environment;
use sqlx::postgres::{PgArguments, PgRow, Postgres};
use sqlx::query::Query;
use sqlx::{FromRow, Row as _};

use super::migration::Migration;
use crate::ended::Ended;

#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) name: String,
    /// None where what stands for it alone ran here.
    pub(crate) checksum: Option<String>,
    /// Begun, and never said to be done: what runs outside a transaction alone is left so.
    pub(crate) interrupted: bool,
    /// Where it was applied, as written.
    pub(crate) environment: String,
    /// When it was applied, or begun, as an operator reads it.
    pub(crate) at: String,
    /// What stands for it since. A release before that one finds it held.
    pub(crate) replaced_by: Option<String>,
}

/// A row of [`READ`].
impl FromRow<'_, PgRow> for Record {
    fn from_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            name: row.try_get("name")?,
            checksum: row.try_get("checksum")?,
            interrupted: row.try_get("interrupted")?,
            environment: row.try_get("environment")?,
            at: row.try_get("at")?,
            replaced_by: row.try_get("replaced_by")?,
        })
    }
}

impl Record {
    /// Whether `migration` is no longer what was applied. Where it never ran, nothing says so.
    pub(crate) fn changed(&self, migration: &Migration) -> bool {
        let applied = self.checksum.as_ref();
        applied.is_some_and(|applied| *applied != migration.checksum())
    }
}

/// This role, and each it was given. The rights of a superuser are not asked, or it would trust
/// what anyone made.
macro_rules! mine {
    () => {
        "\
WITH RECURSIVE mine (held) AS (
    SELECT oid FROM pg_catalog.pg_roles WHERE rolname OPERATOR(pg_catalog.=) CURRENT_USER
    UNION
    SELECT given.roleid FROM pg_catalog.pg_auth_members given
    JOIN mine ON given.member OPERATOR(pg_catalog.=) mine.held
)
"
    };
}

/// Whose the record `$record` is, where there is one, and whether that is one of [`mine`].
macro_rules! owner {
    ($record:literal) => {
        concat!(
            mine!(),
            "\
SELECT pg_catalog.pg_get_userbyid(relowner)::pg_catalog.text,
       relowner OPERATOR(pg_catalog.=) ANY (ARRAY(SELECT held FROM mine))
FROM pg_catalog.pg_class
WHERE oid OPERATOR(pg_catalog.=) pg_catalog.to_regclass('",
            $record,
            "')::pg_catalog.oid"
        )
    };
}

/// The table the database's own record is, by the name it is found by.
pub(crate) const OWNER: (&str, &str) = ("nestrs_migrations", owner!("nestrs_migrations"));

/// The same of the one SeaORM keeps.
pub(crate) const SEAORM_OWNER: (&str, &str) = ("seaql_migrations", owner!("seaql_migrations"));

/// Each migration SeaORM applied, null where its row holds no `version`, or there is no such column.
pub(crate) const SEAORM_READ: &str = "\
SELECT pg_catalog.to_jsonb(one.*) OPERATOR(pg_catalog.->>) 'version'::pg_catalog.text
FROM seaql_migrations one";

/// What [`SEAORM_READ`] answered, in order, or why it is no record of SeaORM's.
pub(crate) fn seaorm_names(rows: Vec<(Option<String>,)>) -> Result<Vec<String>, String> {
    let names: Option<Vec<String>> = rows.into_iter().map(|(name,)| name).collect();
    let mut names = names
        .ok_or("`seaql_migrations` holds a row of no `version`: it is not as SeaORM keeps it")?;
    names.sort_unstable();
    Ok(names)
}

/// That `table`, a record, is `owner`'s, and is not read: a view, a trigger or a policy of theirs
/// would run as this role.
pub(crate) fn another_role(
    refused: impl FnOnce(String) -> Ended,
    table: &str,
    owner: &str,
) -> Ended {
    refused(format!(
        "`{table}` belongs to the role `{owner}`, and what it holds would run as this one"
    ))
    .with(
        "remedy",
        format!(
            "migrate as `{owner}` or as a role it was given to; if you do not know who made the \
             table, drop it"
        ),
    )
}

/// In the order they were applied.
pub(crate) const READ: &str = "\
SELECT name, checksum, environment, replaced_by, applied_at IS NULL AS interrupted,
       pg_catalog.to_char(coalesce(applied_at, began_at) AT TIME ZONE 'UTC',
           'YYYY-MM-DD HH24:MI \"UTC\"') AS at
FROM nestrs_migrations ORDER BY place";

/// One made since the run looked refuses it: nothing says whose that one is.
pub(crate) const CREATE: &str = "\
DO $create$
DECLARE
    one pg_catalog.record;
BEGIN
    CREATE TABLE nestrs_migrations (
        place pg_catalog.int8 GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name pg_catalog.text NOT NULL UNIQUE,
        checksum pg_catalog.text,
        environment pg_catalog.text NOT NULL,
        began_at pg_catalog.timestamptz NOT NULL DEFAULT pg_catalog.now(),
        applied_at pg_catalog.timestamptz,
        replaced_by pg_catalog.text
    );
    -- Default privileges may have given another role the right to write it.
    FOR one IN
        SELECT g.privilege_type, c.relkind, c.oid::pg_catalog.regclass AS object, g.grantee
        FROM pg_catalog.pg_class c CROSS JOIN LATERAL pg_catalog.aclexplode(c.relacl) g
        WHERE c.oid OPERATOR(pg_catalog.=) ANY (ARRAY['nestrs_migrations'::pg_catalog.regclass::pg_catalog.oid,
                pg_catalog.pg_get_serial_sequence('nestrs_migrations', 'place')::pg_catalog.regclass::pg_catalog.oid])
          AND g.grantee OPERATOR(pg_catalog.<>) c.relowner
          AND g.privilege_type OPERATOR(pg_catalog.<>) 'SELECT'
    LOOP
        EXECUTE pg_catalog.format('REVOKE %s ON %s %s FROM %s', one.privilege_type,
            CASE WHEN one.relkind OPERATOR(pg_catalog.=) 'S' THEN 'SEQUENCE' ELSE 'TABLE' END, one.object,
            CASE WHEN one.grantee OPERATOR(pg_catalog.=) 0::pg_catalog.oid THEN 'PUBLIC'
                ELSE one.grantee::pg_catalog.regrole::pg_catalog.text END);
    END LOOP;
END $create$";

/// Whether the database holds rows of anyone's but an extension's: in a table, a
/// materialized view or a foreign table.
pub(crate) const HELD: &str = "\
SELECT EXISTS (
    SELECT FROM pg_catalog.pg_class c
    JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) c.relnamespace
    WHERE c.relkind OPERATOR(pg_catalog.=) ANY ('{r,p,m,f}')
      AND n.nspname OPERATOR(pg_catalog.<>) 'information_schema'
      AND n.nspname OPERATOR(pg_catalog.!~~) 'pg\\_%'
      AND c.relname OPERATOR(pg_catalog.<>) 'nestrs_migrations'
      AND NOT EXISTS (
          SELECT FROM pg_catalog.pg_depend d
          WHERE d.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
            AND d.objid OPERATOR(pg_catalog.=) c.oid AND d.deptype OPERATOR(pg_catalog.=) 'e')
)";

/// What reads the environments of each record another schema than the session's holds, null for one
/// that is not this role's, which would run what its owner left there as this role.
pub(crate) const OTHER_RECORDS: &str = concat!(
    mine!(),
    "\
SELECT CASE WHEN c.relowner OPERATOR(pg_catalog.=) ANY (ARRAY(SELECT held FROM mine))
             AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
             AND pg_catalog.has_table_privilege(c.oid, 'SELECT')
    THEN pg_catalog.format('SELECT DISTINCT pg_catalog.to_jsonb(one.*) OPERATOR(pg_catalog.->>) \
             ''environment''::pg_catalog.text FROM %I.nestrs_migrations one', n.nspname) END
FROM pg_catalog.pg_class c
JOIN pg_catalog.pg_namespace n ON n.oid OPERATOR(pg_catalog.=) c.relnamespace
WHERE c.relkind OPERATOR(pg_catalog.=) ANY ('{r,p}')
  AND c.relname OPERATOR(pg_catalog.=) 'nestrs_migrations'
  AND (c.oid OPERATOR(pg_catalog.=) pg_catalog.to_regclass('nestrs_migrations')) IS NOT TRUE"
);

pub(crate) type Statement = Query<'static, Postgres, PgArguments>;

fn statement(text: &'static str) -> Statement {
    sqlx::query(text).persistent(false)
}

/// `migration` is the last begun, in `environment`, and applied where `applied`, and so is each
/// name it stands for that is not recorded. One begun before takes a new place and keeps its
/// environment.
pub(crate) fn begun(
    migration: &'static Migration,
    environment: Environment,
    applied: bool,
) -> Statement {
    statement(
        "WITH replaced AS ( \
             INSERT INTO nestrs_migrations (name, environment, applied_at, replaced_by) \
             SELECT one, $3, CASE WHEN $4 THEN pg_catalog.now() END, $1 \
             FROM pg_catalog.unnest($5) one \
             ON CONFLICT (name) DO UPDATE SET replaced_by = excluded.replaced_by \
         ) \
         INSERT INTO nestrs_migrations (name, checksum, environment, applied_at) \
         VALUES ($1, $2, $3, CASE WHEN $4 THEN pg_catalog.now() END) \
         ON CONFLICT (name) DO UPDATE SET place = DEFAULT, checksum = excluded.checksum, \
         began_at = pg_catalog.now(), applied_at = excluded.applied_at",
    )
    .bind(migration.name)
    .bind(migration.checksum())
    .bind(environment.as_str())
    .bind(applied)
    .bind(migration.replaces)
}

/// `migration`, begun, is applied, and what it stands for with it.
pub(crate) fn done(migration: &'static Migration) -> Statement {
    statement(
        "UPDATE nestrs_migrations SET applied_at = pg_catalog.clock_timestamp() \
         WHERE name OPERATOR(pg_catalog.=) $1 OR replaced_by OPERATOR(pg_catalog.=) $1",
    )
    .bind(migration.name)
}

/// `migration` is begun again, by what undoes it.
pub(crate) fn undoing(migration: &'static Migration) -> Statement {
    statement(
        "UPDATE nestrs_migrations SET applied_at = NULL, began_at = pg_catalog.now() \
         WHERE name OPERATOR(pg_catalog.=) $1",
    )
    .bind(migration.name)
}

/// What development and test applied is `environment`'s: the names it takes.
pub(crate) fn claimed(environment: Environment) -> Statement {
    statement(
        "UPDATE nestrs_migrations SET environment = $1 \
         WHERE environment OPERATOR(pg_catalog.=) ANY ('{development,test}') RETURNING name",
    )
    .bind(environment.as_str().to_owned())
}

/// `migration` is applied no more.
pub(crate) fn forget(migration: &'static Migration) -> Statement {
    statement("DELETE FROM nestrs_migrations WHERE name OPERATOR(pg_catalog.=) $1")
        .bind(migration.name)
}
