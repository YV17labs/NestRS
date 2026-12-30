//! [`IDENTITIES`] — what moves each column the database counts past the keys a seeder gave.

use nest_rs_database::__private::Statement;

/// Set each sequence that counts a column up to the highest key its table holds, where that is past
/// what it counted: never back. Left alone: a temporary table, a sequence that counts down, a column
/// no unique index begins with, and what the role may not read or set.
///
/// It starts from `pg_sequence`: over `pg_class`, the planner may ask the privilege of a table by
/// `has_sequence_privilege`, which the server refuses.
pub(super) const IDENTITIES: Statement = Statement::write(
    "DO",
    None,
    r#"DO $next$
DECLARE
    one pg_catalog.record;
BEGIN
    FOR one IN
        SELECT s.seqrelid AS sequence, s.seqstart AS start, n.nspname AS its_schema, t.relname AS its_table, a.attname AS its_column
        FROM pg_catalog.pg_sequence AS s
        JOIN pg_catalog.pg_depend AS d ON d.objid OPERATOR(pg_catalog.=) s.seqrelid
            AND d.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
            AND d.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
            AND d.deptype OPERATOR(pg_catalog.=) ANY ('{a,i}'::pg_catalog."char"[])
        JOIN pg_catalog.pg_class AS t ON t.oid OPERATOR(pg_catalog.=) d.refobjid
            AND t.relpersistence OPERATOR(pg_catalog.<>) 't'
        JOIN pg_catalog.pg_namespace AS n ON n.oid OPERATOR(pg_catalog.=) t.relnamespace
        JOIN pg_catalog.pg_attribute AS a ON a.attrelid OPERATOR(pg_catalog.=) t.oid
            AND a.attnum OPERATOR(pg_catalog.=) d.refobjsubid
            AND a.atttypid OPERATOR(pg_catalog.=) ANY (ARRAY['pg_catalog.int2'::pg_catalog.regtype,
                'pg_catalog.int4'::pg_catalog.regtype, 'pg_catalog.int8'::pg_catalog.regtype]::pg_catalog.oid[])
        WHERE s.seqincrement OPERATOR(pg_catalog.>) 0
          AND EXISTS (SELECT FROM pg_catalog.pg_index AS i WHERE i.indrelid OPERATOR(pg_catalog.=) t.oid
              AND i.indisunique AND i.indkey[0] OPERATOR(pg_catalog.=) a.attnum)
          AND pg_catalog.has_table_privilege(t.oid, 'SELECT')
          AND pg_catalog.has_sequence_privilege(s.seqrelid, 'UPDATE')
    LOOP
        EXECUTE pg_catalog.format('SELECT pg_catalog.setval($1, held.most)
            FROM (SELECT pg_catalog.max(t1.%I)::pg_catalog.int8 AS most FROM %I.%I AS t1) AS held
            WHERE CASE WHEN pg_catalog.pg_sequence_last_value($1) IS NULL THEN held.most OPERATOR(pg_catalog.>=) $2
                ELSE held.most OPERATOR(pg_catalog.>) pg_catalog.pg_sequence_last_value($1) END',
            one.its_column, one.its_schema, one.its_table)
        USING one.sequence::pg_catalog.regclass, one.start;
    END LOOP;
END $next$"#,
);
