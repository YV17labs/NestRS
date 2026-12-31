# The framework's ORM opens its own pool, one connection of sqlx's at a time

2026-12-23. The framework's own ORM starts at the connection: `nest-rs-database`
opens the database, behind its `postgres` feature, and nothing public names the pool
until that ORM is handed to apps. Correctness and simplicity decided what follows.

**What the pool guarantees** (`src/pool.rs`, `src/lease.rs`, `src/dialer.rs`):

- The URL says everything, in two forms, and what it cannot say is refused in one
  sentence. The server is verified, or the URL says `sslmode=disable`.
- A boot proves one connection and reads the statement bound back from it, since a
  pooler or a role may keep another. A refusal says what to do.
- At most the maximum is open. A caller waits at most the connect timeout, taking a
  connection that comes back while it dials; a statement, at most its own and a second.
- The maximum holds on the server too: `client_connection_check_interval` has it let go
  within a second of a statement its caller gave up, one waiting on a lock included.
- A dial, or the question asked of an idle connection, goes on for the pool one second after its
  caller is gone, on a task that holds the place: under timeouts shorter than a dial, a cold pool
  still fills. A server that refuses it is not dialled again for that caller. bb8 and HikariCP open
  theirs apart from the caller too; sqlx and deadpool drop it (`upstream/sqlx.md`).
- A connection idle for a second is asked before it is lent. The first read or
  `BEGIN` of a lease is sent once more where its idle connection turns out dead; what
  may write never.
- An exchange cut halfway, or a transaction left open, closes its connection: the next
  caller is lent nothing of it.
- A password the server refuses is read again from the URL's file, once a second at
  most whoever asks, and taken by the function that proves the boot.
- The close waits for what is lent within the settle, says every goodbye, and nothing
  is dialled or sent again once it began.

**Why not sqlx's pool.** `.claude/upstream/sqlx.md` records what it does: a
connection coming back is pinged with no bound, so one silent peer holds its place for
good; the close waits for every place before its first goodbye
(`pool-closes-at-the-settle.md`); it counts no waiter; and its options are fixed at
the start, so a renewed password needs a restart. One connection of sqlx's, its
protocol and its TLS, has none of these.

**Refused:**

- **libpq's variables and `.pgpass`.** `PGHOST`, `PGSSLMODE` and ten others gave each
  setting a second home, and saying which one won took 1,400 lines. A deployment writes
  one URL. A boot is refused naming one of the four sqlx cannot be told to forget
  (`upstream/sqlx.md`): `PGHOSTADDR` would send the password elsewhere.
- **`hostaddr`, several hosts, sqlx's own spellings, `application_name` in the URL.**
  Each is one more way to write one thing; the framework names its sessions after the
  app.
- **`sslmode=require` and `verify-ca`.** They encrypt towards whoever answers.
- **A minimum of connections, and a task keeping it.** A dial costs milliseconds; the
  task cost its own races with the callers and with the close. Idle connections leave
  as others come back, so a pool nobody asks anything keeps what it holds until its
  close.
- **Session settings and a slow-statement line.** `ALTER ROLE … SET` holds the first
  for every client, and `log_min_duration_statement` or a trace the second.
- **A class per SQLSTATE.** The pool reads the ones it acts on; a unique key or a
  foreign key is told apart where the ORM writes.
- **Cancelling a statement its caller gave up on.** The server watching its client does it.

**Known limits:** the authorities Mozilla ships stay trusted beside the system's and
the one the URL names, since sqlx adds them itself. `Pooler` was run by hand against
PgBouncer 1.22 in transaction mode (each refusal, then a transaction); the suite holds it
on a double. Behind one, nothing can be sent: a statement given up runs to the role's
bound, so there the maximum is the pooler's to hold. A server that cannot watch its client
(Postgres on Windows, or before 14) refuses the setting, and the boot. The pool has no
health indicator: the change that opens it to apps brings one. A dial that hangs keeps its
place one second after its caller is gone, so a caller may wait that long once the server is back;
held for the connect timeout, it kept callers and readiness waiting for up to ten. A health probe's
own goes with the probe. The price is that a login longer than its callers' patience and a second
fills no cold pool.

**2026-12-24, with the ORM's first reads** (`the-orm-types-its-entities.md`): behind a
pooler, a read that binds a value runs in a transaction of its own unless one is open.
sqlx prepares it in one exchange and runs it in the next, and the pooler may give the two to
different connections (`upstream/sqlx.md`).

## 2026-12-25 — a unit of work runs on this pool

`DatabaseUnitOfWork` runs what every edge opens, under the port's own contract. Correctness decided
what follows, then performance.

**What it guarantees** (`src/unit_of_work.rs`, `src/unit_transaction.rs`, `src/unit_pool.rs`,
`src/unit_turn.rs`):

- A unit sends nothing before its first statement, which opens its transaction: one that never asks
  the database costs it nothing. A level of it is a savepoint only where the app writes `atomic`.
- It commits where its body succeeds, no statement of it failed, no write of it was refused or
  dropped before its answer, and no handle on it outlives it. A body that reports a success over one
  of these gets the unit's failure. A write given up on before it was sent, as it waits for its turn,
  for the transaction to open or for an earlier read to end, undoes nothing, in a unit as in a
  block. A read given up on is heard to its end: one that fails undoes what it ran in, as any other
  does.
- A failure in an `atomic` block undoes that block alone. One dropped open, or that the server does
  not settle, leaves what is around it able only to roll back; where the connection was lost there,
  the unit is worth another run.
- A transaction ends on a task of the pool's that no caller cuts, which then runs what was held for
  the commit, and the pool waits for it as it closes. A unit whose handle escaped is answered at
  once, and rolled back as its turn comes.
- A `COMMIT` nothing answers is in doubt: said once, never sent again, and never worth another run.
  So is one whose caller stopped waiting, where the unit then fails. It is one answer for a unit, for
  a block in a transaction of its own and for a lone write on the pool, and the marker is in the
  error's chain, where the queue looks for it.
- Where the transaction only read, a `COMMIT` nothing answers is a connection lost, worth another
  run: nothing it did can stand.
- A `SELECT` may call a function that writes, so one holding SQL an app wrote (`condition!`,
  `expression!`) is no read here: it is held to all that a write is, but for one refused before it
  was sent, which called nothing. It costs a `BEGIN` and a `COMMIT` where its unit has no
  transaction: correctness decides. What the framework writes (`+`, `.len()`, `.append()`,
  `.date_in()`) calls functions of `pg_catalog` that write nothing, and is a read.
- A `COMMIT` of a transaction that failed is answered by an undo, with no error
  (`.claude/upstream/sqlx.md`). It leaves as `SAVEPOINT nestrs_commit; COMMIT`, one message, where
  the savepoint is refused if the transaction failed. It costs no round trip.
- It is judged by which of the two commands the server completed, never by a code alone:

  | Completed | Then | What it means |
  |---|---|---|
  | both | the end, or any error | it was made; an error closes the connection |
  | the savepoint | a code | it was refused, and its class says whether to run again |
  | neither | a code | it was not made; the transaction stands, and closes with its connection |
  | fewer than both | a `PANIC`, whatever its code | in doubt |
  | fewer than both | an error with no code, or no error | in doubt |
  | whatever it did | no end in time | in doubt |

  A `PANIC` says that the server went down as it wrote its log, not that it refused: seen on
  PostgreSQL 18.6, the log's flush failing, where the row stood once the server was back. Met by a
  statement, a savepoint's own among them, it is a connection lost: no `COMMIT` was sent, so the
  server comes back without the transaction, which is worth another run.

  Behind a pooler a code that ends the session is in doubt too, both completed apart: the pooler
  gives it for a server it lost.
- Under `TransactionPolicy::Pool` each statement that may write, and each `atomic` block, has a
  transaction of its own.
- Statements of a unit run one at a time, each in the order it asked. Where one, or a block, keeps
  the turn for longer than a statement may take, the next is refused, unsent, and undoes nothing at
  any depth. The wait starts again each time the turn changes hands, so statements sent beside one
  another each have theirs.

**Refused:**

- A net of the driver's own around a settle. Every wait of it is bounded, and `settle_net`, two
  statements' waits and a second, stands past their sum, so an edge never says in doubt what the
  driver then answers.
- To read a code as a `COMMIT` not made. PostgreSQL holds a termination, or a cancel, until the next
  line it logs, and `log_min_duration_statement` has it log one once the `COMMIT` is done: the write
  stood, was told refused, and was run again.

**Known limits:**

- A job pushed inside a unit on this pool is filed at once, whether or not the unit commits: it
  keeps no outbox yet. No app is handed the pool before it does.
- What holds a turn past its bound costs the statement after it its own: a block that lasts longer
  than a statement may, sent beside it; one sent on the unit from inside its own block; one kept
  without being awaited; and a first one while it waits, the unit's for a connection, a block's for
  the turn of what it sits in.
- A statement kept by a task that outlives its unit holds the unit's connection, and its locks,
  until the task lets go. The unit's line is said then, after its answer.
- The pool's close waits for work held for a commit as long as it runs: the app's shutdown budget
  bounds it.
- A lone write on the pool takes three round trips, a `BEGIN` and a `COMMIT` around it.

## 2026-12-30 — the pool serves an app

`DatabaseModule` is the one import: it opens the pool, binds the app's unit of work to it and attaches
its check, which the first limits above said was missing. No app is handed it yet.

- The two waits of the pool, for a connection and for a statement, are declared ambient: `Repo` reaches
  the pool through the unit it runs in, so every net around an app's code is held above them, a guard's
  whose strategy names no pool among them. Correctness decided it.
- The check, `database`, takes a connection and gives it back, in one attempt: a lease dials again
  until its timeout, which a probe's ceiling cuts before any cause is said. The pool takes none that
  has not answered within the second or that it did not just open, so the check sends nothing of its
  own.

**Refused:** the check written in `nest-rs-orm`, away from the module that opens the pool; a round trip
of the check's own.

**Known limits:** a check waits its turn where every connection is lent, and reads down past its
ceiling, as SeaORM's and Redis's do: a replica that lends none serves none. The outbox and the
occurrence lock do not run on this pool yet.
