//! [`IDENTITIES`] — what moves each column the database counts past the keys a seeder gave.

use nest_rs_database::__private::Statement;

/// Count each sequence of a table this transaction inserted into past the highest key that table
/// holds, by `nextval`, which takes no number back from another session. Past a gap of a hundred
/// thousand it is by `setval`, which does where others count as many between its read and its set.
/// A role that may not set one counts as far as a million, and past it the statement ends by
/// refusing under [`FAR_BEHIND`], the table named: no counter comes back as it is undone.
///
/// What it leaves alone, `Seeder` says. A key is out of a sequence's reach where the last step under
/// its maximum may not pass it.
///
/// It starts from `pg_sequence`: over `pg_class`, the planner may ask the privilege of a table by
/// `has_sequence_privilege`, which the server refuses. It climbs from a partition to its parents,
/// since asking the tree of a parent locks it. `classid` is asked because two catalogs may give one
/// number.
pub(super) const IDENTITIES: Statement = Statement::write(
    "DO",
    None,
    r#"DO $next$
DECLARE
    one pg_catalog.record;
    goal pg_catalog.int8;
    gap pg_catalog.numeric;
    behind pg_catalog.text;
BEGIN
    FOR one IN
        WITH written (id) AS (
            SELECT c.oid FROM pg_catalog.pg_class AS c
            WHERE pg_catalog.pg_stat_get_xact_tuples_inserted(c.oid) OPERATOR(pg_catalog.>) 0
        ), holding (id) AS (
            SELECT w.id FROM written AS w
            UNION SELECT p.id FROM written AS w
                CROSS JOIN LATERAL pg_catalog.pg_partition_ancestors(w.id::pg_catalog.regclass) AS p (id)
        )
        SELECT s.seqrelid AS sequence, s.seqincrement AS step,
            s.seqmax OPERATOR(pg_catalog.-) s.seqincrement OPERATOR(pg_catalog.+) 1 AS most,
            pg_catalog.has_sequence_privilege(s.seqrelid, 'UPDATE') AS settable,
            n.nspname AS its_schema, q.relname AS its_sequence, t.relname AS its_table, a.attname AS its_column
        FROM pg_catalog.pg_sequence AS s
        JOIN pg_catalog.pg_class AS q ON q.oid OPERATOR(pg_catalog.=) s.seqrelid
        JOIN pg_catalog.pg_depend AS d ON d.objid OPERATOR(pg_catalog.=) s.seqrelid
            AND d.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_class'::pg_catalog.regclass
        JOIN holding AS h ON h.id OPERATOR(pg_catalog.=) d.refobjid
        JOIN pg_catalog.pg_class AS t ON t.oid OPERATOR(pg_catalog.=) h.id
        JOIN pg_catalog.pg_namespace AS n ON n.oid OPERATOR(pg_catalog.=) t.relnamespace
        JOIN pg_catalog.pg_attribute AS a ON a.attrelid OPERATOR(pg_catalog.=) t.oid
            AND a.attnum OPERATOR(pg_catalog.=) d.refobjsubid
            AND a.atttypid OPERATOR(pg_catalog.=) ANY (ARRAY['pg_catalog.int2'::pg_catalog.regtype,
                'pg_catalog.int4'::pg_catalog.regtype, 'pg_catalog.int8'::pg_catalog.regtype]::pg_catalog.oid[])
        WHERE s.seqincrement OPERATOR(pg_catalog.>) 0 AND NOT s.seqcycle
          AND EXISTS (SELECT FROM pg_catalog.pg_index AS i WHERE i.indrelid OPERATOR(pg_catalog.=) t.oid
              AND i.indisunique AND i.indkey[0] OPERATOR(pg_catalog.=) a.attnum)
          AND pg_catalog.has_schema_privilege(n.oid, 'USAGE')
          AND pg_catalog.has_table_privilege(t.oid, 'SELECT')
          AND pg_catalog.has_sequence_privilege(s.seqrelid, 'SELECT')
          AND pg_catalog.has_sequence_privilege(s.seqrelid, 'USAGE, UPDATE')
    LOOP
        EXECUTE pg_catalog.format('SELECT held.most, (held.most::pg_catalog.numeric OPERATOR(pg_catalog.-) counted.last_value) OPERATOR(pg_catalog./) $1
            FROM (SELECT pg_catalog.max(t1.%I)::pg_catalog.int8 AS most FROM %I.%I AS t1) AS held, %I.%I AS counted
            WHERE held.most OPERATOR(pg_catalog.<=) $2 AND CASE WHEN counted.is_called
                THEN held.most OPERATOR(pg_catalog.>) counted.last_value
                ELSE held.most OPERATOR(pg_catalog.>=) counted.last_value END',
            one.its_column, one.its_schema, one.its_table, one.its_schema, one.its_sequence)
        INTO goal, gap USING one.step, one.most;
        IF gap OPERATOR(pg_catalog.>) 1000000 AND NOT one.settable THEN
            behind := pg_catalog.concat_ws(', ', behind, one.its_table);
        ELSIF gap OPERATOR(pg_catalog.>) 100000 AND one.settable THEN
            PERFORM pg_catalog.setval(one.sequence::pg_catalog.regclass, goal);
        ELSIF goal IS NOT NULL THEN
            WHILE pg_catalog.nextval(one.sequence::pg_catalog.regclass) OPERATOR(pg_catalog.<) goal LOOP
            END LOOP;
        END IF;
    END LOOP;
    IF behind IS NOT NULL THEN
        RAISE EXCEPTION USING ERRCODE = 'NSFAR', TABLE = behind;
    END IF;
END $next$"#,
);

/// The code [`IDENTITIES`] refuses under.
pub(super) const FAR_BEHIND: &str = "NSFAR";
