# postgresql

The dev container's database server; not a dependency of any crate.

## A row joined beneath an absent one is answered

- **Seen** — 18.6: where a chain of `LEFT JOIN`s holds the column its next join goes by to a
  constant, the planner reads the last table by that constant and drops the join's own condition,
  even where the row between is absent. The statement of the ticket answers it. Twelve thousand
  random trees of joins, each under six settings of the planner, were answered wrongly 205 times;
  19.0 answered eight thousand of the same without a fault.
- **Effect** — none on a nestrs user. Joined without our condition, a select reading a relation of
  a relation, whose filter or rule holds the next key to a value (`org_id = $1`), fails: a row is
  there beneath one that is not.
- **Our side** — `Join::write` in `crates/nest-rs-database/src/table.rs`: a join beneath a joined
  row asks that this row be there, by its key. The same trees written so were all answered right,
  and it costs nothing measurable.
- **Canary** — none: the test holding our side,
  `what_is_joined_beneath_a_row_left_out_is_left_out_with_it`
  (`crates/nest-rs-orm/tests/e2e/repo_select.rs`), passes on a server without the fault.
- **Upstream** — fixed in 18.7 of 2026-11-12, "Fix incorrect dropping of outer join clauses after
  re-associating outer joins" (<https://postgr.es/c/27a53c857>), so the ticket below is not to be
  filed. 193,000 runs of random joins without our condition, 412 of which 18.6 answers wrongly, are
  all answered right by 18.7.
- **When fixed** — once the oldest server supported is 18.7, the condition leaves
  `Join::write`. An hour.
- **Ticket** —

  > **Wrong result: a chain of LEFT JOINs drops a join clause when a filter fixes its column**
  >
  > On 18.6, with default settings:
  >
  > ```sql
  > CREATE TEMP TABLE b (id bigint PRIMARY KEY, r bigint);
  > INSERT INTO b VALUES (2,5),(6,2),(8,6);
  > ANALYZE b;
  > -- Statistics gathered when the table held one row; it only picks the plan.
  > UPDATE pg_class SET reltuples = 1 WHERE oid = 'b'::regclass;
  > SELECT t1.id, t3.id AS t3, t4.id AS t4, t5.id AS t5 FROM b t1
  >   LEFT JOIN b t3 ON t3.id = t1.r
  >   LEFT JOIN b t4 ON t4.id = t3.r AND t4.r = 2
  >   LEFT JOIN b t5 ON t5.id = t4.r;
  > ```
  >
  > Rows 6 and 8 answer `t4` null and `t5 = 2`; `t5` should be null wherever `t4` is. The plan
  > scans `t5` with `Filter: (id = 2)`, derived from `t4.r = 2`, and joins it above the join that
  > nulls `t4`, with no join clause left. 19.0 answers it right: could the fix be back-patched?
