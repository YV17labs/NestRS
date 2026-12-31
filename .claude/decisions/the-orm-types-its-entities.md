# The ORM's entities, conditions and reads are held by types

2026-12-24. The framework's own ORM reads rows: `#[entity]` declares a table by a struct,
`Post::title.eq(…)` is a condition the compiler checks, and `Select` reads the rows.
Nothing public names any of it until `Repo` puts the row filter around it. Security decided
what follows, then correctness. `#[entity]`'s rustdoc holds its words, `condition!`'s what a
text may say.

**What it guarantees** (`nest-rs-database/src/`, `nest-rs-orm-macros/src/`):

- A table is written with the filter of its live rows, in `table.rs` alone, so no select
  reads a deleted row. A field `deleted_at` says it alone, and one of another type does not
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
- **`Option<BelongsTo<User>>`.** The key's `Option` says it already, and a `HasOne` answers an
  `Option` by itself.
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
- A column a text names by hand is ambiguous to the server where another row stands beside its own with
  one of that name: in an `.or_update`, and in a select joined to a relation. Write it in a slot.
- No field reads a `citext` or a `char(n)`: make the column a `text`, and compare with
  `.ignore_case()`. A column type of its own would close the first.
- A select that answers no row checks no column's type but a native enum's, and a collation that folds case
  does not show in a type. Comparing the entities with the schema at boot closes both.
- An instant out of range, `infinity` among them, refuses the whole answer.
- A type changed while a process runs fails the first read of an open transaction
  (`0A000`); the next one prepares again.
- A transaction goes on past a refused NUL. Nothing is missing from it, a read alone binding
  a value today; the change that brings writes settles it for them.
- `&&` between two conditions, and a limit that is no `u64`, are rustc's own errors.
- The bound of 1,023 MiB comes from Postgres's source (`PQ_LARGE_MESSAGE_LIMIT`, 1 GiB less
  a byte), and was not run against a server.

## 2026-12-24 — a column holds every type

Every type a table is made of has its field: numbers, dates, addresses, bytes, arrays, a
type of the app's, an enum, a group of columns, a document. Correctness decided what
follows, then security. The rustdoc of each type and of each macro says how it is written.

**What it guarantees:**

- A column's type is held before its bytes are read, and a value its field does not read is
  refused, never rounded nor cut: a `varchar[]`, a masked `inet`, a `24:00`, an array
  holding a null or counted from elsewhere than 1.
- Where the database and Rust compare otherwise, one answer: a NaN is neither sent nor
  read; the two zeros are equal and kept; a `numeric`'s trailing zeros stay in its text and
  count for nothing; an enum has no order but the one `in_order_of` says; a document is
  never compared whole, and its numbers compare as numbers through a path.
- What is never sent is one value, `Value::Refused`, which says why and quotes nothing: a
  zone out of the grammar, a document holding a `Secret` or a NaN, or nested past what is
  read back.
- An app's type is parsed at every way in, a row's included, and is printed and said as what
  it is stored as, so one stored as a `Secret` never shows.
- A native enum's column is matched with its type by the server as it parses the select, and
  refused by its field's name. It crosses as a text, so no connection asks the catalog.
- A condition on a document is true or false of every row: a place holding nothing, a
  document of another shape and a null one are alike to it, so `!` keeps them all. An order
  on a path takes a number alone: a decimal and an instant are texts there.
- A day in a zone runs from its first instant to its last, both in, and no instant is in two
  days of one zone. It is exact because an instant is a whole microsecond, here as in the
  database: an engine keeping a finer one would break it.
- A zone is named by its area and its place, or is `UTC`, on both sides. Postgres reads
  `CET` as an abbreviation with no summer, and `UTC+2` as two hours the other way.
- A group's columns are named and told apart by the compiler.
- Every type a body says has its JSON Schema, in the formats a SeaORM column of the same type
  says. None holds a sixtieth second (`.claude/upstream/jiff.md`).

**Refused:**

- **A type of the app's with no `TryFrom`, or whose store may fail**, a `u64` in a `bigint`:
  every value has its stored form, and one place says which stored one is a value.
- **Repeating the app's own error.** It may quote the value.
- **A `Decimal` read from a JSON number.** It went through a float; and the crate's
  arithmetic is not handed out, since it rounds in silence.
- **Storing the secret a document holds.** A path would order it
  (`secret-redacted-by-type.md`).
- **Letting the driver ask the catalog what a native enum is.** One query per type and
  connection, and a name that depends on the search path.
- **A `COALESCE` or an `IS TRUE` around a condition on a document.** It hides `@>` and `?`
  from a GIN index.
- **`ne` on a group and on a path.** Whether it keeps a null has two readings; `!x.eq(…)` has
  one.
- **Const generics on an entity for its groups.** Every signature naming the entity would
  carry them.
- **The host's zones.** Two machines would answer two days.
- **A day whose end is out.** The last day there is has no instant after it to leave out, so
  `9999-12-31T23:59:59.999999Z`, a row's usual "no end", was on no day. Left open on that day
  alone, it would take an `infinity`, which no field reads.

**Known limits:**

- A number of a document past an `i64`, a `u64` or an `f64` is rounded, as by every reader
  through serde_json.
- A `Secret` in a document is refused when it is sent, not when it compiles: serde says
  nothing of it in a type.
- A native enum whose column has another type is refused without naming it, the server saying
  it only in its own language, and that refusal aborts an open transaction. Reading one needs
  `USAGE` on its type's schema.
- A domain over a native enum compares as a bare `42883`, and a label renamed in the database
  answers `22P02`, neither naming the field. Comparing the entities with the schema at boot
  closes both.
- `date_in` counts by the server's copy of the IANA database: it may be of another version
  than the binary's, or lack a legacy name, `US/Pacific`, which it then refuses (`22023`).
- A `Date` holds the years 0 to 9999, so the last hours of the calendar are on no day east of
  UTC, and the first on none west of it. RFC 3339 writes no wider one.
- A day is one stretch. Where a clock went back over a midnight it had passed, the minutes
  lived again are the next day's by `instants()` and the day before's by `date_in`: in the
  IANA data scanned from 1970 to 2037, four zones, none since 2010.
- `!` before `contains`, `overlaps` or `ne` on a nullable array or text leaves out its nulls,
  as SQL does.
- An `Option<Option<T>>` says two errors for one, and an entity with a `#[deprecated]` field
  does not compile under `deny(deprecated)`: what the macro writes names the field.

## 2026-12-24 — a row is written

`the-orm-types-its-writes.md` holds what a write keeps, and moves two lines above. A
statement holding more than the server takes no longer closes its connection: it is refused
as a NUL is. A transaction goes on past either, and one that writes does not commit.

## 2026-12-24 — the boot compares the entities with their tables

It closes what the limits above leave to it: an app does not start on a column of another type,
one whose collation is not deterministic, a domain over a native enum or a type lacking a
variant's label, and its refusal names the field (`the-boot-holds-entities-to-the-schema.md`).
What changes once it runs is still met by the statement that meets it.

## 2026-12-25 — `Repo` reads the rows

`Select` is gone, and `Repo` stands in its place (`the-orm-holds-every-row-to-its-caller.md`). The
one function that finds rows writes its caller's filter beside that of the live ones, and a deleted
row is read where the code says `with_tombstones` or `scoped(Delete)`. A grant is a condition on an
entity. `on_delete` holds of a row kept with a `deleted_at` as of one erased.

## 2026-12-30 — an entity says what points to it

A `HasMany` and a `HasOne` are no columns: each names the relation of the other entity that goes the
other way, by its key. What is read through them is `the-orm-loads-its-relations.md`'s.
