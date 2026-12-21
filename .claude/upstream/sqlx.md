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
