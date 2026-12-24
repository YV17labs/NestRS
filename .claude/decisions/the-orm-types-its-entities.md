# The ORM's entities, conditions and reads are held by types

2026-12-24. The framework's own ORM reads rows: `#[entity]` declares a table by a struct,
`Post::title.eq(…)` is a condition the compiler checks, and `Select` reads the rows.
Nothing public names any of it until `Repo` puts the row filter around it. Security decided
what follows, then correctness. `#[entity]`'s rustdoc holds its words, `condition!`'s what a
text may say.

**What it guarantees** (`nest-rs-database/src/`, `nest-rs-orm-macros/src/`):

- A table is written with the filter of its live rows, in `table.rs` alone, so no select
  reads a deleted row. An entity with a stamp that does not say `soft_delete` does not
  compile.
- A statement is made of texts of the source, and every value is bound. Its type is written
  beside it: sqlx keeps a prepared statement by its text (`.claude/upstream/sqlx.md`), so
  one text must be one statement.
- A condition is one operand, whatever it holds. A text written by hand cannot leave its
  parentheses, open a query, or name a table of the select.
- A row is read strictly, and an error names the entity, the field and the types, never
  the value.
- What the database finds equal, Rust does too: a `String` reads a `text` or a `varchar`.
- A `Secret` is compared for equality alone, and is never a key, since the key closes every
  order. What orders one is written in a literal, where a reviewer sees it.
- An order says where its nulls go. `on_delete` is `restrict` when unsaid, and a key has one
  relation, so a delete does one thing.
- An instant is kept to the microsecond, in the years 0 to 9999. A text of one is RFC 3339
  and nothing else.
- What the server cannot take is never sent. More than 65,535 values, or 1,023 MiB of
  them, closes the connection, so no `COMMIT` keeps a transaction missing that statement. A
  text holding a NUL leaves both as they were: any caller can send one, and closing for it
  would let a scanner empty the pool.

**Where it lives.** The entities and the conditions are in `nest-rs-database`, under
`nest-rs-authz`: a grant will be a condition on an entity. The macros are in
`nest-rs-orm-macros`, unpublished until apps are handed the ORM.

**Refused:**

- **A condition built from a text.** One caller would build it from what a user typed.
- **Comparing with an `Option`.** `= NULL` matches nothing, and nobody means that.
- **An order that guesses.** Postgres puts nulls last one way and first the other; an order
  nobody asked for costs a sort.
- **Reading an `integer` into an `i64`.** The entity would no longer say what the table is.
- **Leaving a value's type to the server.** `array_position` and `unnest` have nothing to
  read it from, and a `citext` would answer rows that Rust finds different.
- **A `#[cfg]` on a field.** A key, an index and a relation name a column by its place,
  counted before any `#[cfg]` is read.
- **`Option<BelongsTo<User>>`.** The key's `Option` says it already.
- **A stored instant brought back to the nearest one in range.** A row read must equal the
  row written.
- **A secret as a key, left out of the closing order.** Two reads could then answer equal
  rows in two orders.
- **One trait per way of giving a value.** That is how `&&str` was taken in three places of
  five. One bound holds it: a comparison takes what a list takes, a slot what a comparison
  takes.

**Known limits:**

- The functions a literal refuses are a list, not a proof: one an app creates may read a
  table. Review holds it.
- No field reads a `citext` or a `char(n)`: make the column a `text`, and compare with
  `.ignore_case()`. A column type of its own would close the first.
- A select that answers no row checks no column's type, and a collation that folds case
  does not show in a type. Comparing the entities with the schema at boot closes both.
- An instant out of range, `infinity` among them, refuses the whole answer.
- A type changed while a process runs fails the first read of an open transaction
  (`0A000`); the next one prepares again.
- A transaction goes on past a refused NUL. Nothing is missing from it, a read alone binding
  a value today; the change that brings writes settles it for them.
- `&&` between two conditions, and a limit that is no `u64`, are rustc's own errors.
- The bound of 1,023 MiB comes from Postgres's source (`PQ_LARGE_MESSAGE_LIMIT`, 1 GiB less
  a byte), and was not run against a server.
