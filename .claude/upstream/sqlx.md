# sqlx

## The pool counts no waiting caller and times no acquire

- **Seen** — 0.9.0: `Pool` exposes `size()` and `num_idle()`
  (`sqlx-core/src/pool/mod.rs:535`, `:540`) and its options; no count of the
  callers waiting for a connection, and its hooks (`after_connect`,
  `before_acquire`, `after_release`) carry no timing of the wait, the connect or
  the use.
- **Effect** — of OpenTelemetry's pool metrics, `db.client.connection.count`,
  `.max`, `.idle.min` and `.timeouts` are exported; `.pending_requests`,
  `.wait_time`, `.create_time` and `.use_time` are not.
- **Our side** — the documented limit, on `opentelemetry/index.mdx`, *What the framework
  records on its own*, and the
  pool's reading in `crates/nest-rs-seaorm/src/pool.rs`.
- **Canary** — none: a new API is read in the release notes when the version
  moves.
- **Upstream** — not filed.
- **When fixed** — `pending_requests` is one more field of `PoolConnections`. The
  three durations are histograms recorded as they happen, so the pool needs a
  record path beside `nest_rs_core::connection_pool`'s readings, and possibly a
  pool built by the driver to hook it. About a day.
- **Ticket** —

  > **Pool metrics: waiting callers and acquire timing**
  >
  > `Pool` exposes its size and idle count, but not how many callers are
  > waiting for a connection nor how long an acquire waited, a connection took
  > to open, or was held. These are what OpenTelemetry's database pool
  > conventions name (`db.client.connection.pending_requests`, `.wait_time`,
  > `.create_time`, `.use_time`) and what an operator reads first when a pool
  > saturates. Would a `Pool::num_waiting()` and a hook (or a stats struct)
  > reporting acquire and connect durations be welcome?

- **2026-12-23** — `PoolConnections` holds the callers waiting
  (`with_pending`), which `nest-rs-database`'s own pool counts; SeaORM's still cannot.

## A connection dropped mid-statement is pinged with no bound before it is pooled

- **Seen** — 0.9.1: dropping a `PoolConnection` hands it to
  `return_to_pool` (`sqlx-core/src/pool/connection.rs:195-211`), which pings it
  (`:310-327`) before releasing it; Postgres's ping writes a `Sync` and reads
  until every pending `ReadyForQuery` arrives (`sqlx-postgres/src/connection/mod.rs:94-108`,
  `:205-213`), with no timeout. The pool's permit stays with the connection
  meanwhile. Shown by `crates/nest-rs-seaorm/tests/e2e/schedule/lock.rs`,
  `a_claim_whose_answer_never_comes_gives_its_connection_up_with_it`, with its
  `close_on_drop` removed.
- **Effect** — a statement given up at its deadline against a peer that fell
  silent (a failover, a dropped NAT entry) keeps its permit for as long as the
  socket stays open: on a pool of one, every later caller waits the acquire
  timeout and fails.
- **Our side** — `SeaOrmOccurrenceLock` acquires its own connection and marks
  one it gave up on `close_on_drop()`, which closes it within sqlx's
  `CLOSE_ON_DROP_TIMEOUT` and returns the permit
  (`crates/nest-rs-seaorm/src/schedule/lock.rs`). A pool-wide `after_release`
  hook cannot replace the ping: sqlx pings after it all the same. Every other
  statement dropped in flight on the pool — a unit cut at its deadline, the
  boot's catalog read (`unique_key.rs`), the health probe, the outbox relay — is
  left to the ping.
- **Canary** — none: the test passes with the fix upstream too.
- **Upstream** — not filed: the owner's go. Ready to run:

  ```bash
  gh issue create --repo launchbadge/sqlx \
    --title "The release ping of a connection dropped mid-query has no timeout" \
    --body-file - <<'EOF'
  When a `PoolConnection` is dropped while a query is in flight (its future
  cancelled by a timeout), `return_to_pool` pings it before releasing it.
  Against a peer that stopped answering without closing the socket, the
  Postgres ping waits for `ReadyForQuery` forever, and the pool's permit is
  held for as long: a pool of one connection lends nothing more. Could the
  release ping be bounded (by `acquire_timeout`, or an option of its own), or
  a connection dropped mid-query be closed rather than pinged?
  EOF
  ```

- **When fixed** — `answered` drops its connection like any other, and the
  family above holds without change. An hour.
- **Ticket** —

  > **The release ping of a connection dropped mid-query has no timeout**
  >
  > When a `PoolConnection` is dropped while a query is in flight (its future
  > cancelled by a timeout), `return_to_pool` pings it before releasing it.
  > Against a peer that stopped answering without closing the socket, the
  > Postgres ping waits for `ReadyForQuery` forever, and the pool's permit is
  > held for as long: a pool of one connection lends nothing more. Could the
  > release ping be bounded (by `acquire_timeout`, or an option of its own), or
  > a connection dropped mid-query be closed rather than pinged?

## A connection being opened closes with the caller that asked for it

- **Seen** — 0.9.1, and `main` on 2026-12-31: `acquire` opens the connection in its caller's own
  future (`sqlx-core/src/pool/inner.rs:259-410`), and dropping that future drops the
  half-open connection. Read in the source, not run.
- **Effect** — under timeouts shorter than a dial, a cold pool never opens one: each caller dials,
  is cut, and leaves nothing to the next.
- **Our side** — our own pool opens it on a task that holds its place
  (`crates/nest-rs-database/src/pool.rs`, `lent_on`). SeaORM's driver runs on sqlx's pool and has
  the gap past the one connection its boot opens; `min_connections` above zero has a task of
  sqlx's open them apart from any caller.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — no code of ours changes. Minutes.
- **Ticket** —

  > **Dropping `Pool::acquire` while it connects loses the connection**
  >
  > `PoolInner::acquire` connects in its caller's future. Where callers time out sooner than a
  > connect takes (TCP, TLS and the login), each drops a half-open connection, and a pool with
  > none idle never gets one. Could the connect run on a task that holds the permit, its
  > connection going to the idle queue where nobody waits for it any more, as bb8 and HikariCP
  > do?

## A connection's options start from libpq's variables, and four cannot be unset

- **Seen** — 0.9.1: every constructor of `PgConnectOptions` reads the `PG*` variables
  (`sqlx-postgres/src/options/mod.rs:67-115`, `new_without_pgpass` included). Each has a
  setter that replaces it but `PGOPTIONS` (`options` appends), `PGHOSTADDR`
  (`hostaddr` takes an address, never none) and `PGSSLCERT` with `PGSSLKEY` (a
  certificate can be named, never dropped).
- **Effect** — a process carrying one of them would open the pool with it, whatever the
  URL says: settings before the pool's own, another address than the host's, where an
  `sslmode=disable` sends the password in plaintext, or a client certificate the URL does
  not name.
- **Our side** — `crates/nest-rs-database/src/engines/postgres.rs`: `options` sets every
  other one again from the URL, and `check` refuses the boot naming one of these.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — `options` starts from the empty constructor, and `check` goes with the
  engine's method. An hour.
- **Ticket** —

  > **A `PgConnectOptions` that reads no environment variable**
  >
  > An app whose configuration names its whole connection wants none of `PGHOST`,
  > `PGOPTIONS` or `PGSSLCERT` to change it. Most can be overridden with a setter, but
  > `PGOPTIONS`, `PGHOSTADDR`, `PGSSLCERT` and `PGSSLKEY` cannot be cleared. Would a
  > constructor reading no variable be welcome?

- **2026-12-24** — `signed_in`, in the same file, is what sets them again now, for the
  pool's connections and for a command's session.

## A statement refused with `26000` is sent again

- **Seen** — 0.9.1: outside a transaction, `run` sends a statement once more when the
  server refuses it with `26000`, or with `0A000` from `RevalidateCachedQuery`
  (`sqlx-postgres/src/connection/executor.rs:329-355`, `:560-572`), a simple query that
  prepared nothing included.
- **Effect** — none for a statement the server undoes whole. One that commits part of its
  work before it raises that code (`CALL`, a `DO` holding a `COMMIT`) does it twice.
  A migration outside a transaction whose first answer is that code is sent again too.
- **Our side** — `Statement::write` in `crates/nest-rs-database/src/statement.rs` says it
  takes neither.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — that sentence goes.
- **Ticket** —

  > **A simple query refused with SQLSTATE 26000 is executed twice**
  >
  > `check_stale_plan` retries on `26000` whether or not the statement was a prepared
  > one. For `raw_sql`, which prepares nothing, the retry can only repeat it: a procedure
  > that commits and then raises `26000` commits twice.

## A bound statement is prepared in one exchange and run in the next

- **Seen** — 0.9.1: `prepare` sends `Parse`, `Describe` and `Sync`, and reads their answer
  (`sqlx-postgres/src/connection/executor.rs:23-111`); `Bind` and `Execute` leave after it,
  with a `Sync` of their own (`:214-307`).
- **Effect** — behind a pooler in transaction mode, outside a transaction, the two may reach
  two of the server's connections: the statement is unknown to the second, or another
  client's unnamed one is bound in its place.
- **Our side** — `Lease::read` in `crates/nest-rs-database/src/lease.rs` runs such a read in
  a transaction of its own.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — `read` runs the statement alone, which saves two round trips. An hour.
- **Ticket** —

  > **Send `Parse`, `Bind` and `Execute` before one `Sync`**
  >
  > A query with arguments takes two round trips the first time, and between the two a pooler
  > in transaction mode may change the server connection, so the unnamed statement is gone or
  > is another client's. With `persistent(false)`, could the whole sequence be sent before a
  > single `Sync`, as libpq's `PQexecParams` does?

## A query with the statement cache off is not parsed again after a type lookup

- **Seen** — 0.9.1: with a cache of capacity 0, a persistent query gets the unnamed statement
  (`sqlx-postgres/src/connection/executor.rs:33-39`). Looking a custom type up destroys it,
  and only a query that is not persistent is parsed again (`:95-109`).
- **Effect** — a query answering a type sqlx does not know (`citext`) is refused with
  `26000`. The driver's own retry hides it outside a transaction; inside one, the transaction
  is lost.
- **Our side** — `.persistent(false)` behind a pooler, in
  `crates/nest-rs-database/src/engines/postgres.rs`.
- **Canary** — none: the `citext` column of `Tagged` in
  `crates/nest-rs-database/tests/e2e/lease.rs` holds our side, and passes with the fix too.
- **Upstream** — not filed.
- **When fixed** — `persistent` goes from the session. Minutes.
- **Ticket** —

  > **`statement_cache_capacity(0)` and a custom type: "unnamed prepared statement does not exist"**
  >
  > The re-parse added for #4305 runs when `!persistent`. A persistent query on a connection
  > whose cache is disabled uses the unnamed statement as well, and is not parsed again. The
  > condition could read `id == StatementId::UNNAMED`.

## A prepared statement is kept by its text alone

- **Seen** — 0.9.1: `get_or_prepare` answers the statement kept under a text, and compares no
  argument type (`sqlx-postgres/src/connection/executor.rs:187-189`).
- **Effect** — one text bound with values of another type is refused with `22P03` on the
  connections that prepared the first, and on no other; two types of one width would be read
  as each other.
- **Our side** — `Sql::bind` in `crates/nest-rs-database/src/sql.rs` writes each value's type
  beside its place.
- **Canary** — none: `a_value_of_another_type_is_another_statement` passes with the fix too.
- **Upstream** — not filed.
- **When fixed** — nothing has to change; `bind` may write `$n` alone again. An hour.
- **Ticket** —

  > **A prepared statement is reused for arguments of another type**
  >
  > The statement cache is keyed by the SQL text alone. `SELECT $1 + 1` bound with an `i32`,
  > then with an `i64` on the same connection, is refused with `22P03`, since the second
  > binds eight bytes to a parameter prepared as `int4`. Could the key hold the arguments'
  > types, or a statement whose types differ be prepared again?

## What the server answers a `COMMIT` is not handed on

- **Seen** — 0.9.1: PostgreSQL answers the `COMMIT` of a transaction that failed by undoing it, with
  the tag `ROLLBACK` and no error. Of a tag, `CommandComplete` hands out the count alone
  (`sqlx-postgres/src/message/command_complete.rs:23-33`), which is all `PgQueryResult` holds, and
  `commit` answers `Ok` (`sqlx-postgres/src/transaction.rs`).
- **Effect** — a caller that missed a failure, a statement it gave up on, is told that its writes
  were kept when none was.
- **Our side** — `Statement::commit` in `crates/nest-rs-database/src/statement.rs` sends
  `SAVEPOINT nestrs_commit; COMMIT` in one message: the savepoint is refused (`25P02`) where the
  transaction failed, and the `COMMIT` is then not run. `committed`, in
  `crates/nest-rs-database/src/engines/postgres.rs`, counts the commands completed, which
  `fetch_many` hands on before an error and `execute` drops.
- **Canary** — none: `a_commit_the_server_does_not_make_is_never_told_made`, in
  `crates/nest-rs-database/tests/e2e/lease.rs`, holds our side and passes with the fix too.
- **Upstream** — not filed.
- **When fixed** — the text is `COMMIT` again, and its tag is read. An hour.
- **Ticket** —

  > **`Transaction::commit` answers `Ok` when the server rolled back**
  >
  > PostgreSQL answers `COMMIT` with the command tag `ROLLBACK`, and no error, when an earlier
  > statement aborted the transaction. sqlx parses the tag for its row count and drops the rest, so
  > `commit()` answers `Ok(())` for a transaction that kept nothing, and no caller can tell. Could
  > `commit()` fail there, or `PgQueryResult` give access to the tag?

## The key Postgres gives a client to cancel with is private

- **Seen** — 0.9.1: a connection keeps its `process_id` and `secret_key`
  (`sqlx-postgres/src/connection/mod.rs:51`, `:56`, read in `establish.rs:118-119`), both
  private, and sends no `CancelRequest`.
- **Effect** — a statement is cancelled by a second session, which signs in. A role with
  no connection left, or a password renewed since, cannot: the connection is cut, and the
  server ends the statement by itself.
- **Our side** — `DirectDialer::cancel` in `crates/nest-rs-database/src/direct_dialer.rs`:
  `pg_cancel_backend` on the session's pid, asked only of the server that began when the
  session's did, since after a failover that pid is another's.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — `cancel` sends the request with the key, and signs in no more. `holds`
  still needs the pid. Half a day.
- **Ticket** —

  > **Cancel a running Postgres query**
  >
  > `PgConnection` holds the process id and the secret key of `BackendKeyData`, and gives
  > no access to them. A program that has to stop a long statement must open a second
  > session and call `pg_cancel_backend`, which needs a free connection and a password
  > still valid. Would a cancel token, usable from another task as libpq's `PQcancel` is,
  > be welcome?

## `close` does not wait for the server

- **Seen** — 0.9.1: Postgres's `close` sends `Terminate`, then shuts the socket
  (`sqlx-postgres/src/connection/mod.rs:187-197`). The server says that a statement failed
  before it has undone it.
- **Effect** — a process that closes and exits may be gone while the server still undoes
  its work and holds its locks.
- **Our side** — `Session::close` in `crates/nest-rs-orm/src/migrations/session.rs` pings
  first, for five seconds at most: the answer comes once nothing runs any more.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — the ping goes. Minutes.
- **Ticket** — none: libpq's `PQfinish` does the same. This entry says why the ping is
  there.

## A connection's socket has no keepalive, and no way to set one

- **Seen** — 0.9.1: `connect_tcp` sets `TCP_NODELAY` alone
  (`sqlx-core/src/net/socket/mod.rs:184-200`). `PgConnectOptions` has no option for the
  rest, and `PgConnection` gives no access to its socket.
- **Effect** — a statement with no bound of its own waits for ever for a server that
  vanished without closing the socket: a failover, a node lost.
- **Our side** — `DirectDialer::holds` in `crates/nest-rs-database/src/direct_dialer.rs`
  asks through a second connection whether the server still holds the session, and
  `Stop::gone` in `crates/nest-rs-orm/src/migrations/session.rs` asks it every minute.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — the keepalives are set where `signed_in` builds the options, and `gone`,
  `holds` and `Waits::answer` go. Half a day.
- **Ticket** —

  > **TCP keepalive options on `PgConnectOptions`**
  >
  > A `CREATE INDEX` can run for hours, so no timeout can bound it. When its server fails
  > over meanwhile, the client's socket is never closed and the query future never
  > resolves: sqlx sets no keepalive, and offers no way to set one. libpq has
  > `keepalives_idle`, `keepalives_interval`, `keepalives_count` and `tcp_user_timeout`.
  > Would the same options be welcome?
