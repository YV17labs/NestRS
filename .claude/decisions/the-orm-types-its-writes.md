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

It closes two of the limits above, and not the one on what a column rounds
(`the-boot-holds-entities-to-the-schema.md`). An app does not start where no unique index holds,
over the live rows at least, what an entity says is unique, nor where its role may not read a column, so
a violation is left unnamed on a partition and on an index over an expression alone. It does not
start either where nothing fills what an insert leaves to the database, a `#[column(default)]`
or an integer key. A column that rounds passes: no entity says a size.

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
