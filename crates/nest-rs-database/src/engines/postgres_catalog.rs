//! What Postgres holds under the names entities give, read from its catalog: the names, the
//! types and the labels of a table, and no text of a default, of a check nor of a value.

use sqlx::Row as _;
use sqlx::postgres::PgRow;

use crate::engine::Catalog;
use crate::engine_error::{EngineError, ErrorClass};
use crate::engines::postgres::refused;
use crate::entity::EntityInfo;

/// The advisory lock a run of migrations holds: `nestrs`, in ASCII. A database's are its own.
pub const MIGRATION_LOCK: i64 = 0x6e65_7374_7273;

/// Two statements in one exchange: whether a migration runs, asked before the tables so that
/// none is read older than its answer, and the schemas a name with none is looked for in;
/// then the table under each name, a row for each. A trigger that runs before each row
/// inserted, `tgtype & 7`, may fill any of its columns.
///
/// `pg_get_expr` waits for a table another session is altering. Where that may be the
/// migration's, the first statement has the second refused at once ([`HELD`]), for its
/// transaction alone.
///
/// Every role reads all of it: `information_schema` hides what the role has no right on, and
/// `to_regclass` refuses to answer.
const CATALOG: &str = r#"
SELECT migrating, array_to_string(current_schemas(false), ', '),
    CASE WHEN migrating THEN set_config('lock_timeout', '1', true) END
FROM (SELECT EXISTS (
    SELECT FROM pg_locks
    WHERE locktype = 'advisory' AND objsubid = 1
        AND (classid::bigint << 32 | objid::bigint) = {lock}
        AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
)) run (migrating);
SELECT CASE WHEN c.oid IS NOT NULL THEN json_build_object(
    'name', c.nspname || '.' || c.relname,
    'kind', CASE c.relkind WHEN 'v' THEN 'a view' WHEN 'm' THEN 'a materialized view'
        WHEN 'f' THEN 'a foreign table' END,
    'columns', ARRAY(
        SELECT json_build_object(
            'name', a.attname,
            'sql', CASE
                WHEN e.typtype = 'e' THEN ARRAY[format('"%s"."%s"%s', s.nspname, e.typname, list)]
                    || CASE WHEN pg_type_is_visible(e.oid)
                        THEN ARRAY[format('"%s"%s', e.typname, list)] END
                WHEN NOT l.collisdeterministic
                    THEN ARRAY[word || ' under the nondeterministic collation ' || l.collname]
                WHEN word = 'varchar' THEN ARRAY[word, 'text']
                ELSE ARRAY[word] END,
            'labels', ARRAY(
                SELECT enumlabel FROM pg_enum WHERE enumtypid = e.oid ORDER BY enumsortorder),
            'nullable', NOT (a.attnotnull OR d.typnotnull) OR EXISTS (
                SELECT FROM pg_constraint
                WHERE conrelid = c.oid AND contype = 'n' AND NOT convalidated
                    AND conkey[1] = a.attnum),
            'generated', a.attgenerated <> '' OR a.attidentity = 'a',
            'filled', a.atthasdef OR a.attidentity <> '' OR d.typdefault IS NOT NULL OR c.triggered,
            'readable', has_schema_privilege(c.relnamespace, 'USAGE')
                AND has_schema_privilege(s.oid, 'USAGE')
                AND has_column_privilege(c.oid, a.attnum, 'SELECT'))
        FROM pg_attribute a
        JOIN pg_type d ON d.oid = a.atttypid
        LEFT JOIN pg_type b ON b.oid = d.typbasetype AND b.typtype = 'b'
        JOIN pg_type t ON t.oid = coalesce(b.oid, d.oid)
        JOIN pg_type e ON e.oid = CASE t.typcategory WHEN 'A' THEN t.typelem ELSE t.oid END
        JOIN pg_namespace s ON s.oid = e.typnamespace
        LEFT JOIN pg_collation l ON l.oid = a.attcollation
        CROSS JOIN LATERAL (SELECT CASE t.typcategory WHEN 'A' THEN '[]' ELSE '' END) y (list)
        CROSS JOIN LATERAL (SELECT CASE WHEN e.typcategory = 'D' OR e.typname = 'varchar'
            THEN e.typname ELSE format_type(e.oid, NULL) END || list) w (word)
        WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
        ORDER BY a.attnum),
    'indexes', ARRAY(
        SELECT json_build_object(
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
            'columns', ARRAY(
                SELECT ARRAY[a.attname, b.attname]
                FROM unnest(k.conkey, k.confkey) p (here, there)
                JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = p.here
                JOIN pg_attribute b ON b.attrelid = k.confrelid AND b.attnum = p.there),
            'tables', ARRAY[s.nspname || '.' || f.relname]
                || CASE WHEN pg_table_is_visible(f.oid) THEN ARRAY[f.relname::text] END,
            'on_delete', CASE k.confdeltype WHEN 'c' THEN 'cascade' WHEN 'n' THEN 'set null'
                WHEN 'd' THEN 'set default' ELSE 'restrict' END)
        FROM pg_constraint k
        JOIN pg_class f ON f.oid = k.confrelid
        JOIN pg_namespace s ON s.oid = f.relnamespace
        WHERE k.conrelid = c.oid AND k.contype = 'f'),
    'denied', ARRAY(
        SELECT way FROM unnest(ARRAY['INSERT', 'UPDATE', 'DELETE']) way
        WHERE NOT CASE way WHEN 'DELETE' THEN has_table_privilege(c.oid, way)
            ELSE has_any_column_privilege(c.oid, way) END)
) END::text
FROM (VALUES {asked}) asked (place, schema, name, live)
LEFT JOIN LATERAL (
    SELECT c.oid, c.relname, c.relkind, c.relnamespace, n.nspname, EXISTS (
        SELECT FROM pg_trigger
        WHERE tgrelid = c.oid AND tgtype & 7 = 7 AND tgenabled IN ('O', 'A')) AS triggered
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
    WHERE c.relname = asked.name AND c.relkind IN ('r', 'p', 'v', 'm', 'f')
        AND CASE WHEN asked.schema IS NULL THEN pg_table_is_visible(c.oid)
            ELSE n.nspname = asked.schema END
) c ON true
ORDER BY asked.place"#;

/// The text asking what stands under the table of each of `entities`: a name the macro took
/// holds no quote.
pub(super) fn text(entities: &[&'static EntityInfo]) -> String {
    let quoted = |name: Option<&str>| name.map_or("NULL".into(), |name| format!("'{name}'"));
    let asked = entities.iter().enumerate().map(|(place, entity)| {
        let table = entity.table.to_string();
        let (schema, name) = match table.split_once('.') {
            Some((schema, name)) => (Some(schema), name),
            None => (None, &*table),
        };
        let live = entity
            .deleted_at
            .map(|at| entity.columns[at].name.to_string());
        let (schema, live) = (quoted(schema), quoted(live.as_deref()));
        format!("({place}, {schema}, '{name}', {live})")
    });
    let asked: Vec<_> = asked.collect();
    CATALOG
        .replace("{lock}", &MIGRATION_LOCK.to_string())
        .replace("{asked}", &asked.join(", "))
}

/// `lock_not_available`: the migration running holds a table.
const HELD: &str = "55P03";

/// What `answer`, to the [`text`] asking for as many tables as `asked`, says.
pub(super) fn read(
    answer: Result<Vec<PgRow>, sqlx::Error>,
    asked: usize,
) -> Result<Catalog, EngineError> {
    let rows = match answer.map_err(|met| refused(&met)) {
        Err(met) if met.code() == Some(HELD) => {
            return Ok(Catalog {
                migrating: true,
                schemas: String::new(),
                tables: vec![None; asked],
            });
        }
        rows => rows?,
    };
    let unread = || EngineError::met(ErrorClass::Refused, "the catalog's answer does not read");
    let (first, tables) = rows.split_first().ok_or_else(unread)?;
    let tables = tables.iter().map(|row| {
        let table: Option<String> = row.try_get(0).map_err(|met| refused(&met))?;
        let table = table.map(|table| serde_json::from_str(&table).ok().ok_or_else(unread));
        table.transpose()
    });
    Ok(Catalog {
        migrating: first.try_get(0).map_err(|met| refused(&met))?,
        schemas: first.try_get(1).map_err(|met| refused(&met))?,
        tables: tables.collect::<Result<_, _>>()?,
    })
}
