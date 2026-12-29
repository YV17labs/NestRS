//! What `fresh` empties: every object of every schema of the app's, whatever its kind.
//! Extensions stay, and so does a schema holding one.

use super::migration::Part;

/// `pg_identify_object` gives an object of any kind the words `DROP` takes, so none is
/// forgotten. It names what is the server's by its schema (`record.rs`).
pub(crate) const WIPE: Part = Part {
    sql: r"DO $wipe$
DECLARE
    one pg_catalog.record;
BEGIN
    FOR one IN
        SELECT n.nspname FROM pg_catalog.pg_namespace n
        WHERE n.nspname OPERATOR(pg_catalog.!~~) 'pg\_%'
          AND n.nspname OPERATOR(pg_catalog.<>) ALL ('{information_schema,public}')
          AND (n.nspname OPERATOR(pg_catalog.=) pg_catalog.current_schema()) IS NOT TRUE
          AND NOT EXISTS (SELECT FROM pg_catalog.pg_extension e
                          WHERE e.extnamespace OPERATOR(pg_catalog.=) n.oid)
          AND NOT EXISTS (
              SELECT FROM pg_catalog.pg_depend d
              WHERE d.classid OPERATOR(pg_catalog.=) 'pg_catalog.pg_namespace'::pg_catalog.regclass
                AND d.objid OPERATOR(pg_catalog.=) n.oid AND d.deptype OPERATOR(pg_catalog.=) 'e')
    LOOP
        EXECUTE pg_catalog.format('DROP SCHEMA %I CASCADE', one.nspname);
    END LOOP;
    FOR one IN
        SELECT o.type, o.identity
        FROM pg_catalog.pg_namespace n
        JOIN pg_catalog.pg_depend d
          ON d.refclassid OPERATOR(pg_catalog.=) 'pg_catalog.pg_namespace'::pg_catalog.regclass
            AND d.refobjid OPERATOR(pg_catalog.=) n.oid AND d.deptype OPERATOR(pg_catalog.=) 'n'
        CROSS JOIN LATERAL pg_catalog.pg_identify_object(d.classid, d.objid, 0) o
        WHERE n.nspname OPERATOR(pg_catalog.!~~) 'pg\_%'
          AND n.nspname OPERATOR(pg_catalog.<>) 'information_schema'
          AND d.classid OPERATOR(pg_catalog.<>) 'pg_catalog.pg_extension'::pg_catalog.regclass
          -- An extension's own, or part of another object, as an identity column's sequence.
          AND NOT EXISTS (
              SELECT FROM pg_catalog.pg_depend e
              WHERE e.classid OPERATOR(pg_catalog.=) d.classid AND e.objid OPERATOR(pg_catalog.=) d.objid
                AND e.deptype OPERATOR(pg_catalog.=) ANY ('{e,i}')
                AND (e.refclassid OPERATOR(pg_catalog.<>) d.classid
                     OR e.refobjid OPERATOR(pg_catalog.<>) d.objid))
    LOOP
        -- It left with one dropped before it.
        CONTINUE WHEN one.identity IS NULL OR one.identity OPERATOR(pg_catalog.=) '';
        EXECUTE pg_catalog.format('DROP %s IF EXISTS %s CASCADE',
            CASE WHEN one.type OPERATOR(pg_catalog.=) 'statistics object' THEN 'statistics'
                WHEN one.type OPERATOR(pg_catalog.=) 'composite type' THEN 'type' ELSE one.type END,
            one.identity);
    END LOOP;
END $wipe$",
    line: 1,
    statements: &[],
};
