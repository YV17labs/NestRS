# A migration is one SQL file that goes up and down, and one session runs them all

2026-12-24. The framework's own ORM has its migrations: `migrations!` compiles an app's
SQL files into its binary, and `migrate` applies and undoes them. Correctness decided
what follows, then security, since the command holds the right to drop everything.
`migrate`'s rustdoc holds the commands and the exit codes, `migrations!`'s the lines of a
file.

**What the runner guarantees** (`nest-rs-orm/src/migrations/`,
`nest-rs-codegen/src/migration.rs`, `nest-rs-database/src/direct_dialer.rs`):

- A file says how it is undone, or why it cannot be. One that could never run, or that
  would end the transaction it shares with its record, does not compile. Nothing is read
  from disk nor parsed when the command runs.
- One session holds the lock and does the work, so neither outlives the other. It opens
  with the pool's URL, TLS and refusals. No timeout of the server ends it, and a pooler,
  which lends no session, is refused.
- A migration and its record commit together. One outside a transaction is recorded
  first, and stays interrupted until it is done: the next run undoes what was left, passes
  over what is not there, saying so at `warn`, and starts it again.
- The whole plan is read before anything is touched: a migration changed since it was
  applied, or one that cannot be undone, refuses the run.
- A record another role made is neither read nor written: where anyone may create in `public`, as
  on a database first made before PostgreSQL 15, its trigger would run as the schema's owner. The
  record is this role's or one's it was given; what a superuser may do besides is not asked.
- What destroys names the highest environment there is to lose (`--in production`). Rows
  with no record are production's, and a deployed `up` takes for its own what development
  applied. Only `fresh` lowers what a record says.
- What a file leaves in the session is gone before the next one.
- A table in use is waited for five seconds, five times, since everyone behind the
  migration waits too. What runs outside a transaction has no such bound.
- A signal cancels the statement on the server. The run exits once the server has stopped
  it, or five seconds later, and says what was undone. `COMMIT` is never cancelled.
- A server that vanished is noticed: a second connection asks every minute whether the
  session is still held, and ten minutes with no answer end the run.
- A failure says the file and its line, the code, the objects and the remedy, never the
  file's text nor a row's value. Postgres's own sentence is withheld where it may quote a
  row, a text the file quotes, or what follows `PASSWORD`.

**Why it cancels the statement itself**, where the pool lets the server watch its client
(`the-orm-opens-its-own-pool.md`): whoever stops a migration reads what became of it, and
the lock is free once the process is gone. The server watching its client is what is left
for a `SIGKILL`.

**Refused:**

- **Two files per migration.** The two halves drift, and one gets forgotten.
- **Computing the way down from the way up.** SQL that drops a column does not say what
  was in it: the developer writes it, or says why not.
- **Waiting for the lock in the server.** A waiting session holds a snapshot, and the other
  run's `CREATE INDEX CONCURRENTLY` waits for it for ever. It is asked for in a loop.
- **A second connection for the lock.** One could die and leave the other working.
- **Keeping the way down in the database.** Whoever writes that table would choose what the
  schema's owner runs.
- **`DISCARD ALL` between two files.** It drops the lock. The rest of what it runs is sent.
- **Undoing an interrupted migration inside a transaction**, once its file moved there. It
  took savepoints, a reset and `DO` blocks for a file edited at the wrong time. The plan
  refuses it in one sentence, with the way out.
- **Repeating the statement in a failure.** Hiding its passwords took a map of every quoted
  text. The file and the line lead to it.
- **A command that relabels a database, or a table for its environment.** Each is a second
  answer to whose database this is, beside the records'.
- **A flag for every `down` in production.** One typed each time protects nothing. `--in` is
  asked for where a higher environment than the process's applied what is undone.
- **A bound on a statement.** An index may take hours; a server that vanished is what has
  to be noticed.

**Known limits:**

- What belongs to no schema stays after `fresh`: a publication, an event trigger, a
  foreign server, a cast.
- `CREATE SCHEMA` of the schema the session works in, the one named after its role, makes a
  later `fresh` fail: that schema is emptied, never dropped. Write `IF NOT EXISTS`.
- A secret written without quotes after another word than `PASSWORD` may be repeated by
  Postgres's sentence. A dry run prints the file's SQL, its passwords included.
- No migration chooses its isolation level: its record is written first.
- A server older than PostgreSQL 17 refuses the session, not knowing `transaction_timeout`.
- A password renewed during a run refuses the second connection: a stopped statement ends
  with its connection, and a vanished server is not noticed.
- A file that takes a session's advisory lock holds it to the end of the run. One that calls
  `pg_advisory_unlock_all()` or `DISCARD ALL` drops the run's own.
- A statement naming several objects is passed over whole when one is absent.
- Two search paths hold two records.
- A server whose messages are not in English gives a `DO` block's first line, not the line
  inside it.
- A second signal's line names `migrate`, not the migration. Windows has Ctrl-C alone.

## 2026-12-25 — PostgreSQL 18 is the floor

A run opens the session the pool opens, which refuses an older server as it connects, by the version
the handshake gives. A server that gives none is let in.

## 2026-12-29 — a drafted file computes its way down

Computing a way down from the way up stays refused: a draft is the exception, since it reads what stood
before each statement, and plays the way down before it writes it
(`a-migration-is-drafted-from-the-entities.md`). It says "cannot be undone" of what drops values.

A unique index whose `CONCURRENTLY` build a server refuses is dropped at once. It stayed until the next
`up`, invalid, and refused the app's inserts meanwhile. A run stopped by a signal still leaves it to the
next one.

One limit more: an interrupted `DROP INDEX CONCURRENTLY` leaves an invalid index, and the `CREATE INDEX`
of its way down then meets that name. Write `DROP INDEX` where an index
leaves, as a draft does.

## 2026-12-30 — a migration may stand for others

A file that opens with `-- replaces <name>` lines stands for those migrations: a list squashed to one,
or the whole of what SeaORM applied. `up` records it where the database holds them all, runs it where
it holds none, and refuses the run in between.

| Decided | By |
|---|---|
| One line in the file for a squash and for an arrival: no command that takes a database over | elegance |
| A database in between is refused, not caught up: only the release before holds those migrations | correctness |
| So is one that holds none of them and a name no file here knows: it stopped inside a squash that was squashed since | correctness |
| One of them interrupted is not held | correctness |
| One SeaORM took further than any file here says is refused: once the file is recorded, nothing would name the rest | correctness |
| `seaql_migrations` is read only where it is asked for, and where this role owns it, as our record is | security |
| It is never written, nor dropped but by `fresh`: the release before may come back | correctness |
| Such a file cannot be undone: the names it replaces would stay recorded, and the next `up` would record it over an emptied database (run) | correctness |
| Each name replaced has a row that says by which file, written with that file's own, run or recorded. A release before finds each held and runs none; one cut before its end refuses it. By the file's name alone, that release ran its list again over what the file made (run) | correctness |
| No command counts such a row, in the release after, whichever squashes come next: a squash writes what those it takes the place of stood for | correctness |

`nestrs g migration <name> --squash` writes that file, from the list applied on a scratch database, or
from the database SeaORM made where nothing is listed.

| Decided | By |
|---|---|
| `pg_dump` writes the schema, never the draft: a draft says what entities say, and the triggers, checks and views a hand wrote would be lost in silence | correctness |
| The dump is cut statement by statement: by line, a row holding one that starts with `SET ` lost it (run) | correctness |
| Every row of a list's database is written, since a migration wrote it. None is of a database the command did not make: it may be someone's, and the file is committed. Each table that holds some and each sequence no column owns is named, with the command that adds them | security |
| How to sign in elsewhere is never written: no user mapping, no subscription, and nothing a foreign server, wrapper, table or column takes in `OPTIONS (…)`, since each wrapper has its own names for a secret. The command names each, never its value | security |
| Another role's object stays that role's: a `SECURITY DEFINER` function given to whoever migrates would run with more rights | security |
| The role that dumped is the one that migrates, `CURRENT_USER` in the file: what it owns, gives, and has a policy name. Left out, a right taken from it or a default it gives would be lost (run) | correctness |
| The file runs under an empty `search_path`, as it was dumped: under the app's, a view of the server's `concat` read the app's (run) | correctness |
| A carriage return is spelled `\r` in every text, a function's body included: a file's Windows line ends are made ours when it is read. A name that holds one is refused | correctness |
| The materialized views an arriving database had filled are refreshed in the order of the dump: a dump of a schema leaves each unfilled, and a query of it is refused | correctness |
| A list edited while it is dumped refuses the file, which would drop what was added | correctness |
| `pg_dump` is as recent as the server, the minor included: 18.6 on an 18.7 writes as the app's own what that server came to keep beside each column (run) | correctness |
| The password goes by the environment, never by a word of the process, and no `PG…` variable of the shell reaches the tool | security |

**Known limits:**

- An older release over SeaORM reads `seaql_migrations` alone: on a database the file made, it runs its
  list. Roll it back only on a database SeaORM made.
- The whole list or none is squashed, and a large table of rows makes a large file: load it by a job.
- A SeaORM record of another name than `seaql_migrations` is not read: rename it in the old release first.
- A role the file names, an owner or who is given a right, must be there: a dump makes none. Migrating
  as no superuser takes being given each role that owns something.
- The tablespace of a table is not written: it is the server's, not the schema's.
- A right another role than the owner gave is given by the owner.
- What a function, a view or a row a migration wrote says is written as it is, a secret included: a
  `dblink` that signs in by its own text, say.
- A large object is left out, and said.
- A `CHECK` whose function names a table without its schema fails under the empty path, as it does for
  `pg_restore`: qualify it first.
