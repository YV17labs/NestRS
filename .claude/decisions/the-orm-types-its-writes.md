# The ORM's writes are held by types

2026-12-24. The framework's own ORM writes one row. `#[entity]` makes `NewPost` beside
`Post`, which `Insert` takes; `Update` finds a row by its key and sets it; an insert may
meet the row already holding its unique key. Nothing public names any of it until `Repo`
puts the row filter and the grants around it. Correctness decided what follows, then
security. `#[entity]`'s rustdoc says what fills a column.

**What it guarantees** (`nest-rs-database/src/`, `nest-rs-orm-macros/src/`):

- What a column takes is said once, by `Settable`, for an insert and an update alike: a
  value of its type, one the database computes as it, a null only where one may stand. One
  place writes a value and refuses one no column holds, a NUL or a NaN, `Sql::bind`, and one
  fills the columns nobody says, `Insert::row`.
- One thing fills a column: its name, `id` or one of the three dates, or one word of
  `#[column]`. A second does not compile.
- A write answers its row as the database keeps it, read by its entity, and a row no field
  reads is not kept: a document a path broke, a NaN computed, what a trigger wrote. So each
  write outside a transaction runs in one of its own.
- A transaction that writes is never committed without one of its statements, whether it was
  refused before it was sent or left a row no field reads: its `COMMIT` is sent as a
  `ROLLBACK`, and answers `TransactionAborted`. One that only read commits. No caller closes
  a connection by what it sends.
- An update nothing is set on is the select of its row, and stamps nothing.
- An update changes one row: where the table lets several hold its key, it changes none.
- An insert that may meet a row names the index of the live rows, from what the entity says
  is unique: a deleted row is no conflict. A null in its key is refused unsent, by its column: it
  meets no row, and each call would insert one more. An index saying `NULLS NOT DISTINCT` changes
  nothing of it, since no entity says so.
- The statements of such an insert run in one transaction, the plain insert included, sent
  where the row met is gone before it is read.
- The row met keeps its key, its dates but `updated_at`, and what it was granted, so an
  upsert never hands it to another tenant; `.set` alone says otherwise of what is granted.
- A document's path makes the objects leading to it, where a null or nothing stands, and
  never an array.
- A member of an optional group is computed from its own group, whose members are null
  together, and from no other optional one, which would empty it in silence.
- A unique violation names the entity's fields. The server's detail is read up to its
  columns' names, which stand between its first parenthesis and `)=(` in each of its fifteen
  languages, and its values are left unread. `#[crud]` refused that detail
  (`create-fills-what-the-grants-pin.md`) for the value it quotes and for its words, which
  follow `lc_messages`: neither is read here.
- `table.rs` alone writes a table's name, `RETURNING` and `ON CONFLICT`. An engine that
  answers no row to an update reads it in the same transaction, and one with no partial
  index meets a row by an index its migration makes.

**Refused:**

- **`ON CONFLICT DO UPDATE`.** It tells the row it inserted from the one it updated by
  `xmax`, which a partition laid out as its parent does not answer (`0A000`), or by
  `RETURNING old`, which is PostgreSQL 18's where the ORM takes 17; and MariaDB's own names
  no key. Two statements cost a row met one more round trip.
- **A savepoint around each write**, so that a conflict could be read inside a transaction:
  a round trip per write on the hot path.
- **`now()` for the dates.** It is the start of the transaction, so its writes would all say
  one instant.
- **`GREATEST(updated_at, …)`.** It hides a clock that went back behind a date no clock gave.
- **A key given for its type.** A `Uuid` marked as the key is often another row's key, or
  half of two, and a minted one would point nowhere. The field `id` is given, and a marked
  key is the app's.
- **A word in `#[entity]` for the dates.** Their fields say it.
- **`None` for one member of an optional group.** No read answers a group in part.
- **`jsonb_set`.** It writes nothing, and says nothing, where a parent is missing.
- **Closing a connection over what a caller sends.** One caller could empty the pool, one
  request after another.

**Known limits:**

- The places of a document are texts: a wrong one is stored, and the document's type ignores
  it when it reads. One under a number or a text, or where the whole document is the JSON
  `null`, is the server's `22023`, and a word in an array its `22P02`: neither names a field.
- A violation names the server's constraint, not the fields, on a partition, on an index
  over an expression, and where the role may not read the columns.
- What a column's definition rounds, `numeric(10, 2)` or `timestamptz(3)`, is kept and
  answered rounded; what it does not hold is the server's `22001` or `22003`, which names no
  field; and a `unique` no index holds is its `42P10`. Comparing the entities with the
  schema at boot closes the first and the last.
- `updated_at` is its writer's clock: one that goes back takes it back. An update that sets
  a column to what it holds already stamps it too.
- Two processes' keys are in the order of their clocks, to the millisecond.
- An insert that meets a row has spent an integer key.
- The row met is found by what the insert gives its key. Where the database keeps the key
  otherwise, a trigger lowering it, a `numeric(10, 2)` or a `timestamptz(3)` rounding it, no
  row is found, and the answer is the unique violation.
- So is it where the row met is deleted, and another inserted in its place, between the
  statements. Under `REPEATABLE READ`, an upsert contended for is a `40001`, to run again.

## 2026-12-24 — the boot compares the entities with their tables

It closes two of the limits above (`the-boot-holds-entities-to-the-schema.md`). An app does not start
where no unique index holds, over the live rows at least, what an entity says is unique, nor where its
role may not read a column, so a violation is left unnamed on a partition and on an index over an
expression alone. It does not start either where nothing fills what an insert leaves to the database,
a `#[column(default)]` or an integer key.

## 2026-12-25 — an upsert is one statement, on PostgreSQL 18

`Repo` now stands between an app and every write, and holds it to its caller
(`the-orm-holds-every-row-to-its-caller.md`). `RepoInsert::row` is the one place that fills the
columns nobody says.

**It moves:**

- The refusal of `ON CONFLICT DO UPDATE` is withdrawn. PostgreSQL 18 is the floor, and its
  `RETURNING old` tells the row inserted from the one met, on a partition too. `.or_update` sends
  that one statement; given nothing to change, it reads the row it met.
- A row deleted between two statements of an upsert is met no more, there being one. `.or_existing`
  still sends two, and asks both once more where the row met is gone by the read. The plain insert
  then ends it, and the database says what keeps the row out: a trigger, or a key. A conflict in
  its place would have a job run again over a cause that never clears.
- A column marked `granted` or `tenant` is the only one a grant fills.
- On an engine that answers no row to an update, the row is read locked, written, then read, in one
  transaction.
- A key no `unique` of the entity names is refused unsent, by its column.

**Known limits:**

- `.or_existing` answers a violation of the key it was asked to meet where it loses three races in
  a row, to rows gone by each read.
- Under `REPEATABLE READ`, a key let go of by another session once the snapshot was taken reads two
  rows, the one the snapshot still holds and the one just inserted, and is refused as a key several
  rows hold.
- A `BEFORE UPDATE` trigger that answers null under `.or_update` leaves no row to answer, so the
  plain insert is sent and answers the unique violation.

## 2026-12-30 — many rows are inserted in one call

`insert_many(rows)` does what a loop of `insert(row)` does, in that order, and all of it or none.
`Repo::insert_many` says how it is written, and its builders what each adds.

**What holds:**

- Each row is answered as the database keeps it, at the place it was given. `INSERT … RETURNING`
  promises no order, so the statement is a `MERGE … ON false`, which answers the place of each and
  costs the same.
- A column one row says and its neighbour does not is, for the neighbour, what `insert` makes it: the
  table's default, the entity's, or what a grant fills. So rows go together where they say the same
  columns and their caller's rules ask the same of them, a thousand a statement at most: past that the
  cost is linear, and the statement keeps the pool's bound.
- A column is one array, so the text is one whatever the number of rows, and is prepared once. A row
  holding what no list does, a value the database computes, goes alone, as `insert` sends it.
- What the grants refuse of any row is refused before a row is sent. A key given is asked of the row it
  points to in the write itself, once however many give it.
- A row its statement leaves out is looked for by halves, down to one row alone, which goes as
  `insert`, `.or_existing` or `.or_update` sends it. Each refusal is so said in one place, and has the
  place of its row, `rows[17]`, counted from 0. A plain insert asks for its keys once for a whole
  statement, so one that answers some of its rows lost the others to a trigger: it is refused at once,
  as a row sent again might be let in.
- `.or_existing(key)` answers the row already there, and one row for all of a call that give one key.
  `.or_update(key)` refuses a key given twice: what is left would depend on an order.
- The rows met by a key are sent in the order of their keys, or two calls over the same rows would wait
  for each other.

**Refused:**

- Drizzle's `DEFAULT` in each cell: the text grows with the rows, meets the 65,535 parameters, and is
  prepared anew at each count.
- Refusing rows of unequal columns, as Rails does, or writing `NULL` for what one does not say, as
  SeaORM does.
- An array column as text literals, which take a quoting rule for each type, or as `array_agg`, which
  takes a join and a word to tell an empty array from none. It is a slice of one flat list.

**Known limits:**

- A unique key, a foreign key or a check that the server refuses of several rows names none of them: the
  transaction is over. `.or_existing(key)` says which are there.
- Of two bad rows, the later may be the one told, unless the same check refuses both, they say the same
  columns and no key meets them.
- Rows met by a key are not written in the order given, and what one becomes is seen by none of its
  statement. So one that points to another of its call, or that the rules judge by a row the call updates,
  may be refused where the loop takes it, or taken where it refuses: insert the parents first. And where
  `.or_update` sets the very key the rows are met by, each goes in a statement of its own, in the order of
  the keys given.
- Rows go by statement, those saying what the first says before the others. So one may go before the row
  it points to, given before it and saying other columns: that is a `23503` where a loop takes it.
  Declare the `BelongsTo` of that key, and the two go in their order.
- A key its column rounds, or a trigger rewrites, is refused by the two forms that meet a row, where
  `insert` takes it: nothing would say which row became which.
- `MERGE` takes neither a table with a `CREATE RULE` nor a foreign one.
- A statement over 1 GiB is refused unsent, so a thousand documents of over a mebibyte: call in parts.
- An array of texts is read whole for each row: 200 ms for a thousand rows of two hundred.
- It costs a quarter of a microsecond a row over the same statement written by hand, for six columns: 4 to
  13 % of a call, against a server beside it. A row is held value by value until it is written, so that one
  left out is told by the path of one row; typed lists built at once would leave nothing to tell it from.
- `.or_update` sends a statement for each set of columns its rows say, since one unsaid is no null: an
  `Option` column that some rows leave out makes two.

## 2026-12-30 — a value its column does not hold is refused unsent

A field says `length`, or `precision` and `scale`, in the words of SQL. Correctness decided it:
PostgreSQL rounds 1.005 to 1.01 in a `numeric(10,2)`, and cuts the spaces a text ends with past its
length, both without a word. The limit above on what a column rounds is left to a time's precision.

- A value past the size of its column is refused by its field and its size, never by itself, and
  nothing is sent. `ColumnSize::takes` says what fits, and random values are held to the server's own
  answer.
- Every write asks it, by the two places that make a row whole, `FreshRows::row` and
  `RepoScope::changing`, of what a grant fills and of a default the entity says too.
- It is asked last, so that a caller who may not write the column, or the row, is told that alone.
- An app that computes a number says where it is rounded, by `Decimal::round(places)`: a half goes away
  from zero, as in PostgreSQL, whose own `round` random numbers are held to.
- No statement changes: a bind cast to a size would cut the value.
- What the database computes is its own to judge, and a condition by a longer text finds nothing.

**Refused:** a `precision` with no `scale`, since a `numeric(10)` holds whole numbers, which nobody reads
in it; a `scale` past its `precision`, a pair written in the wrong order; `max`, which is what a body is
validated by.

**Known limits:** `.set(Product::price, …)` to what the database computes is rounded without a word. In a
database that is not in UTF-8, a length may count bytes, and the server then refuses what passed here.

## 2026-12-30 — a slug no live row holds

`resolve_unique_slug` asks for a hundred candidates in one statement, where SeaORM's asks once for
each. Performance decided that, and correctness the rest: it reads past the rules, since a row its
caller may not read holds its slug all the same, and past the hundred it ends by chance, where
SeaORM's answers an error no caller can do anything about.

Correctness cuts it to what its column holds, less its ending's room, and performance to 255
characters: a hundred candidates of an unbounded text cost seconds. A column of fewer than ten is
refused, since one of its text, a dash and the eight digits of chance fit in no less.

**Known limit:** two calls at once may answer one slug: the unique index refuses the second insert.

2026-12-31. A row that links two others is written by the relation that goes by it,
`Repo::attach(Post::tags, id, tags)`: `the-orm-links-its-rows.md`.
