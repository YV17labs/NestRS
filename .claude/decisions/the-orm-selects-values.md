# The ORM's selects answer the values they choose

2026-12-30. A select says how many rows it finds and whether there is one, answers chosen columns or
computed values in place of its rows, adds them up, and answers them group by group:
`.select((Post::id, Post::title))`, `.aggregate(Order::total.sum())`, `.group_by(Order::city)`. It
stands in a condition of another one, as a value in it, and beside another one as a side of a union.
Security decided what follows, then correctness. No app is handed any of it yet.

It stands on `the-orm-loads-its-relations.md`, whose tuples it lengthens, and on
`the-orm-holds-every-row-to-its-caller.md`, whose *What a statement asks is read* says which columns
may be asked. The rustdoc of `RepoSelect`, `RepoGroupBy` and `Rows` says how each is written.

**What it guarantees** (`nest-rs-database/src/`: `criteria.rs`, `selectable.rs`, `rows.rs`,
`table.rs`; `nest-rs-orm/src/`: `repo_rows.rs`, `repo_aggregate.rs`, `repo_group_by.rs`):

- `.count()` is the length of what `.all()` answers and `.exists()` whether it answers a row, the
  bounds counted in. They leave out the order and what stands beside each row, which change neither,
  and ask no grant for them. Where no rule opens the entity they are `0` and `false`, and nothing is
  sent.
- Chosen values are of the same rows, in the same order and the same pages, each value in the type
  its column has. A relation beside them answers as beside a row, and one that is absent is `None`
  though a value computed beside it is not null.
- A value added by `with` is computed over the rows within reach: a window counts no hidden row.
- A value asked of a relation, `Customer::orders.count()`, `.aggregate(Order::total.sum())` or
  `Order::customer.select(Customer::name)`, is what a select of the related rows answers for each row,
  held to what `with` holds them to (`the-orm-loads-its-relations.md`, *Whose rows*): a hidden one is
  counted by none, and the one that is missing, deleted or out of reach is `None`, the three alike. It
  goes wherever a value does. A column of the row that `with` joins beside is read off that row.
- A condition is a value too, whether each row meets it, `false` where it is unknown: what `filter` keeps.
  It goes wherever one does, `.set(Post::answered, Post::comments.exists())` among them.
- A computed value of another type than its `as`, or a null one where it says no `Option`, is an
  error that says so.
- An aggregate is of the rows the select asks for, its bounds included:
  `.order_by(Order::id.desc()).limit(3)` adds up three. An `i64` sum past its range is the server's
  refusal, and a `Decimal` past 28 digits an error, never a rounded number.
- Its type says what may be missing. Of a whole select, which may hold no row, a sum, an average, a
  least and a greatest are an `Option`; of a group, which holds one at least, they are what the
  column holds. A count is a number. What is computed of two of them is missing where either is.
- An aggregate that answers no row, or several, as a text that adds nothing up does, is an error:
  none of them is picked.
- A group is of the rows whose keys the database finds equal, a null being one. A column neither
  grouped nor added up is a compile error, and an order of groups by a column that is no key is
  refused before anything is sent. A key goes in the order of a list too, `in_order_of`, whatever it is.
- The keys an order of groups leaves unnamed close it, so two reads answer one order.
- A row left out fails no group, whether a rule, a soft delete or the select's own filter leaves it
  out. A key, an aggregate, a `having` or an order that a row can fail is computed over the rows
  already found, in a subselect that `OFFSET 0` keeps apart.

**Refused:**

- **A join of groups in place of a value asked of each row's own.** Two and a half times slower over all
  of 98,000 customers of a million orders, 294 ms against 120, and faster only where a tenant holds many
  of them, 65 against 98 over 10,000. It adds up every group before a row is left out, and answers a null
  where a count is zero.
- **A value of a relation, or a condition as a value, in a rule**
  (`the-orm-holds-every-row-to-its-caller.md`).
- **A `CASE` around the arguments, in place of the fence.** It is faster under some grants, and holds
  neither a text written by hand nor a `having` with no aggregate, which PostgreSQL 18.6 asks of a
  hidden row; 19 adds up below a join, before the rule. The fence is one rule for them all, and is
  written only where something can fail and something leaves rows out.
- **A fence where nothing is grouped.** An aggregate of a whole select and a value beside a row are
  computed past every condition, on both servers, under each join, in parallel and on partitions.
  A test holds it.
- **An `Option` around every aggregate**, as Diesel and Prisma answer: in a group it would ask for a
  null that cannot be.
- **`0` for the sum of nothing**, as Laravel answers: it reads as rows that add up to nothing. An app
  writes `.unwrap_or_default()`, and says so.
- **A count that leaves the bounds out**, as Laravel's does: `.limit(20).count()` would answer more
  than the select it is written on. A page and its total are two selects cloned from one.
- **A nested tuple for the values beside a relation**, `((A, B), Option<R>)`: `with` lengthens a
  tuple wherever it stands, and one rule is learned once.
- **A relation joined beside a value computed of the row.** A window over the join counted what the
  join found. It is read by its own statement, one more.
- **A `distinct`, a `sum` of the select beside that of a column, and a row mapped into a struct.**
  `group_by`, `aggregate` and the tuple say each, one way.

**Known limits:**

- A row answered whole holds the columns its caller's grants withhold: a service is handed them, and
  the edge masks them.
- A filter or an order by a value of a relation asks for it of every row found, by the index of the
  column it goes by. On a busy server, the first twenty of the million posts of 100,000 authors, by their
  author's name, take 2.9 s alone, and 0.5 with the author beside, whose row they are then read off. The
  rows whose parent meets a condition are found by `has`, which goes by the parent's index: 7 ms, where
  comparing a value of it takes 2.3 s.
- A value of a relation both chosen and put in an order is asked twice of each row answered, 293 ms
  against 113 for 10,000 rows with no `limit`. An order by its place among what is chosen closes it.
- The number of groups of several keys, and a total beside a page of groups, take a view.
- A tuple holds eight values at most, and no struct stands in its place. A `#[column_group]` is chosen
  member by member.
- A window in a `filter`, and a column that is no key named by hand in a text of a group, are the
  server's refusals: telling them before takes a parser of SQL.
- A text is taken for what the call asks of it. One given to `select` that adds rows up, or answers
  several of each, answers another number of rows than `.count()` says; one given to `aggregate`
  that is of a row passes where the select finds one row alone. Telling them before takes a parser
  of SQL.
- A sum of part of a group is a text, `sum({Order::total}) FILTER (WHERE …)`.
- An `expression!` in an order of groups says its type first, `let by: Expression<Rows<Order>, i64>`:
  it may be of a row, for a computed key, or of the group.
- An average nearer to zero than 1e-12 comes with more places than a `Decimal` holds, and is an
  error: round it in an `expression!`.
- PostgreSQL behind PgBouncer was not run.

**What it costs.** PostgreSQL 18.6 over TLS on the dev container, in release, prepared, medians, over a
table of 2 million rows, each statement beside the same one written by hand:

| Read, by the rows of its tenant | Ours | By hand |
|---|---|---|
| 50 whole rows of eight columns | 39.6 us | 39.2 |
| three columns of 50 | 31.9 us | 28.4 |
| how many, of 100,000 | 2.96 ms | 3.14 |
| a count and a sum, of 100,000 | 5.75 ms | 5.72 |
| a sum by one of 50 keys, of 100,000 | 9.67 ms | 10.1 |
| the same, where a row may fail it, of 100 | 48.4 us | 50.2 |
| the same, of 100,000 | 9.95 ms | 9.53 |
| the same, of 900,000 | 110 to 165 ms | 51 to 63 |

The last is the fence: past it the server adds up on one core, where it would share the work among
several. A plain `scoped(Read)` is built in 0.4 us, as before. A filter and an order under it are
asked for in 0.13 us more, and an update that filters its rows takes the `Read` grants of its caller
in 0.5 us. Fifty entities that each choose eight columns, add eight up or answer a group compile in the
time of fifty that read their rows.

## A select inside another statement

`Comment::post_id.is_in(drafts.select(Post::id))` looks in what a select answers, and
`Order::total.eq(orders.aggregate(Order::total.max()))` compares with the one value its rows add up to.

**What it guarantees** (`nest-rs-database/src/`: `subquery.rs`, `comparison.rs`, `table.rs`):

- `is_in` and `not_in` of a select answer of each row what they do of the list of values it answers, its
  nulls left out, under any `!`, `&` and `|`, and in lower case where either side says `ignore_case()`.
  SQL's own `NOT IN` keeps no row once one of the values is null, and says nothing of it.
- A column alone is trusted never to be null, since the boot holds it to its table. An `expression!` is
  not, whatever its `as` says: under a rule that opens, `not_in` would keep the row a list leaves out.
- The select is asked with all it says, its order where a bound follows it alone. A filter of it may be
  `None` in a read: what it answers is then every row it reaches. A write of many refuses to find its rows
  by one, or by a relation, that a `None` left a filter out of: it would write more rows than was meant,
  or none, and which of the two is not told past a count or a `having`. `Condition::always()`
  in place of the `None` says every one.
- `.aggregate(one)`, `.count()` and `.exists()` stand wherever a value does, in a comparison, a slot, a
  `having` and a `.set`. Missing where awaiting one answers `None`, and computed once however many rows
  the statement meets.
- One written where the statement locks or writes is asked of the row as it stands once it was waited
  for, as a relation is (`the-orm-walks-and-locks.md`).

A column that is never null is looked for by `EXISTS`, and one that may be by `= ANY`, past the nulls:
the server joins each. `not_in` of the second takes two `NOT EXISTS`, because PostgreSQL asks a
`NOT (x = ANY (SELECT …))` row by row past what it hashes (`.claude/upstream/postgresql.md`). In a `having`
it is that `NOT` all the same: inside an `EXISTS`, what a group adds up to is an aggregate of the select.

**Refused:**

- **`.select(one)` where one value stands.** The server fails at the second row, once there is one.
- **An inner select that takes the word of the one around.** An opening is one line, seen where it
  stands.
- **A select of several columns, or one that reads the row around it.** A relation says both.

**Known limits, and what closes each:**

- A union in a condition: `x.is_in(a) | x.is_in(b)`. A select in `overlaps` or `contains`, and one value
  on the left of a comparison, go in a slot, `expression!("{largest}" as i64).gt(100)`.
- `is_in` of a column that may be null, under a `|` or beside what can fail, reads every value a row
  past what the server hashes. Closing it takes the form a lock is given.
- A write, or a lock, asks of more values than the server hashes row by row, by the index of the column
  looked for: index it, as a foreign key is. A select inside a select multiplies the rows: three deep, on
  a text no index finds, a lock over 60 rows took 6.6 s.
- An `insert_many` that sets a value of a select sends each row alone, as for any expression. Await the
  value first.
- A text that adds nothing up, given to `aggregate` as one value, fails at the second row where awaiting
  it is refused in our words.

## Two selects as one

**What it guarantees** (`union_row.rs`, `table.rs`; `nest-rs-orm/src/repo_union.rs`):

- `union_all` answers each row of both, `union` each once, two nulls being alike, and more are read
  from left to right, as SQL reads them. A side is the rows of one entity, whole, or values, or groups.
- Each side keeps its filters, its order, its bounds and its caller. `limit`, `offset` and `count()` are
  of them all.
- An order goes by a value the first side answers, or by what is computed of them. The key of a whole
  row, or each other value, closes it, so that pages lose no row and repeat none.
- The texts among the values of a union sort as the database does, whatever the collation of the column
  each comes from: a side that sorted by its own gave a page other rows than the next. The rows of one
  entity, whole, sort as their column does.
- A page of `union_all` asks each side for its first `limit + offset` rows alone, but for a side that is
  bounded already or answers what can fail.

**Refused:**

- **A `filter` after a union.** It stands on a side, one place.
- **A relation beside the rows of one.** `Repo::<Post>::load(rows, Post::author)` says it after.
- **`INTERSECT` and `EXCEPT`.** `is_in` and `not_in` on a key say them.

**Known limits, and what closes each:**

- A side whose value may be null where the other's may not says so, `expression!("{Video::name}" as
  Option<String>)`.
- A page whose order is computed, or of a side that answers what can fail, reads each side whole. A bound
  on each side closes it by hand.
- A page ordered by a text of another collation than the database's sorts the side it comes from: 144 ms
  over two tables of a million rows, against 0.1 ms by the index of one that has the database's. An index
  on the column `COLLATE "default"` closes it.
- A filter that takes up a page by the last text read compares by the column's own collation, and loses
  rows where that is not the database's. `expression!("{Song::title} COLLATE \"default\"" as String).gt(last)`
  compares as the union sorts.
- Two texts of two collations, compared, are the server's refusal.
- A union is no side of another, and has no `first`, `exists` or `aggregate`: `.limit(1).all()` and
  `.count()` say the first two.

**What holds it.** `nest-rs-database/tests/integration/asked_columns.rs`, word by word;
`nest-rs-orm/tests/e2e/`: `repo_scope.rs`, whose table of paths counts, adds up and groups,
`relation.rs`, which holds each value of a relation to a select of the rows it reaches,
`repo_aggregate.rs` and `repo_group_by.rs`, which leave a row that fails out of reach, `repo_select.rs`,
which holds a select in a condition to the list of its answers, and `repo_union.rs`, which holds a union
to its sides done by hand. A random tester held a million calls to a model of them on schemas drawn at
random, and found no difference left.
