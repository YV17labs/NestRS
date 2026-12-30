# A row of the ORM goes out as its reader may see it

2026-12-30. `#[expose]` on a field of an entity says that it goes out, and `#[entity]` writes
`ExposedPost`, the row as its reader may see it, which `.expose()` makes of a row, a list or an
`Option`. The stored `Post` crosses no wire. Security decided what follows, then correctness. No app
is handed any of it yet.

It stands on `the-orm-holds-every-row-to-its-caller.md` and `the-orm-loads-its-relations.md`, and
the proof a row carries is the one of `mask-provenance.md`. The rustdoc of `#[entity]` and of
`Expose::expose` says how each is written.

**What goes out** (`nest-rs-orm-macros/src/exposure.rs`; `nest-rs-orm/src/`: `exposure.rs`,
`stored_row.rs`; `nest-rs-database/src/`: `wire_type.rs`, `wire_id.rs`, `wire_scalar.rs`):

- `ExposedPost` holds the fields marked `#[expose]` and no other. A column a migration adds is out of
  it until someone marks it.
- A stored row serializes nowhere, is read from no body, publishes no schema and is no GraphQL type,
  whether its entity exposes something or not, and whatever holds it.
- `.expose()` alone makes an exposed row. It has no public constructor, and nothing reads one back.
- Every key is always written. One whose column is null, or withheld, is `null`, and the schema says
  that it may be. The schema calls the object `Post`.
- An embedded relation is in every answer of its entity, at any depth. A relation nobody read does
  not compile, and neither does a value beside the row.

**Who sees what** (`nest-rs-authz/src/`: `row_judge.rs`, `judged.rs`;
`nest-rs-database/src/`: `truth.rs`, `erased_condition.rs`):

- A row is judged where `.expose()` makes it, by the ability installed there, at `Read`, whatever
  action or whatever `unscoped()` read it. A job with no ability sees every exposed column. Where
  nothing judges, the row answers no one.
- A withheld column is `null` where it is an `Option` or is marked `nullable`. The key is never
  withheld. A grant of `Read` or of `Manage` that leaves any other column out refuses the ability
  when it is built, naming the column. A group is shown where each of its columns is.
- A condition of a grant or of a denial is asked of the row in memory, and never answers another
  thing than the database. What the row alone does not say is not guessed: a relation, a text of SQL,
  a `LIKE`, the order of two texts. `Repo` read the row, so the database has said that it is within
  reach: it shows what the grants it surely meets give or, where it surely meets none, what all those
  left open agree on. Of a row pushed to a subscriber, an open grant gives nothing and an open denial
  denies, which one line says at `warn`, once for an entity.
- An exposed row answers the one it was judged for. Kept, sent to other connections, or answered in
  another unit, it is refused.
- Each embedded row is judged on its own entity's rules. A relation to one row is `null` where there
  is none, where its reader may not read it, and where the column it goes by is withheld; a list
  holds the rows its reader may read.
- HTTP, MCP and WebSocket write the same JSON, and GraphQL the same values. There, each field of a
  row is refused to whoever the row was not judged for, an embedded relation too, since how many rows
  it holds tells of the row. The reply of a mutation says the key of a row its caller may no longer
  read, and nothing more of it.

**Decided, and by which value:**

- **A withheld column is blanked by `.expose()`, never by the statement.** Correctness: the service
  works on the row as it is, and an event's row is judged for each subscriber with no read.
- **`.expose()` takes the row.** Performance: its texts move. Who keeps the row clones it, in sight.
- **A row and all it embeds, and nothing beside.** Correctness: a pair with no name has no schema a
  client reads. A DTO names both.
- **`.with(…)` stays in the service and `embed` on the entity.** The owner's, 2026-12-22. The
  compiler holds the two together.
- **Two embedded relations that add the same to a row are refused**, a `BelongsTo` and a `HasOne` of
  one entity too. Correctness: they would go out exchanged, and no type would say it.
- **A cycle does not compile.** Correctness: an answer has an end. A tree is a DTO's.
- **Every entity refuses every wire, by a bound on the row itself.** Security: a probe of the type a
  handler answers misses a field of a DTO, a map and a body written by hand.
- **What a column is on the wire is read off its type.** Correctness: a word read by its spelling
  loses GraphQL's `ID` under an alias.
- **What is refused by a type is asked of the compiler** (`document_probe.rs`, `embedded_probe.rs`): a
  document of any shape, whatever list, map or `#[column_type]` keeps it, and two embedded relations
  that add the same. Security: read by its spelling, an alias opened the whole document. One that a
  struct of the app's, a group, a tuple or a set holds is not found: there, the line says so.
- **Two texts are compared letter by letter**, as the database does: a column whose collation finds
  two texts equal is of another type, which the boot refuses
  (`the-boot-holds-entities-to-the-schema.md`). Correctness.
- **`ExposedPost` in Rust, `Post` on every wire.** The owner's, 2026-12-22.
- **The proof, its refusals and its lines are one code for both ORMs.** Correctness: of two copies of
  a guard, one drifts.

**Refused:**

- **A field in `Post` saying who read it.** The struct is what the developer wrote.
- **The grants met kept by key in the ability.** A clone or a second read empties them.
- **An `async` `expose()`.** One query for each row.
- **A grant by a relation resolved into a list of keys.** Unbounded.
- **Refusing at `build()` a narrowed grant beside a relational one.** It forbids a policy that is
  right.
- **`#[expose]` on a `Json<serde_json::Value>`.** A document goes out by its type, or it goes out
  whole, whatever a later write put there.

**Known limits:**

- A column given by a grant the row alone does not decide, beside a narrower grant it meets, reads
  `null` though its caller may read it, never the reverse. Closing it: the statement answers beside
  each row which grants it meets.
- A row read by `unscoped()` under a policy whose every grant asks a relation is taken for one within
  reach: `unscoped()` is the visible line. The same answer of the statement closes it.
- A `#[column_type]` whose `TryFrom` changes what it reads is judged on the value it kept, not on the
  one the column holds.
- An infinite `f64` is `null` in JSON, which has no word for it, and the schema does not say so.
- An `Option` under an alias counts as a column no grant may withhold, so a grant withholding it is
  refused when it is built, naming the column: write `Option` whole. The sentence its schema says is
  written before any type is known, so the compiler does not tell it in time.
- An embedded list is whole. `.with(Post::comments.limit(20))` bounds it in the service, and what
  grows without end is a page of its own.

**What it costs.** In release on the dev container, 100 rows of ten columns, six of them exposed, the
best of 2,000 runs. No statement is sent.

| Read under | `.expose()` | Written as JSON |
|---|---|---|
| no ability, so nothing is judged | 2.2 us | |
| a grant of everything | 2.4 us | 13.8 |
| a tenant's | 5.7 us | 13.8 |
| two grants, one of columns, and a denial | 16.6 us | 10.6 |
| a grant by a relation | 2.5 us | 14.0 |

An entity of forty columns takes 35 ms more to build in debug where it exposes nothing, 55 where it
exposes them all and 310 where it is a GraphQL object, a resolver for each column, on a machine that
built other things beside.
