//! What Postgres holds under the names entities give, read from its catalog: the names, the
//! types and the labels of a table, and no text of a default, of a check nor of a value.

use std::future::ready;

use futures_util::TryStreamExt as _;
use sqlx::postgres::{PgConnection, PgRow};
use sqlx::{AssertSqlSafe, Executor as _, Row as _};

use crate::engine::Catalog;
use crate::engine_error::{EngineError, ErrorClass};
use crate::engines::postgres::refused;
use crate::entity::EntityInfo;

/// The advisory lock a run of migrations holds: `nestrs`, in ASCII. A database's are its own.
pub const MIGRATION_LOCK: i64 = 0x6e65_7374_7273;

/// One exchange, so one transaction, which what it sets does not outlive. Whether a migration
/// runs is asked before the tables, so that none is read older than its answer; then the table
/// under each name, a row for each. A trigger that runs before each row inserted,
/// `tgtype & 7`, may fill any of its columns.
///
/// It reads as the app's role, on a path another may create in: past the first statement, whose
/// every name says its schema, nothing but the server's own is called (CVE-2018-1058). The
/// schemas of that path are kept for `tables` and `types`, what a name with none finds there.
///
/// `pg_get_expr` waits for a table another session holds. The reading gives way at once, for
/// its transaction alone: waiting there would hold a snapshot, and say nothing.
///
/// A domain over another says neither the size nor the `NOT NULL` of that one, and a column is held
/// to both. The walk over them is within a `CASE`: one of each column tripled the time of the whole.
///
/// A default of no value is none: a bounded type keeps one as an expression, printed
/// `NULL::character varying` where a text is quoted. That printing names no table, so it waits for
/// none, which a generated column's would need.
///
/// Every role reads all of it: `information_schema` hides what the role has no right on, and
/// `to_regclass` refuses to answer.
const CATALOG: &str = r#"
SELECT pg_catalog.array_to_string(pg_catalog.current_schemas(false), ', '), pg_catalog.set_config(
    'nestrs.schemas', pg_catalog.current_schemas(false)::pg_catalog.text, true);
SET LOCAL search_path = pg_catalog;
SET LOCAL lock_timeout = 1;
SELECT EXISTS (
    SELECT FROM pg_locks
    WHERE locktype = 'advisory' AND objsubid = 1
        AND (classid::bigint << 32 | objid::bigint) = {lock}
        AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
);
WITH path (schema, place) AS (
    SELECT n.oid, p.place
    FROM unnest(current_setting('nestrs.schemas')::name[]) WITH ORDINALITY p (name, place)
    JOIN pg_namespace n ON n.nspname = p.name
), tables (oid) AS (
    SELECT DISTINCT ON (relname) oid FROM pg_class JOIN path ON schema = relnamespace
    ORDER BY relname, place
), types (oid) AS (
    SELECT DISTINCT ON (typname) oid FROM pg_type JOIN path ON schema = typnamespace
    ORDER BY typname, place
)
SELECT CASE WHEN c.oid IS NOT NULL THEN json_build_object(
    'name', c.nspname || '.' || c.relname,
    'view', c.relkind IN ('v', 'm', 'f'),
    'columns', ARRAY(
        SELECT json_build_object(
            'name', a.attname,
            'sql', CASE
                WHEN e.typtype = 'e' THEN ARRAY[format('"%s"."%s"%s', s.nspname, e.typname, list)]
                    || CASE WHEN e.oid IN (TABLE types)
                        THEN ARRAY[format('"%s"%s', e.typname, list)] END
                WHEN NOT l.collisdeterministic
                    THEN ARRAY[word || ' under the nondeterministic collation ' || l.collname]
                WHEN word = 'varchar' THEN ARRAY[word, 'text']
                ELSE ARRAY[word] END,
            'size', CASE WHEN word IN ('varchar', 'numeric') THEN regexp_match(
                format_type(t.oid, greatest(a.atttypmod, domains[1])),
                '\((\d+)(?:,(-?\d+))?\)')::integer[] END,
            'labels', ARRAY(
                SELECT enumlabel FROM pg_enum WHERE enumtypid = e.oid ORDER BY enumsortorder),
            'nullable', NOT required OR EXISTS (
                SELECT FROM pg_constraint
                WHERE conrelid = c.oid AND contype = 'n' AND NOT convalidated
                    AND conkey[1] = a.attnum),
            'required', required,
            'generated', a.attgenerated <> '' OR a.attidentity = 'a',
            'stored', a.attgenerated <> 'v',
            'filled', given NOT LIKE 'NULL::%' OR a.attidentity <> '' OR a.attgenerated <> ''
                OR c.triggered,
            'defaulted', given NOT LIKE 'NULL::%',
            'readable', has_schema_privilege(c.relnamespace, 'USAGE')
                AND has_schema_privilege(s.oid, 'USAGE')
                AND has_column_privilege(c.oid, a.attnum, 'SELECT'))
        FROM pg_attribute a
        JOIN pg_type d ON d.oid = a.atttypid
        LEFT JOIN pg_type b ON b.oid = pg_basetype(d.oid) AND b.typtype = 'b'
        JOIN pg_type t ON t.oid = coalesce(b.oid, d.oid)
        JOIN pg_type e ON e.oid = CASE t.typcategory WHEN 'A' THEN t.typelem ELSE t.oid END
        JOIN pg_namespace s ON s.oid = e.typnamespace
        LEFT JOIN pg_collation l ON l.oid = a.attcollation
        CROSS JOIN LATERAL (SELECT CASE t.typcategory WHEN 'A' THEN '[]' ELSE '' END) y (list)
        CROSS JOIN LATERAL (SELECT CASE WHEN e.typcategory = 'D' OR e.typname = 'varchar'
            THEN e.typname ELSE format_type(e.oid, NULL) END || list) w (word)
        CROSS JOIN LATERAL (SELECT CASE WHEN d.typtype = 'd' THEN (
            WITH RECURSIVE over (base, size, held) AS (
                SELECT d.typbasetype, d.typtypmod, d.typnotnull
                UNION ALL SELECT o.typbasetype, o.typtypmod, o.typnotnull
                FROM over JOIN pg_type o ON o.oid = base)
            SELECT ARRAY[max(size), bool_or(held)::integer] FROM over) END) o (domains)
        LEFT JOIN pg_attrdef f ON f.adrelid = c.oid AND f.adnum = a.attnum AND a.attgenerated = ''
        CROSS JOIN LATERAL (SELECT a.attnotnull OR coalesce(domains[2] = 1, false),
            coalesce(pg_get_expr(f.adbin, 0), d.typdefault, 'NULL::')) v (required, given)
        WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
        ORDER BY a.attnum),
    'indexes', ARRAY(
        SELECT json_build_object(
            'name', (SELECT relname FROM pg_class WHERE oid = i.indexrelid),
            'columns', ARRAY(
                SELECT a.attname
                FROM unnest(i.indkey[:i.indnkeyatts - 1]) WITH ORDINALITY k (num, place)
                LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.num
                ORDER BY k.place),
            'unique', i.indisunique AND i.indimmediate,
            'live', CASE WHEN i.indpred IS NOT NULL THEN asked.live END)
        FROM pg_index i
        WHERE i.indrelid = c.oid AND i.indisvalid AND (i.indpred IS NULL
            OR pg_get_expr(i.indpred, c.oid) = '(' || quote_ident(asked.live) || ' IS NULL)')),
    'foreign_keys', ARRAY(
        SELECT json_build_object(
            'name', k.conname,
            'columns', ARRAY(
                SELECT ARRAY[a.attname, b.attname]
                FROM unnest(k.conkey, k.confkey) p (here, there)
                JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = p.here
                JOIN pg_attribute b ON b.attrelid = k.confrelid AND b.attnum = p.there),
            'tables', ARRAY[s.nspname || '.' || f.relname]
                || CASE WHEN f.oid IN (TABLE tables) THEN ARRAY[f.relname::text] END,
            'on_delete', CASE k.confdeltype WHEN 'c' THEN 'cascade' WHEN 'n' THEN 'set null'
                WHEN 'd' THEN 'set default' ELSE 'restrict' END)
        FROM pg_constraint k
        JOIN pg_class f ON f.oid = k.confrelid
        JOIN pg_namespace s ON s.oid = f.relnamespace
        WHERE k.conrelid = c.oid AND k.contype = 'f' AND k.conenforced),
    'denied', ARRAY(
        SELECT way FROM unnest(ARRAY['INSERT', 'UPDATE', 'DELETE']) way
        WHERE CASE way WHEN 'DELETE' THEN NOT has_table_privilege(c.oid, way)
            WHEN 'UPDATE' THEN NOT has_any_column_privilege(c.oid, way)
            ELSE EXISTS (
                SELECT FROM pg_attribute
                WHERE attrelid = c.oid AND attname = ANY (asked.columns)
                    AND NOT has_column_privilege(c.oid, attnum, way)) END)
) END::text
FROM (VALUES {asked}) asked (place, schema, name, live, columns)
LEFT JOIN LATERAL (
    SELECT c.oid, c.relname, c.relkind, c.relnamespace, n.nspname, EXISTS (
        SELECT FROM pg_trigger
        WHERE tgrelid = c.oid AND tgtype & 7 = 7 AND tgenabled IN ('O', 'A')) AS triggered
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relname = asked.name AND c.relkind IN ('r', 'p', 'v', 'm', 'f')
        AND CASE WHEN asked.schema IS NULL THEN c.oid IN (TABLE tables)
            ELSE n.nspname = asked.schema END
) c ON true
ORDER BY asked.place"#;

/// What the database `session` is on holds under the table of each of `entities`, whatever the role
/// may read of it. `session` is in no transaction.
pub fn catalog<'s>(
    session: &'s mut PgConnection,
    entities: &[&'static EntityInfo],
) -> impl Future<Output = Result<Catalog, EngineError>> + use<'s> {
    let (text, asked) = (text(entities), entities.len());
    let answers = session.fetch(sqlx::raw_sql(AssertSqlSafe(text)));
    async move {
        let mut rows = Vec::new();
        let ended = answers.try_for_each(|row| {
            rows.push(row);
            ready(Ok(()))
        });
        let ended = ended.await.map_err(|met| refused(&met));
        read(&rows, ended, asked)
    }
}

/// The text asking what stands under the table of each of `entities`: a name the macro took
/// holds no quote.
fn text(entities: &[&'static EntityInfo]) -> String {
    let asked = entities.iter().enumerate().map(|(place, entity)| {
        let table = entity.table.to_string();
        let (schema, name) = match table.split_once('.') {
            Some((schema, name)) => (Some(schema), name),
            None => (None, &*table),
        };
        let schema = schema.map_or("NULL".into(), |schema| format!("'{schema}'"));
        let names = entity.columns.iter().map(|column| column.name.to_string());
        let names: Vec<_> = names.collect();
        let live = entity.deleted_at.map_or("deleted_at", |at| &names[at]);
        let columns = names.join("', '");
        format!("({place}, {schema}, '{name}', '{live}', ARRAY['{columns}'])")
    });
    let asked: Vec<_> = asked.collect();
    CATALOG
        .replace("{lock}", &MIGRATION_LOCK.to_string())
        .replace("{asked}", &asked.join(", "))
}

/// What `rows` say, and how their answer `ended`, to the [`text`] asking for as many tables as
/// `asked`.
fn read(
    rows: &[PgRow],
    ended: Result<(), EngineError>,
    asked: usize,
) -> Result<Catalog, EngineError> {
    let migrating = rows.get(1).map(|row| row.try_get(0));
    let migrating = migrating.transpose().map_err(|met| refused(&met))?;
    match ended {
        Err(met) if met.class() != ErrorClass::Contended => return Err(met),
        // The run holds one of them.
        Err(_) if migrating == Some(true) => {
            return Ok(Catalog {
                migrating: true,
                schemas: String::new(),
                tables: vec![None; asked],
            });
        }
        Err(_) => return Err(contended("another session holds one of its tables")),
        Ok(()) => {}
    }
    // Null where a column was dropped since the statement began: the server's functions read
    // the catalog as it is by then.
    let unread = || contended("the catalog's answer does not read");
    let [schemas, _, tables @ ..] = rows else {
        return Err(unread());
    };
    let tables = tables.iter().map(|row| {
        let table: Option<String> = row.try_get(0).map_err(|met| refused(&met))?;
        let table = table.map(|table| serde_json::from_str(&table).ok().ok_or_else(unread));
        table.transpose()
    });
    Ok(Catalog {
        migrating: migrating.unwrap_or_default(),
        schemas: schemas.try_get(0).map_err(|met| refused(&met))?,
        tables: tables.collect::<Result<_, _>>()?,
    })
}

fn contended(said: &'static str) -> EngineError {
    EngineError::met(ErrorClass::Contended, said)
}
