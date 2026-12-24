//! [`Record`] — a row of `nestrs_migrations`, one per migration the database holds, and
//! the statements that keep it. The table is found on the session's own search path.
//!
//! Another role may create on that path, and what it left there runs as this one where it is
//! nearer than the server's own to what a text gives it (CVE-2018-1058). So a text of ours
//! gives a function or an operator the very types the server's own takes, and `format`, which
//! takes any, says its schema. The path itself stays: a trigger of the app's own, on a table
//! dropped or a right revoked, runs on it.

use nest_rs_config::Environment;
use sqlx::postgres::{PgArguments, PgRow, Postgres};
use sqlx::query::Query;
use sqlx::{FromRow, Row as _};

use super::migration::Migration;

#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) name: String,
    pub(crate) checksum: String,
    /// Begun, and never said to be done: what runs outside a transaction alone is left so.
    pub(crate) interrupted: bool,
    /// Where it was applied, as written.
    pub(crate) environment: String,
    /// When it was applied, or begun, as an operator reads it.
    pub(crate) at: String,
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
        })
    }
}

pub(crate) const EXISTS: &str = "SELECT to_regclass('nestrs_migrations') IS NOT NULL";

/// In the order they were applied.
pub(crate) const READ: &str = "\
SELECT name, checksum, environment, applied_at IS NULL AS interrupted,
       to_char(coalesce(applied_at, began_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI \"UTC\"') AS at
FROM nestrs_migrations ORDER BY place";

pub(crate) const CREATE: &str = "\
DO $create$
DECLARE
    one record;
BEGIN
    IF to_regclass('nestrs_migrations') IS NOT NULL THEN
        RETURN;
    END IF;
    CREATE TABLE nestrs_migrations (
        place bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        name text NOT NULL UNIQUE,
        checksum text NOT NULL,
        environment text NOT NULL,
        began_at timestamptz NOT NULL DEFAULT now(),
        applied_at timestamptz
    );
    -- Default privileges may have given another role the right to write it.
    FOR one IN
        SELECT g.privilege_type, c.relkind, c.oid::regclass AS object, g.grantee
        FROM pg_class c CROSS JOIN LATERAL aclexplode(c.relacl) g
        WHERE c.oid IN ('nestrs_migrations'::regclass, pg_get_serial_sequence('nestrs_migrations', 'place')::regclass)
          AND g.grantee <> c.relowner AND g.privilege_type <> 'SELECT'
    LOOP
        EXECUTE pg_catalog.format('REVOKE %s ON %s %s FROM %s', one.privilege_type,
            CASE one.relkind WHEN 'S' THEN 'SEQUENCE' ELSE 'TABLE' END, one.object,
            CASE one.grantee WHEN 0::oid THEN 'PUBLIC' ELSE one.grantee::regrole::text END);
    END LOOP;
END $create$";

/// Whether the database holds rows of anyone's but an extension's: in a table, a
/// materialized view or a foreign table.
pub(crate) const HELD: &str = "\
SELECT EXISTS (
    SELECT FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relkind IN ('r', 'p', 'm', 'f') AND n.nspname <> 'information_schema' AND n.nspname::text NOT LIKE 'pg\\_%'
      AND c.relname <> 'nestrs_migrations'
      AND NOT EXISTS (SELECT FROM pg_depend d
                      WHERE d.classid = 'pg_class'::regclass::oid AND d.objid = c.oid AND d.deptype = 'e')
)";

/// Whether another schema than the session's holds a record, which `fresh` would drop unread.
pub(crate) const OTHER_RECORD: &str = "\
SELECT EXISTS (
    SELECT FROM pg_class
    WHERE relkind IN ('r', 'p') AND relname = 'nestrs_migrations'
      AND oid IS DISTINCT FROM to_regclass('nestrs_migrations')::oid
)";

pub(crate) type Statement = Query<'static, Postgres, PgArguments>;

fn statement(text: &'static str) -> Statement {
    sqlx::query(text).persistent(false)
}

/// `migration` is the last begun, in `environment`, and applied where `applied`. One begun
/// before takes a new place and keeps its environment.
pub(crate) fn begun(
    migration: &'static Migration,
    environment: Environment,
    applied: bool,
) -> Statement {
    statement(
        "INSERT INTO nestrs_migrations (name, checksum, environment, applied_at) \
         VALUES ($1, $2, $3, CASE WHEN $4 THEN now() END) \
         ON CONFLICT (name) DO UPDATE SET place = DEFAULT, checksum = excluded.checksum, \
         began_at = now(), applied_at = excluded.applied_at",
    )
    .bind(migration.name)
    .bind(migration.checksum())
    .bind(environment.as_str())
    .bind(applied)
}

/// `migration`, begun, is applied.
pub(crate) fn done(migration: &'static Migration) -> Statement {
    statement("UPDATE nestrs_migrations SET applied_at = clock_timestamp() WHERE name = $1")
        .bind(migration.name)
}

/// `migration` is begun again, by what undoes it.
pub(crate) fn undoing(migration: &'static Migration) -> Statement {
    statement("UPDATE nestrs_migrations SET applied_at = NULL, began_at = now() WHERE name = $1")
        .bind(migration.name)
}

/// What development and test applied is `environment`'s: the names it takes.
pub(crate) fn claimed(environment: Environment) -> Statement {
    statement(
        "UPDATE nestrs_migrations SET environment = $1 \
         WHERE environment IN ('development', 'test') RETURNING name",
    )
    .bind(environment.as_str().to_owned())
}

/// `migration` is applied no more.
pub(crate) fn forget(migration: &'static Migration) -> Statement {
    statement("DELETE FROM nestrs_migrations WHERE name = $1").bind(migration.name)
}
