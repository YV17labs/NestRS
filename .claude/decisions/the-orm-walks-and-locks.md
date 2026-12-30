# The ORM walks a table, holds rows and names, and runs a conflict again

2026-12-30. `.chunks(500)` answers what `.all()` would, 500 rows at a time. `.for_update()` holds the
rows a select reads until its transaction ends, and `advisory_lock(name)` a name where no row stands
for what is held, an import or a reindex. `retry_on_conflict(work)` runs again what met another
transaction. Correctness decided what follows, then performance. No
app is handed any of it yet.

It stands on `the-orm-holds-every-row-to-its-caller.md` and `the-orm-selects-values.md`. The rustdoc
of `RepoSelect::chunks`, `for_update` and `for_share`, of `advisory_lock` and of `retry_on_conflict`, says what each does.

## A walk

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

## A lock

**What it guarantees** (`row_lock.rs`, `sql.rs`, `table.rs`; `nest-rs-orm/src/repo_lock.rs`):

- `FOR NO KEY UPDATE`, never `FOR UPDATE`: a child is inserted beside its locked parent, which it
  would else wait for. There is no stronger word for a delete: a lock then a delete may meet the
  transaction of a child, and PostgreSQL tells one of them of the deadlock.
- It is of the rows its scope reaches, and asks for no `Update` grant, where PostgreSQL asks for the
  right to `UPDATE`: an org's row is locked to count its seats by a caller who only reads it. A lock
  writes nothing and tells nothing.
- Rows are locked in the order of the key where the select says none.
- What becomes of a row another transaction holds is said once, after a lock alone: the types refuse
  `skip_locked` beside `no_wait`.
- **Nothing is joined to a row that is locked.** One that changed while it was waited for is asked
  again by PostgreSQL beside the row it was joined to before, and never beside the one it points to
  since. Run on PostgreSQL 18.7, a post moved to a banned author meanwhile was answered and locked
  under a rule that bars them, since `NOT EXISTS` is planned as a join; one moved between two
  authors a rule allows was left out; and one read with its author was answered with none. So each
  `EXISTS` of such a statement ends in `OFFSET 0`, which the planner joins to nothing and runs again
  for the row as it now is, and what `with` adds is read by a statement of its own.

**Refused:**

- **`FOR UPDATE OF t1` over a joined relation**, for the reason above. With nothing joined, a lock
  reaches the rows of the select alone and names none.
- **An `offset`.** The rows it passes over are locked too.
- **A lock on a row of the pool.** It ends with its statement, and would read as one that holds.

**Known limits, and what closes each:**

- A row that another one came to point to since the statement began is not seen by what a rule asks
  of it: `Author::posts.has(…)` reads the posts there were. Lock the row that decides.
- A subquery written by hand in a `condition!` may be joined as above: bound it with `OFFSET 0`.
- A write that waits for a row and asks something of a relation, `update_many(Post::author.has(…))`,
  is asked again the same way, in the statement of the write, which this change does not touch.
- A window beside a lock is the server's refusal.
- The row of another entity is locked by its own `Repo`.

## A name

**What it guarantees** (`nest-rs-orm/src/advisory_lock.rs`):

- A name is held by one transaction at a time, until it ends or the `atomic` it was taken in is undone.
  It reads no row and asks no rule.
- PostgreSQL holds a number, the first eight bytes of the name's SHA-256, computed here.

**Refused:**

- **A lock of the session.** A pool lends its session to the next unit, the name still held.
- **`hashtextextended`.** It is no cryptographic digest, so a name a client chooses could be made to meet
  another's.
- **A table of names.** Each app would write it, and lock a row of it.

**Known limits, and what closes each:**

- Two apps on one database share its names: a name says whose it is where they would meet.
- A lock across processes that outlives a transaction is an item of its own (`ROADMAP.md` § 2).

## A conflict

**What it guarantees** (`lease.rs`, `unit_turn.rs`; `nest-rs-orm/src/retry.rs`):

- The connection keeps the conflict it met since the last `SAVEPOINT` it answered, and
  `retry_on_conflict` asks it before its block settles: an app's own error is run again though it hides
  its cause, and a business error after a block that met one is not.
- An attempt is an `atomic`, so one that does not stand leaves neither its writes, its locks nor the
  events it held.
- A `COMMIT` that met a conflict is run again; one nothing answered never is.
- Three attempts, 5 then 10 milliseconds apart.

**Refused:**

- **Reading the error.** `thiserror(transparent)` hides its chain, and a predicate asked of the app is one
  more thing it may answer wrongly.
- **A number of attempts, or a wait, to choose.** An app has no way to know either.
- **An edge that runs its unit again.** A handler may have called out, sent or pushed: whoever may run
  again is a closure the developer writes (`one-execution-pipeline.md`). A queue attempt is its queue's
  to run again, and a request its client's.

**Known limits, and what closes each:**

- A lock taken before the block is the unit's and stays: a deadlock over it comes back until the attempts
  end. Take it inside.
- A serializable unit that meets a conflict inside its own transaction is lost whole, whatever is run
  again: only a block of its own, on a pool, starts anew.
- A job an attempt pushed is filed at once, as in every unit of this pool, until it has its outbox
  (`ROADMAP.md` § 11).
