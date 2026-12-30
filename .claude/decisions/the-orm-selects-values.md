# The ORM's selects answer the values they choose

2026-12-30. A select says how many rows it finds and whether there is one, answers chosen columns or
computed values in place of its rows, adds them up, and answers them group by group:
`.select((Post::id, Post::title))`, `.aggregate(Order::total.sum())`, `.group_by(Order::city)`.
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
  refused before anything is sent.
- The keys an order of groups leaves unnamed close it, so two reads answer one order.
- A row left out fails no group, whether a rule, a soft delete or the select's own filter leaves it
  out. A key, an aggregate, a `having` or an order that a row can fail is computed over the rows
  already found, in a subselect that `OFFSET 0` keeps apart.

**Refused:**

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
- No select stands inside a condition. `has` says most of it. Closing it takes a condition over a
  `Selectable`.
- A relation answers rows and no value: neither the count of each row's own nor its parent's name
  alone, to choose or to order by. A group by the key, `with(Post::author)` or a view stands in.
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

**What holds it.** `nest-rs-database/tests/integration/asked_columns.rs`, word by word;
`nest-rs-orm/tests/e2e/`: `repo_scope.rs`, whose table of paths counts, adds up and groups,
`repo_aggregate.rs` and `repo_group_by.rs`, which leave a row that fails out of reach. A random tester
held a million calls to a model of them on schemas drawn at random, and found no difference left.
