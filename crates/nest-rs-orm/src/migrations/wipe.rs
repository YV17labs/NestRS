//! What `fresh` empties: every object of every schema of the app's, whatever its kind.
//! Extensions stay, and so does a schema holding one.

use super::migration::Part;

/// `pg_identify_object` gives an object of any kind the words `DROP` takes, so none is
/// forgotten. Its functions and operators are the server's own (`record.rs`).
pub(crate) const WIPE: Part = Part {
    sql: r"DO $wipe$
DECLARE
    one record;
BEGIN
    FOR one IN
        SELECT n.nspname FROM pg_namespace n
        WHERE n.nspname::text NOT LIKE 'pg\_%' AND n.nspname NOT IN ('information_schema', 'public')
          AND n.nspname IS DISTINCT FROM current_schema()
          AND NOT EXISTS (SELECT FROM pg_extension e WHERE e.extnamespace = n.oid)
          AND NOT EXISTS (SELECT FROM pg_depend d
                          WHERE d.classid = 'pg_namespace'::regclass::oid AND d.objid = n.oid AND d.deptype = 'e')
    LOOP
        EXECUTE pg_catalog.format('DROP SCHEMA %I CASCADE', one.nspname);
    END LOOP;
    FOR one IN
        SELECT o.type, o.identity
        FROM pg_namespace n
        JOIN pg_depend d ON d.refclassid = 'pg_namespace'::regclass::oid AND d.refobjid = n.oid AND d.deptype = 'n'
        CROSS JOIN LATERAL pg_identify_object(d.classid, d.objid, 0) o
        WHERE n.nspname::text NOT LIKE 'pg\_%' AND n.nspname <> 'information_schema'
          AND d.classid <> 'pg_extension'::regclass::oid
          -- An extension's own, or part of another object, as an identity column's sequence.
          AND NOT EXISTS (SELECT FROM pg_depend e
                          WHERE e.classid = d.classid AND e.objid = d.objid AND e.deptype IN ('e', 'i')
                            AND (e.refclassid, e.refobjid) <> (d.classid, d.objid))
    LOOP
        -- It left with one dropped before it.
        CONTINUE WHEN one.identity IS NULL OR one.identity = '';
        EXECUTE pg_catalog.format('DROP %s IF EXISTS %s CASCADE',
            CASE one.type WHEN 'statistics object' THEN 'statistics' WHEN 'composite type' THEN 'type' ELSE one.type END,
            one.identity);
    END LOOP;
END $wipe$",
    line: 1,
    statements: &[],
};
