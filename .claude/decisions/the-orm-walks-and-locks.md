# The ORM walks a table by its key

2026-12-30. `.chunks(500)` answers what `.all()` would, 500 rows at a time. Correctness decided what
follows, then performance. No app is handed any of it yet.

It stands on `the-orm-holds-every-row-to-its-caller.md` and `the-orm-selects-values.md`. The rustdoc
of `RepoSelect::chunks` says what each does.

**What it guarantees** (`nest-rs-database/src/`: `criteria.rs`, `condition.rs`, `table.rs`;
`nest-rs-orm/src/repo_chunks.rs`):

- The pieces of a walk, end to end, are the rows `all` answers in the order of the key, whatever the
  select says beside. A `limit` and an `offset` are of the whole, honoured rather than refused: one
  rule in the place of two sentences.
- A piece starts after the key the last row held, as it was read, and never looks that row up again:
  the loop may change it or erase it.
- Each piece takes the filter of the unit that asks for it, read then.
- A piece that is not full is the last, and no statement follows it. One refused, or dropped before it
  answers, is read again.
- `(a, b) > ($1, $2)` compares a key whole, each value in the type of its column.

**Refused:**

- **Any order but the key's.** Another moves under the loop, or needs a comparison over nulls and ties,
  which is a page's.
- **A window beside the rows.** Each piece would count it from its own first row, and answer other
  values than `all` in silence. It is told by the word `OVER` in what the source writes: a column of
  that name, written by hand in an `expression!`, is refused with it.
- **`a > $1 OR (a = $1 AND b > $2)`.** No range of an index: 99,960 rows were read and left out for 40.
- **A cursor of the server.** It holds its connection, and the snapshot of its transaction, for as long
  as the loop runs.

**Known limits, and what closes each:**

- A walk that goes on after a restart: filter by the key you stored.
- A loop that inserts ahead of itself never ends: go down.
- A page by the key, or in any order, comes with the edges (`ROADMAP.md` § 11): `Criteria::after` is
  its comparison.
