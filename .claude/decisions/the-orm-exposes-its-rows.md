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

- A row is judged where `.expose()` makes it, by the ability installed there, at `Read`, by what it
  says and by what the database said of it for this answer. A job with no ability sees every exposed
  column. Where nothing judges, the row answers no one.
- A withheld column is `null` where it is an `Option` or is marked `nullable`. The key is never
  withheld. A grant of `Read` or of `Manage` that leaves any other column out refuses the ability
  when it is built, naming the column. A group is shown where each of its columns is.
- A condition of a grant or of a denial is asked of the row in memory, and never answers another
  thing than the database. What the row alone does not say is not guessed: a relation, a text of SQL,
  a `LIKE`, the order of two texts. There, `Repo` asks the database in the statement it sends already,
  one boolean beside the columns: of every row it answers its caller, whatever the action, and of the
  row a write leaves, not of the one it found. A select that reaches only what its caller may read
  asks nothing more, unless it locks, and neither does any statement where the row tells the rules.
- A write or a lock may have waited for its row, and answers it as another transaction left it beside
  the other tables as they were (`the-orm-walks-and-locks.md`, *A row that was waited for*). It says so,
  a null in the place of the boolean, and one statement asks again, by their keys, of those rows alone,
  which it holds until the transaction ends.
- What the database said is kept beside the unit (`readable_rows.rs`), under the row's key and the
  columns the rules read: a new title changes nothing of it, a new author makes another row. What it
  said last counts. A row it was not asked of, by `unscoped()`, in a job, off a bus or built by hand,
  is withheld, which one line says at `warn`, once for an entity; and it is shown where the same row,
  its key and those columns alike, was said readable in this answer already, though another version of
  it was.
- Where the row surely meets a grant, it shows what those it meets give; where it surely meets none,
  what all those left open agree on.
- It is known to the ability it was said for, and wherever that unit goes on: a block, a streamed
  body, a loader's batch, a listener after the commit. Where a unit lives as long as its connection,
  each answer knows its own: an operation of a graphql-ws socket, a subscription's opening and each of
  its items, each event of an `#[sse]` stream. A pushed row follows the same rule.
- One set of notes for one answer, whatever units, `atomic` blocks and attempts of a policy it opens.
  Each row there says since when it may be read. What is not kept, undone or dropped before it ends,
  forgets the rows that became readable since it opened, and takes back no refusal. An answer keeps
  65,536 rows past the statement that read them, and past that forgets them all.
- An exposed row answers the one it was judged for. Kept, sent to other connections, or answered in
  another unit, it is refused, and `Debug` prints the name of a refused one alone.
- Each embedded row is judged on its own entity's rules. A relation to one row is `null` where there
  is none, where its reader may not read it, and where the column it goes by is withheld; a list
  holds the rows its reader may read.
- HTTP, MCP and WebSocket write the same JSON, and GraphQL the same values. There, a row answers as
  one object: refused, it says neither a column, nor `__typename`, nor a field an app adds, whatever
  reaches it. The reply of a mutation says the key and the `__typename` of a row its caller may not
  read, and nothing more of it.

**Decided, and by which value:**

- **What is not known is withheld.** Security: a row was first taken for read under `Read` wherever it
  came from, and each way that showed one had forgotten to ask. The next that forgets fails closed.
- **The database is asked in the statement that reads or writes the row.** Performance: no round
  trip. Correctness: what it says is then of the row it answers.
- **A row that was waited for is asked of again, and no other.** Security: judged on what stood before,
  a caller who insists read what another wrote as it closed the row to them. Performance: a row says by
  its key and its place in its table, `ctid`, whether it changed since the statement began, which that
  statement alone can tell, so what met nobody sends what it sent.
- **What it said is kept beside the unit, under what the row holds, and not in the row.** Elegance:
  `Post` is what the developer wrote, and one assigned or built is another without anyone marking it.
- **A condition says by its shape alone whether every row tells it** (`is_told`). Performance: asked
  once for a statement, and a policy that goes by a column sends what it sent. Wrong, it asks for
  nothing or withholds, and never shows.
- **Each answer of a unit that lives on learns its own.** Security: a yes would hold for hours.
- **What is not kept forgets what became readable since it opened, and nothing else.** Security: a yes
  said of what it undid would show a row no committed state opens, while a refusal may come of another's
  commit. Elegance: one set of notes and one moment, where a block that learnt in notes of its own, over
  its unit's, needed the two put in one order as it settled. It withholds a row it need not have, and
  shows one beside a block alone (*Known limits*). SeaORM's refusals are kept there too
  (`mask-provenance.md`).
- **The GraphQL object is a private struct lent the row, and the row asks whom it answers before
  it.** Correctness: async-graphql's derive answers `__typename` and an app's own fields with no
  guard, and an `ObjectType` written by hand drifts at each of its versions.
- **A withheld column is blanked by `.expose()`, never by the statement.** Correctness: the service
  works on the row as it is, and an event's row is judged for each subscriber with no read where it
  tells the rules.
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

- **A private mark in `Post`.** A hidden field breaks the literal, `Clone` and `==`; a `Deref` around
  it is another type in every signature.
- **An `expose()` that waits, or answers a `Result`.** One query for each row, or a line in every
  service.
- **A second select by the keys read, whatever was read.** A round trip on the most used service.
- **`Read` asked of every statement of another action.** Who may write what they may not read would no
  longer find it.
- **The key alone as the proof, a hash of it, one spent at the first `.expose()`, or one that ages.**
  Each shows a row it should not, or withholds one it should.
- **A refusal undone with its block.** It shows, by an older yes, a row someone else took from its
  reader meanwhile. Forgetting all the answer knew refuses a row read before an attempt made again.
- **Asking for `unscoped()`, or taking a push at its word.** The first says that no rule holds, and the
  second is the row nobody asked of again.
- **Blanking the values of a refused GraphQL row.** A field `String!` must then lie.
- **A grant by a relation resolved into a list of keys.** Unbounded.
- **Refusing at `build()` a narrowed grant beside a relational one.** It forbids a policy that is
  right.
- **`#[expose]` on a `Json<serde_json::Value>`.** A document goes out by its type, or it goes out
  whole, whatever a later write put there.

**Known limits:**

- A column given by a grant the row alone does not decide, beside a narrower grant it meets, reads
  `null` though its caller may read it, never the reverse. Closing it: one boolean for each grant.
- A row made theirs by a later write of the unit is withheld until `Repo` reads it again, and one such a
  write takes from them is shown as `Repo` last found it.
- A statement sees the other rows as they were before it. A row whose rule asks of another row the same
  statement writes, a tree's parent, is said by what stood before: barred by it, it is still shown in
  that one answer. Closing it: a second read of what was written.
- A task handed on by `TaskContext`, and a body an app streams by hand, are one answer however long
  they last.
- A row refused in a block that is undone stays refused until it is read again, though the block's own
  write may be what refused it: the database does not say which it was. One first read beside a block,
  as it runs, is withheld too once that block is undone.
- What a block opened is known beside it as it runs: a row that another branch of the same service
  exposes meanwhile, in a `join!`, is shown though the block is then undone. Closing it: notes of its
  own for each block.
- A row said readable in this answer, then read again by `unscoped()`, is shown as it stands then,
  whoever closed it since. Closing it would refuse a row read for its caller because a helper looked at
  it.
- A linked row embedded in one read by `unscoped()` is judged by its own rules, and its link by none:
  that read asks nothing of the link, and a list of rows does not hold it. Closing it: the links read
  beside, `.with(Post::tags.with(PostTag))`, and judged with them.
- A value `.select(…)` chose of a row it locks is not a row, and is not asked again.
- What is read on the pool beside an open transaction is of before it, and counts last: a row the
  transaction closed to its reader is shown by it. Closing it takes an order the server does not give.
- A refused row leaves its place in what a service answered: a list says at which index, and so how many
  there are, and an app's own union or interface answers their `__typename` too, which async-graphql
  does before any member. Closing the first is the service's, which reads by `scoped(Read)`; the second,
  a derive of our own.
- A rule for `Read` that can fail, a division in an SQL text, fails the update that answers its row,
  as it fails the read.
- A column an SQL text names bare, out of a slot, is not known to be read: a row changed there by hand
  is taken for the one that was read.
- A `#[column_type]` whose `TryFrom` changes what it reads is judged on the value it kept, not on the
  one the column holds.
- An infinite `f64` is `null` in JSON, which has no word for it, and the schema does not say so.
- An `Option` under an alias counts as a column no grant may withhold, so a grant withholding it is
  refused when it is built, naming the column: write `Option` whole. The sentence its schema says is
  written before any type is known, so the compiler does not tell it in time.
- An embedded list is whole. `.with(Post::comments.limit(20))` bounds it in the service, and what
  grows without end is a page of its own.

**What it costs.** In release on the dev container, 100 rows of ten columns, six of them exposed, the
best of 2,000 runs.

| Read under | `.expose()` | Written as JSON |
|---|---|---|
| no ability, so nothing is judged | 2.2 us | |
| a grant of everything | 2.4 us | 13.8 |
| a tenant's | 5.7 us | 13.8 |
| two grants, one of columns, and a denial | 16.6 us | 10.6 |

Where the row does not tell the rules, a grant by a relation, those 100 rows take 14 us more to be
shown and 14 us more to be read than while they were believed, a key and a verdict kept for each;
under a tenant's, nothing more.

There, telling whether it waited costs an update some 11 us, and 3.6 us a row where it writes many; a
row that was waited for costs one statement.

An entity of forty columns takes the processor 120 ms to build in debug where it exposes nothing, 160
where it exposes them all and 630 where it is a GraphQL object, a resolver for each column, on a machine
that built other things beside.
