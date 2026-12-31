# The ORM walks a table, holds rows and names, and runs a conflict again

2026-12-30. A write that waited for a row asks what a relation says of the row as it is (*A row that
was waited for*). `.chunks(500)` answers what `.all()` would, 500 rows at a time. `.for_update()` holds the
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
  values than `all` in silence. It is told by the word `OVER` in what the source writes, of the value
  or of any it is computed from: a column of that name, written by hand in an `expression!`, is refused
  with it.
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
- Nothing is joined to a row that is locked, as below, and what `with` adds is read by a statement of
  its own: joined, one read with its author was answered with none.

**Refused:**

- **`FOR UPDATE OF t1` over a joined relation**, for the reason above. With nothing joined, a lock
  reaches the rows of the select alone and names none.
- **An `offset`.** The rows it passes over are locked too.
- **A lock on a row of the pool.** It ends with its statement, and would read as one that holds.

**Known limits, and what closes each:**

- A window beside a lock is the server's refusal.
- The row of another entity is locked by its own `Repo`.

## A row that was waited for

**What it guarantees** (`sql.rs`, `table.rs`; `nest-rs-orm/src/repo_deletion.rs`): a lock or a write
that waited for a row asks its caller's rules, and their own condition, of the row as the other
transaction left it, what they ask by a relation or by a select included. So does an insert of the
row a key it gives points to, which it locks.

PostgreSQL asks a condition again of a row that changed while it was waited for, but beside the row it
was *joined* to before, never beside the one it points to since. Run on PostgreSQL 18.7, a post of
`ada`'s given to another author while each write waited for it, before this was held:

| What asks of its author | `update`, `update_many` | `delete`, `soft_delete`, `restore`, and of many | `or_update` |
|---|---|---|---|
| a denial, given to one it bars | refused by their answer | **written** | refused |
| a denial beside its org's grant, the same | nothing written | nothing written | refused |
| `!Post::author.has(…)` of its caller's, the same | **written**, of many | **written**, of many | no condition |
| a grant or `Post::author.has(…)`, given to one it allows | left out | left out | written |

`NOT EXISTS` is planned as a join wherever it stands alone, and `EXISTS` too. So a statement says what it
does before it is written, and each `EXISTS` of one that locks or writes ends in `IS TRUE`, which changes
no answer and which the planner joins to nothing: one place in the crate, no verb to forget. An
`or_update` asks its condition of the row it already holds.

A rule on the row's own columns is written as it was. Through a relation, of a post by its key among
200,000, whose author is one of 10,000, a delete goes from 60 to 39 microseconds under a grant and
from 54 to 29 under a denial, the planner having one table to look at. Of 1,000 posts, 1.3 and 1.4
milliseconds: it reads the authors once, hashed, as the join did.

`soft_delete` answered that the post was deleted, and left it live: what it finds nothing of is now
answered as deleted only where it stands deleted.

A relation that chooses its rows (`Author::latest_post`, `Author::posts.limit(5)`) says which by their
key, which a row that changed keeps. So a lock over `.of` one asks of the row itself, again, the column
that relation goes by and what it filters. Its order and its bound are those of when the statement
began.

**Refused:**

- **`OFFSET 0` in the `EXISTS`**, which locks had first. It holds as much, and looks for each row alone:
  508 milliseconds against 271 to update 30,000 rows of 300,000.
- **`CASE WHEN true THEN EXISTS (…) END`.** The same plan at the same cost, in twice the words, and
  another form than SeaORM's rules take (`field-grant-limits-a-write.md`, 2026-12-30).

**Known limits, and what closes each:**

- A row whose primary key changes while it is waited for is missed by a write that locks first
  (`soft_delete_many`, and the `.order_by(…).limit(n)` of an update, a delete, a soft delete or a
  restore): it is left as it was, and not counted. A lock answers it under its new key. This ORM sets no
  key of a stored row, so only SQL written elsewhere does that. Telling it takes a look, by its key,
  for each row locked, on every such write: 144 milliseconds against 105 for 30,000 rows of 300,000.
  A count of the rows locked beside those written is cheaper, and lies where a trigger keeps a row.
- The other table is read as it was when the statement began: an author banned while the write waits
  does not hold it, and `Author::posts.has(…)` reads the posts there were. So does a select inside a
  condition, even one of the table written. Lock the row that decides. What a reply shows of the row
  is asked again once it is held (`the-orm-exposes-its-rows.md`, *Who sees what*), and a value
  `.select(…)` chose of it is not.
- A subquery written by hand in a `condition!` may be joined as above, which a select inside a
  condition is not (`the-orm-selects-values.md`): write that, or end it in `IS TRUE`.
- A row that one statement of a write would have found before the change, and another only since, is
  missed by both: each looks as it begins. A deleted post moved from one author to the other, while a
  restore of both waits for it, stays deleted. A reply cut from a comment a `soft_delete_many` deletes,
  as it comes to meet the condition itself, stays live. Ask for it by its key.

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

- The connection keeps the conflict it met until it answers another statement, but the one undoing the
  block that met it, and `retry_on_conflict` asks it before its block settles: an app's own error is run
  again though it hides its cause, and what fails after a block that met one, gone past, is not.
- An attempt is an `atomic`, so one that does not stand leaves neither its writes, its locks nor the
  events it held.
- A `COMMIT` alone says what became of its attempt, whatever was met before: one that met a conflict is
  run again, and one nothing answered, or refused for another reason, never is.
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
