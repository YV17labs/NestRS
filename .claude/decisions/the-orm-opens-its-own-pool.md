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
- A connection idle for a second is asked before it is lent. The first read or
  `BEGIN` of a lease is sent once more where its idle connection turns out dead; a
  write never.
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
health indicator: the change that opens it to apps brings one.

**2026-12-24, with the ORM's first reads** (`the-orm-types-its-entities.md`): behind a
pooler, a read that binds a value runs in a transaction of its own unless one is open.
sqlx prepares it in one exchange and runs it in the next, and the pooler may give the two to
different connections (`upstream/sqlx.md`).
