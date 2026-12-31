//! [`Standing`] — what the scratch database holds, in the words a statement writes: what the boot's
//! catalog leaves out, the text of a default, of an index and of a key, which a way down is made of.
//!
//! None of it is a value of a developer's row: the database holds what committed files make, and
//! [`Rehearsal`](super::rehearsal::Rehearsal) emptied its tables.

use std::collections::BTreeSet;

use serde::Deserialize;

use super::names::Name;

#[derive(Debug, Default, Deserialize)]
pub(super) struct Standing {
    /// The schemas the app's path finds a name in, in its order.
    pub(super) path: Vec<String>,
    pub(super) schemas: BTreeSet<String>,
    /// The words no name is written as without quotes.
    pub(super) words: BTreeSet<String>,
    /// Each table, view, index and sequence: one name is one of them in its schema.
    pub(super) taken: BTreeSet<Name>,
    /// Each table but the framework's own, SeaORM's record, an extension's and a partition.
    pub(super) tables: Vec<StandingTable>,
    /// Each type of labels but an extension's.
    pub(super) types: Vec<StandingType>,
    /// Each function whose source Postgres reads when it runs, and never before.
    pub(super) functions: Vec<StandingFunction>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingTable {
    pub(super) name: Name,
    /// Whether it may hold a row.
    pub(super) filled: bool,
    pub(super) columns: Vec<StandingColumn>,
    pub(super) indexes: Vec<StandingIndex>,
    pub(super) foreign_keys: Vec<StandingKey>,
    /// Each trigger that may fill any column of a row inserted.
    pub(super) triggers: Vec<String>,
    /// The name of each of its constraints.
    pub(super) constraints: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingColumn {
    pub(super) name: String,
    /// Its type whole: its length, its collation.
    pub(super) sql: String,
    pub(super) domain: bool,
    /// Whether that domain, or one it is made of, refuses a value.
    pub(super) domain_checked: bool,
    /// Whether an index with a condition or an expression, or a check, reads it: each is held to every
    /// row again where the type changes, even one that changes no value. A check no row standing was
    /// held to is not then either.
    pub(super) checked: bool,
    /// Whether its values are in the table, and none is computed where it is read.
    pub(super) stored: bool,
    pub(super) default: Option<String>,
    /// Whether it is filled where a row is written without it, whatever a trigger does.
    pub(super) filled: bool,
    /// Whether the table numbers it, as an identity.
    pub(super) identity: bool,
    /// The constraint refusing it a null that no row standing was held to yet.
    pub(super) unchecked: Option<String>,
    /// What it is computed from, where it is.
    pub(super) computed: Option<String>,
    /// The sequence it owns and its type, where a `serial` made it.
    pub(super) sequence: Option<(String, String)>,
    /// The indexes and the constraints that go with it, in the server's words.
    pub(super) leaves_with: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingIndex {
    pub(super) name: String,
    /// Its columns, an expression being an empty one.
    pub(super) columns: Vec<String>,
    pub(super) unique: bool,
    pub(super) primary: bool,
    /// Whether it holds the rows alone whose one column is null.
    pub(super) live: bool,
    pub(super) method: String,
    pub(super) nulls_not_distinct: bool,
    /// Whether it orders its columns otherwise than each says itself.
    pub(super) ordered_otherwise: bool,
    /// Whether an entity has the words for it: its columns, in their order, and nothing else.
    pub(super) plain: bool,
    pub(super) definition: String,
    /// The constraint it was made for.
    pub(super) constraint: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingKey {
    pub(super) name: String,
    pub(super) columns: Vec<String>,
    pub(super) to: Name,
    /// The column of `to` each of `columns` points at, and the index they are found by.
    pub(super) targets: Vec<String>,
    pub(super) index: String,
    pub(super) definition: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingType {
    pub(super) name: Name,
    pub(super) labels: Vec<String>,
    pub(super) stored_in: Vec<Stored>,
}

#[derive(Debug, Deserialize)]
pub(super) struct StandingFunction {
    /// Its name and what it takes.
    pub(super) name: String,
    source: String,
}

/// A column a type of labels is stored in.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Stored {
    pub(super) table: Name,
    pub(super) column: String,
    pub(super) list: bool,
    pub(super) default: Option<String>,
}

impl StandingColumn {
    /// Its type, where a length or a precision bounds it.
    pub(super) fn length(&self) -> Option<&str> {
        let (sql, _) = self.sql.split_once(" COLLATE ").unwrap_or((&self.sql, ""));
        sql.contains('(').then_some(sql)
    }
}

impl StandingFunction {
    /// Whether its source holds `word`: what it is there, a plain search does not say.
    fn holds(&self, word: &str) -> bool {
        // Postgres reads a name in any case.
        let (source, word) = (self.source.to_lowercase(), word.to_lowercase());
        let inside = |next: Option<char>| next.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let mut found = source.match_indices(&word);
        !word.is_empty()
            && found.any(|(at, _)| {
                let after = source[at + word.len()..].chars().next();
                !inside(source[..at].chars().next_back()) && !inside(after)
            })
    }
}

impl Standing {
    /// The functions whose source holds `word`.
    pub(super) fn naming(&self, word: &str) -> impl Iterator<Item = &StandingFunction> {
        let functions = self.functions.iter();
        functions.filter(move |function| function.holds(word))
    }

    pub(super) fn table(&self, name: &Name) -> Option<&StandingTable> {
        self.tables.iter().find(|table| table.name == *name)
    }

    pub(super) fn column(&self, table: &Name, name: &str) -> Option<&StandingColumn> {
        let mut columns = self.table(table)?.columns.iter();
        columns.find(|column| column.name == name)
    }

    pub(super) fn index(&self, table: &Name, name: &str) -> Option<&StandingIndex> {
        let mut indexes = self.table(table)?.indexes.iter();
        indexes.find(|index| index.name == name)
    }

    pub(super) fn foreign_key(&self, table: &Name, name: &str) -> Option<&StandingKey> {
        let mut keys = self.table(table)?.foreign_keys.iter();
        keys.find(|key| key.name == name)
    }

    pub(super) fn of_type(&self, name: &Name) -> Option<&StandingType> {
        self.types.iter().find(|one| one.name == *name)
    }

    /// Where `written`, the name of an entity's table or of a field's type, stands, or is to: the
    /// first schema of the path where `stands` says so.
    pub(super) fn place(&self, written: &str, stands: impl Fn(&Name) -> bool) -> Name {
        if let Some((schema, name)) = written.split_once('.') {
            return Name::new(schema, name);
        }
        let home = self.home(written, stands).map_or("public", String::as_str);
        Name::new(home, written)
    }

    /// The first schema of the path where `stands` says that `name` does, else the first.
    pub(super) fn home(&self, name: &str, stands: impl Fn(&Name) -> bool) -> Option<&String> {
        let mut path = self.path.iter();
        let found = path.find(|schema| stands(&Name::new(schema, name)));
        found.or(self.path.first())
    }

    /// Where an entity's table stands, or is to.
    pub(super) fn table_of(&self, written: &str) -> Name {
        self.place(written, |name| self.taken.contains(name))
    }

    /// Where a field's type of labels stands, or is to.
    pub(super) fn type_of(&self, written: &str) -> Name {
        self.place(written, |name| self.of_type(name).is_some())
    }
}

/// One exchange, so one transaction, which what it sets does not outlive.
///
/// Each function and operator is found on the server's own path (CVE-2018-1058); each name is then
/// printed on the app's, which the `CASE` sets before anything prints one. The tables it says whole are
/// those `{asked}` is true of, `c` being one: the rest is read of them all, for little.
pub(super) const STANDING: &str = r#"
SELECT pg_catalog.set_config('nestrs.path', pg_catalog.current_setting('search_path'), true);
SET LOCAL search_path = pg_catalog;
WITH ours AS (
    SELECT oid, nspname FROM pg_namespace
    WHERE nspname NOT LIKE 'pg\_%' AND nspname <> 'information_schema'
), tables AS (
    SELECT c.oid, c.relname, n.nspname
    FROM pg_class c JOIN ours n ON n.oid = c.relnamespace
    WHERE c.relkind IN ('r', 'p') AND NOT c.relispartition AND c.relname NOT LIKE 'nestrs\_%'
        AND c.relname <> 'seaql_migrations'
        AND NOT EXISTS (
            SELECT FROM pg_depend
            WHERE classid = 'pg_class'::regclass AND objid = c.oid AND deptype = 'e')
)
SELECT CASE WHEN set_config('search_path', current_setting('nestrs.path'), true) IS NOT NULL
THEN json_build_object(
    'path', current_schemas(false),
    'schemas', ARRAY(SELECT nspname FROM ours),
    'words', ARRAY(SELECT word FROM pg_get_keywords() WHERE catcode <> 'U'),
    'taken', ARRAY(
        SELECT json_build_object('schema', n.nspname, 'name', c.relname)
        FROM pg_class c JOIN ours n ON n.oid = c.relnamespace),
    'tables', ARRAY(
        SELECT json_build_object(
            'name', json_build_object('schema', c.nspname, 'name', c.relname),
            'filled', pg_relation_size(c.oid) > 0 OR EXISTS (
                SELECT FROM pg_partition_tree(c.oid) p WHERE pg_relation_size(p.relid) > 0),
            'columns', ARRAY(
                SELECT json_build_object(
                    'name', a.attname,
                    'sql', format_type(a.atttypid, a.atttypmod)
                        || CASE WHEN a.attcollation <> t.typcollation
                            THEN ' COLLATE ' || a.attcollation::regcollation::text ELSE '' END,
                    'domain', t.typtype = 'd',
                    'checked', EXISTS (
                        SELECT FROM pg_depend x JOIN pg_index i ON i.indexrelid = x.objid
                        WHERE x.classid = 'pg_class'::regclass
                            AND x.refclassid = 'pg_class'::regclass AND x.refobjid = c.oid
                            AND x.refobjsubid = a.attnum
                            AND (i.indpred IS NOT NULL OR i.indexprs IS NOT NULL))
                        OR EXISTS (
                            SELECT FROM pg_constraint
                            WHERE conrelid = c.oid AND contype = 'c' AND conenforced
                                AND convalidated AND a.attnum = ANY (conkey)),
                    'domain_checked', EXISTS (
                        WITH RECURSIVE of (id) AS (
                            SELECT a.atttypid
                            UNION ALL
                            SELECT typbasetype FROM pg_type JOIN of ON oid = id
                            WHERE typtype = 'd')
                        SELECT FROM pg_constraint JOIN of ON contypid = id),
                    'stored', a.attgenerated <> 'v',
                    'default', CASE WHEN a.attgenerated = '' THEN pg_get_expr(d.adbin, c.oid) END,
                    'filled', a.attidentity <> '' OR a.attgenerated <> ''
                        OR coalesce(pg_get_expr(d.adbin, c.oid), t.typdefault, 'NULL::')
                            NOT LIKE 'NULL::%',
                    'identity', a.attidentity <> '',
                    'unchecked', (
                        SELECT conname FROM pg_constraint
                        WHERE conrelid = c.oid AND contype = 'n' AND NOT convalidated
                            AND conkey[1] = a.attnum),
                    'computed', CASE WHEN a.attgenerated <> '' THEN pg_get_expr(d.adbin, c.oid) END,
                    'sequence', (
                        SELECT ARRAY[s.seqrelid::regclass::text, format_type(s.seqtypid, NULL)]
                        FROM pg_depend x JOIN pg_sequence s ON s.seqrelid = x.objid
                        WHERE x.classid = 'pg_class'::regclass
                            AND x.refclassid = 'pg_class'::regclass AND x.refobjid = c.oid
                            AND x.refobjsubid = a.attnum AND x.deptype = 'a'
                        LIMIT 1),
                    'leaves_with', ARRAY(
                        SELECT DISTINCT pg_describe_object(x.classid, x.objid, 0) COLLATE "C"
                        FROM pg_depend x
                        WHERE x.refclassid = 'pg_class'::regclass AND x.refobjid = c.oid
                            AND x.refobjsubid = a.attnum AND x.deptype = 'a'
                            AND (x.classid = 'pg_constraint'::regclass AND x.objid IN (
                                    SELECT oid FROM pg_constraint
                                    WHERE conrelid = c.oid AND contype <> 'n')
                                OR x.classid = 'pg_class'::regclass AND x.objid IN (
                                    SELECT indexrelid FROM pg_index WHERE indrelid = c.oid))
                        ORDER BY 1))
                FROM pg_attribute a
                JOIN pg_type t ON t.oid = a.atttypid
                LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
                WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                ORDER BY a.attnum),
            'indexes', ARRAY(
                SELECT json_build_object(
                    'name', r.relname,
                    'columns', ARRAY(
                        SELECT coalesce(a.attname, '')
                        FROM unnest(i.indkey[:i.indnkeyatts - 1]) WITH ORDINALITY k (num, place)
                        LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = k.num
                        ORDER BY k.place),
                    'unique', i.indisunique,
                    'primary', i.indisprimary,
                    'live', l.live,
                    'method', m.amname,
                    'nulls_not_distinct', i.indnullsnotdistinct,
                    'ordered_otherwise', o.otherwise,
                    'plain', i.indisvalid AND m.amname = 'btree' AND i.indexprs IS NULL
                        AND (i.indpred IS NULL OR l.live) AND i.indnkeyatts = i.indnatts
                        AND NOT i.indnullsnotdistinct AND r.reloptions IS NULL
                        AND r.reltablespace = 0 AND NOT o.otherwise
                        AND NOT EXISTS (SELECT FROM unnest(i.indoption) o (way) WHERE way <> 0)
                        AND NOT EXISTS (
                            SELECT FROM pg_constraint
                            WHERE conrelid = c.oid AND conindid = i.indexrelid
                                AND contype IN ('p', 'u')
                                AND condeferrable),
                    'definition', pg_get_indexdef(i.indexrelid, 0, true),
                    'constraint', (
                        SELECT pg_get_constraintdef(oid, true) FROM pg_constraint
                        WHERE conrelid = c.oid AND conindid = i.indexrelid
                            AND contype IN ('p', 'u', 'x')))
                FROM pg_index i
                JOIN pg_class r ON r.oid = i.indexrelid
                JOIN pg_am m ON m.oid = r.relam
                CROSS JOIN LATERAL (
                    SELECT i.indpred IS NOT NULL AND EXISTS (
                        SELECT FROM pg_attribute a
                        WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                            AND pg_get_expr(i.indpred, c.oid)
                                = '(' || quote_ident(a.attname) || ' IS NULL)')) l (live)
                CROSS JOIN LATERAL (
                    SELECT EXISTS (
                        SELECT FROM unnest(i.indclass) o (id) JOIN pg_opclass p ON p.oid = o.id
                        WHERE NOT p.opcdefault)
                    OR EXISTS (
                        SELECT FROM unnest(i.indkey, i.indcollation) o (num, rule)
                        JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = o.num
                        WHERE a.attcollation <> o.rule)) o (otherwise)
                WHERE i.indrelid = c.oid
                ORDER BY r.relname),
            'foreign_keys', ARRAY(
                SELECT json_build_object(
                    'name', k.conname,
                    'columns', ARRAY(
                        SELECT a.attname FROM unnest(k.conkey) WITH ORDINALITY o (num, place)
                        JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = o.num
                        ORDER BY o.place),
                    'to', (
                        SELECT json_build_object('schema', n.nspname, 'name', r.relname)
                        FROM pg_class r JOIN pg_namespace n ON n.oid = r.relnamespace
                        WHERE r.oid = k.confrelid),
                    'targets', ARRAY(
                        SELECT a.attname FROM unnest(k.confkey) WITH ORDINALITY o (num, place)
                        JOIN pg_attribute a ON a.attrelid = k.confrelid AND a.attnum = o.num
                        ORDER BY o.place),
                    'index', (SELECT relname FROM pg_class WHERE oid = k.conindid),
                    'definition', pg_get_constraintdef(k.oid, true))
                FROM pg_constraint k
                WHERE k.conrelid = c.oid AND k.contype = 'f' AND k.conenforced
                ORDER BY k.conname),
            'triggers', ARRAY(
                SELECT tgname FROM pg_trigger
                WHERE tgrelid = c.oid AND tgtype & 7 = 7 AND tgenabled IN ('O', 'A')
                ORDER BY tgname),
            'constraints', ARRAY(SELECT conname FROM pg_constraint WHERE conrelid = c.oid))
        FROM tables c WHERE {asked}
        ORDER BY c.nspname, c.relname),
    'types', ARRAY(
        SELECT json_build_object(
            'name', json_build_object('schema', n.nspname, 'name', e.typname),
            'labels', ARRAY(
                SELECT enumlabel FROM pg_enum WHERE enumtypid = e.oid ORDER BY enumsortorder),
            'stored_in', ARRAY(
                SELECT json_build_object(
                    'table', json_build_object('schema', c.nspname, 'name', c.relname),
                    'column', a.attname,
                    'list', a.atttypid <> e.oid,
                    'default', CASE WHEN a.attgenerated = '' THEN pg_get_expr(d.adbin, c.oid) END)
                FROM tables c
                JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
                LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
                WHERE a.atttypid IN (e.oid, e.typarray)
                ORDER BY c.nspname, c.relname, a.attnum))
        FROM pg_type e JOIN ours n ON n.oid = e.typnamespace
        WHERE e.typtype = 'e' AND NOT EXISTS (
            SELECT FROM pg_depend
            WHERE classid = 'pg_type'::regclass AND objid = e.oid AND deptype = 'e')
        ORDER BY n.nspname, e.typname),
    'functions', ARRAY(
        SELECT json_build_object('name', p.oid::regprocedure::text, 'source', p.prosrc)
        FROM pg_proc p
        JOIN ours n ON n.oid = p.pronamespace
        JOIN pg_language l ON l.oid = p.prolang
        WHERE l.lanname NOT IN ('c', 'internal') AND NOT EXISTS (
            SELECT FROM pg_depend
            WHERE classid = 'pg_proc'::regclass AND objid = p.oid AND deptype = 'e')
        ORDER BY n.nspname, p.proname, p.oid)
) END::text"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_function_holds_a_name_written_whole_in_any_case() {
        let holds = |source: &str, word| {
            let (name, source) = (String::new(), source.to_owned());
            StandingFunction { name, source }.holds(word)
        };
        assert!(holds("NEW.Title := lower(NEW.Title);", "title"));
        assert!(holds("SELECT \"Title\"", "Title"));
        assert!(holds("subtitle, title", "title"));
        assert!(!holds("NEW.subtitle, NEW.title_fr", "title"));
        assert!(!holds("NEW.body", ""));
    }
}
