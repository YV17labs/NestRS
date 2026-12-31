# The ORM's relations are loaded or absent

2026-12-30. An entity says the row it points to and those that point to it, and a select reads
them beside its own rows: `.with(Post::author)` answers a `(Post, Option<Author>)`. Security
decided what follows, then performance. No app is handed any of it yet.

It stands on `the-orm-types-its-entities.md` and `the-orm-holds-every-row-to-its-caller.md`. The
rustdoc of `#[entity]`, `Relation`, `RepoSelect` and `RepoLoad` says how each is written. Rows that
the rows of a third entity link are `the-orm-links-its-rows.md`'s.

**What it guarantees** (`nest-rs-database/src/`: `relation.rs`, `row_reader.rs`,
`loaded_rows.rs`, `table.rs`; `nest-rs-orm/src/repo_load.rs`):

- A relation is a constant of its entity, never a field of a row. One nobody loaded is a compile
  error, and what was loaded is the next member of the tuple.
- The rows a select answers, their number, their order and their pages are the same with a relation
  and without. A related row that is hidden, deleted or missing is `None`, or is not in the list,
  the three alike.
- A row reached by a relation is live and one its caller may `Read`, at every depth and whatever
  the select's own action. `with_tombstones` widens the rows of the select and nothing a relation
  reaches: an opening is a visible line, for the table it names. `with`, `load`, `has`, `exists` and
  `.of` answer alike.
- The row a key finds is joined, unless its entity has a virtual column: the server computes one before
  it asks whether the row may be read, and fails on a hidden one. Any other member costs one statement,
  however many rows there are, and none where no row holds a key or no rule opens its entity. `load` sends
  that same statement for rows already held.
- A row joined beneath another is joined where that one is there, and the statement says so:
  Postgres 18 before 18.7 may answer it beneath one left out (`.claude/upstream/postgresql.md`).
- A bound is each parent's own, counted on the rows its caller may read. Without one, every row is
  answered.
- Each key is bound once, in one array. Under a bound, a row is of the key it was chosen for;
  without one, of the key it holds, as Rust compares them: *Known limits* says where the database
  compares otherwise.
- `.of(Author::posts, id)` reads the rows of one parent where its caller may read that parent.
  Otherwise their number would tell that it is there.
- A row that several parents share is given whole to each.

**Refused:**

- **An `INNER JOIN`, or the filter in the `WHERE`.** A hidden parent would take its row away, and
  so tell of itself. It is why a required key still answers an `Option`.
- **A list joined in the select.** Two lists multiply each other's rows, and a bound on the select
  would count them.
- **One statement answering JSON.** It types nothing, and every row is parsed twice.
- **`IN` or `= ANY` for the relation of a condition.** Two hundred thousand parents were read where
  one was asked.
- **The rows of a list joined to the array of keys**, each answered with the place of its key.
  Built, then measured at up to twice the time of `= ANY`; and with the array in sight, the server
  read the whole table.
- **`ROW_NUMBER()` for a bound.** It numbers every child first. A `LATERAL` stops at the bound,
  by an index.
- **A cap on a list with no `limit`, said at `warn`.** A cut list would be answered as a whole
  one. What a request may ask for is bounded by the edge.
- **Loading as a field is read.** One statement for each row, and a row holding a connection.
- **A `HasMany` with no `BelongsTo` that answers it.** The other side is what gives the key its
  check, its index and its `on_delete`, so the boot refuses it, as it does either end of a link.
- **A second word for a required load, or for the latest row.** `exists` and `order_by` say both.
- **A relation whose declaration asks for it again**, itself or through another. It has no end: the
  boot refuses it by the names of the ring, and the statement of an entity no app imports is never
  sent.
- **A chosen row in a rule.** Deleting the row a `limit` or an order chose would choose another, which
  lifts a denial and opens a grant.

**Known limits:**

- A relation goes by one column on each side. An entity keyed by two is pointed to by another
  column of its own, a unique one, or not at all. Closing it is `key = (a, b), to = (c, d)`, in the
  comparison at boot and in the draft of a migration too.
- `to` names a column unique over every row, which the column of an entity that keeps deleted rows
  is not: point to its key.
- A list is read by a statement of its own, which under `READ COMMITTED` sees what was committed
  since the first.
- A deleted related row is reached by that entity's own `with_tombstones`, and by no relation.
- The boot refuses a text column under a collation that folds case. Where the entity's module is
  not imported, a list read with no bound meets it: a row holding `ann` is an error for a parent
  `Ann`, and where both parents are read, it is `ann`'s alone.
- A text written by hand in a relation's filter may be asked of rows the join then leaves out: the
  server picks the order, so a volatile function counts more calls than rows.
- A filter that can fail, asked of a joined relation, may fail on a row its reader may read and that
  no row answered points to, for the same reason. On one they may not read it is never computed.
- A list whose key column has no index is scanned once, and each row compared to the keys one by one,
  since the server hashes no array it is bound: 50,000 keys take 8.4 s, and with the index their
  number hardly shows. The boot warns of the missing index.
- The rows of a `LATERAL` come in its order because the server loops over the parents. The tests
  hold it, and no standard promises it.

**What it costs.** Postgres 18 over TLS on the dev container, in release, prepared, medians, each
statement beside the same one written by hand:

| Read | Ours | By hand |
|---|---|---|
| 50 rows and the one each points to | 42.5 us | 42.4 |
| 20 children of each of 50 parents, among 5,000 | 213 us | 213 |
| 200 children of each of 50, among 5,000 | 1.99 ms | 1.98 |
| the last 20 of the 1,000 of each of 50 | 318 us | 324 |
| the last 20 of the 100,000 of each of 50 | 324 us | 321 |

A crate of fifty entities of thirteen columns, each pointing to two others and used by five
functions, is built by `cargo build` in 3.8 s, and in the same time once each says the three
relations that point back. A select of fifteen relations, three levels deep, takes 80 ms more to
compile, 5 ms a relation; `cargo check` stays at about a second, and at half of one after an edit.
