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

## A computed column changes type and expression in two statements

- **Seen** — 18.7 and 19.0: `ALTER COLUMN … TYPE` and `ALTER COLUMN … SET EXPRESSION` of one stored computed
  column, in one `ALTER TABLE`, fail where an index or a check reads the column: `cache lookup failed for
  index`, or `for constraint`. With neither, the statement passes. Each alone passes.
- **Effect** — a drafted migration that changes the size of a computed column writes its table twice.
- **Our side** — `retype` in `crates/nest-rs-orm/src/draft/retype.rs` writes the second in a statement
  of its own.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — the two become clauses of one statement. An hour.
- **Ticket** —

  > **ALTER COLUMN TYPE with SET EXPRESSION: cache lookup failed for index**
  >
  > On 18.7 and 19.0:
  >
  > ```sql
  > CREATE TABLE g (a numeric, s numeric(10,2) GENERATED ALWAYS AS (a) STORED);
  > CREATE INDEX ON g (s);
  > ALTER TABLE g ALTER s TYPE numeric(12,4), ALTER s SET EXPRESSION AS (a);
  > -- ERROR:  cache lookup failed for index 74855776
  > ```
  >
  > With `CHECK (s > 0)` in place of the index, the error is `cache lookup failed for constraint`.
  > Without either, the statement passes and computes the rows again. Both subcommands appear to
  > remember, then drop, the same dependent object.

## A lossy page of a partial index asks its expression of the rows the index leaves out

- **Seen** — 18.7 and 19.0: a bitmap that names a page and not its rows, every one of a BRIN index and
  any past `work_mem`, has the condition of the index asked again of each row there. The condition on
  its expression is asked before the one saying which rows the index is of. The statement of the ticket
  fails on a row that `WHERE` leaves out.
- **Effect** — none on a nestrs user. Written plainly, `Repo::<Post>::unscoped().filter(…)` over a
  computation a deleted row fails would fail, with an index of the live rows on it, and tell of that row.
- **Our side** — `shielded` in `crates/nest-rs-database/src/table.rs` asks what a row can fail behind a
  `CASE` that says the row is live. No index on the computation then finds the rows.
- **Canary** — none: the test holding our side, `a_deleted_row_fails_nothing_asked_of_the_live_ones`
  (`crates/nest-rs-orm/tests/e2e/repo_scope.rs`), passes on a server without the fault.
- **Upstream** — not filed.
- **When fixed** — once the oldest server supported has it, the `CASE` leaves a statement no grant
  narrows, which finds its rows by the index again. An hour.
- **Ticket** —

  > **Lossy bitmap recheck of a partial index evaluates the index expression before its predicate**
  >
  > On 18.7 and 19.0:
  >
  > ```sql
  > CREATE TABLE t (id int, w int, gone timestamptz);
  > INSERT INTO t VALUES (1, 5, NULL), (2, 0, now());
  > CREATE INDEX ON t USING brin ((100 / w)) WHERE gone IS NULL;
  > SET enable_seqscan = off;
  > SELECT id FROM t WHERE gone IS NULL AND 100 / w > 3;
  > -- ERROR:  division by zero
  > ```
  >
  > The plan is a Bitmap Heap Scan with `Recheck Cond: (((100 / w) > 3) AND (gone IS NULL))`. The index
  > never evaluated `100 / w` for row 2, which its predicate excludes, but the recheck does, as it does
  > for a btree index once the bitmap is lossy. A sequential scan answers row 1. Rechecking the
  > predicate first would avoid it.

## What is none of a select is asked row by row past what the server hashes

- **Seen** — 18.7 and 19.0: `NOT (x = ANY (SELECT …))` is hashed while the values fit in `work_mem` times
  `hash_mem_multiplier`, and past it the select is read again for each row. 19.0 joins it where neither
  side may be null.
- **Effect** — none on a nestrs user. Written plainly, `not_in` of a select on a column that may be null
  does not end over a million values.
- **Our side** — `outside` in `crates/nest-rs-database/src/table.rs` asks it by two `NOT EXISTS`, each of
  which the server joins.
- **Canary** — none: it changes a plan, and no answer.
- **Upstream** — not filed: a plan, which 19.0 already improves.
- **When fixed** — once the oldest server supported joins it where a side may be null, `outside` goes and
  a `!` writes itself. An hour.
