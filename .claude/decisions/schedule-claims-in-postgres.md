# The schedule's occurrence lock claims in Postgres on the pool, within a budget of its own

Settled on 2026-12-10, by correctness, from contributor pull request #33:
`SeaOrmScheduleModule` binds the schedule port's `OccurrenceLock` to the app's
Postgres, sibling of `RedisScheduleModule`, so an app with no Redis fires a
`replicas = "one"` job once per occurrence. The claim is one statement on
`nestrs_schedule_claims`: an `INSERT … ON CONFLICT (token) DO UPDATE … WHERE`
the held row's hold ended, on the database's clock, pruning up to a hundred
lapsed claims under `FOR UPDATE SKIP LOCKED`.

**Chosen:**

- **The claim runs on the pool, outside every unit.** A claim commits at once,
  whatever the tick or the unit around its caller does; one joined to a
  transaction that rolls back would be claimed by no one and fired.
- **The lock gives an answer up on the client's side, after the pool's connect
  and statement budgets together.** It waits for a connection, then the
  answer, so its budget is their sum. A pool opened with no statement bound
  the lock can read is counted at the default bound, `15` seconds.
- **The budget is declared on the lock** (`SeaOrmOccurrenceLock::declared_budget`),
  netted under the scheduler's `LOCK_TIMEOUT`, and the refusal names the sum
  of the two settings.
- **The lock owns the connection it claims on** and marks one whose answer it
  gave up, or whose caller dropped it, `close_on_drop`: sqlx pings a connection
  dropped mid-statement before pooling it, with no bound
  (`.claude/upstream/sqlx.md`).
- **The boot's proof reads the role's `search_path` itself**, entry by entry as
  Postgres's reader does (`$user`, quoting, folding, an entry of digits), and
  refuses the first schema holding the table that withholds `USAGE`, alone or
  in front of another table of that name the role would resolve.
- **The proof refuses a read-only session** (`transaction_read_only`: a hot
  standby, a reader endpoint, `default_transaction_read_only`), naming the
  URL's variable: every claim writes.
- **A statement refused as `40001` or `40P01` is sent again** on the same
  connection, for as long as the budget lasts. A default isolation of
  `REPEATABLE READ` or `SERIALIZABLE` refuses a claim losing a race to a row
  committed after its snapshot, and its prune locking a lapsed row another
  claim deleted and committed meanwhile (`40001`); `40P01` is a deadlock
  Postgres broke, at any isolation. Each refusal rolled back, and each means
  another transaction committed, so asking again makes progress; a fresh
  snapshot can still meet another refusal behind a peer's claim in flight, so
  one retry is not enough (shown by the e2e prune race). A statement given up,
  or failing any other way, is never sent again.
- **At most four overrun questions in flight per lock** (`IN_FLIGHT`), a wait
  for a slot counted in its wait for a connection: the scheduler asks up to a
  hundred at once, each of which held a connection of the app's pool. The claim
  and the boot's proof take no slot: the scheduler asks its overrun questions
  before the claim, and a FIFO cap shared with them made the claim wait behind a
  hundred questions. A question given up before it was sent says which wait it
  gave up in; a slot that came late, then no connection in what was left, says
  both waits and counts no pool timeout, unless the runtime stalled until the
  pool's own timeout had passed too: the pool then waited its whole budget, and
  its answer is read first. A slot given within a millisecond of the ask is one
  free at it (`SHORTEST_SLOT_WAIT`): the lock's deadline and sqlx's acquire
  timeout would otherwise fall within one tick of tokio's millisecond timers and
  race for the one refusal.
- **A statement waits to be sent for the pool's connection budget, from the
  ask** (2026-12-15, by correctness): a slot, then a connection, inside the
  lock's budget. A connection wait given the pool's whole budget ends on the
  pool's acquire timeout alone, `GivenUp::NoConnection`: said once as never
  sent, counted once in `db.client.connection.timeouts`, and the proof refuses
  it as `ClaimsTableError::Unsent`. The lock's own deadline ends only the wait
  of a question that queued for a slot.
- **`nest_rs::seaorm::ScheduleClaimsMigration` stays at the crate's root**,
  beside the binding, as the schedule's other public items are; the outbox's
  `nest_rs::seaorm::queue::OutboxMigration`, under a `queue` module, is the
  outlier, left as it stands until a major moves it.

**Refused:**

- **Trusting `statement_timeout` to bound the wait.** Postgres cancels a
  statement still running; an answer it sent that never arrives (a failover, a
  dropped NAT entry) would hold the claim to the scheduler's fifty-second net.
- **Refusing at boot a pool with no statement bound.** An app's own pool is
  legitimate, and a role's setting may bound it all the same; it is counted at
  the default instead.
- **The budget declared on the pool.** A guard's net (18 s) reaches the pool
  too, and the pool's two defaults together, 25 s, would fail every app running
  the authentication guard, though each budget alone passes it.
- **An `after_release` hook closing what was given up.** sqlx pings after it
  all the same, so the permit would still wait on the ping.
- **`to_regclass` alone as the proof.** It resolves past a schema closed to the
  role, so a role would claim in another table of that name than the one its
  peers read.
- **One retry.** It was the first design: under `REPEATABLE READ` the retry
  meets a second `40001` behind a peer's claim in flight, so a loser logs a
  skip, and under `SERIALIZABLE` an occurrence can fire nowhere.
- **One cap over every statement.** The claim queued behind the overrun
  questions the scheduler asks first, and a burst starved it.
- **sea-orm's sentence for a wait the pool ended itself** (2026-12-15). Beside
  the lock's own it made two sentences for one cause, a timer choosing between
  them, the lock's uncounted.
- **One never-sent sentence carrying the sum of the budgets.** False when the
  pool's own wait ended it, at the connection budget.
- **Asking the pool again past its own wait**, so that only the lock's timer
  ends it: it overrides the operator's connection budget.
- **Blaming the longer of a late slot's two waits.** A threshold nothing names:
  the sentence states both durations instead.
- **A timer of the lock's on every connection wait**, whatever the slot's. It
  races the pool's for the one refusal.
- **A second full connection budget after a late slot**, the lock arming no
  timer at all. A question would wait up to twice the connection budget to be
  sent, which can pass the sum the lock declares under the scheduler's net.
- **Retrying past the budget.** The budget is what the scheduler's net holds
  the lock to; a refusal at its end skips that occurrence aloud, the port's
  promise.

**Limits:**

- Every other statement dropped mid-flight on the pool — a unit cut at its
  deadline, the boot's catalog read (`unique_key.rs`), the health probe, the
  outbox relay — is still left to sqlx's unbounded release ping, until the
  ticket in `.claude/upstream/sqlx.md` is filed and fixed.
- `SeaOrmOutbox::arm` proves its table by `to_regclass` alone: no grants, no
  closed schema, no read-only session read.
- No contract kit ships for occurrence locks: each binding's e2e suite proves
  the port's contract on its own.
- Never run under the `postgres-mutual-tls` dev container: the lock adds no
  connection of its own, so it inherits the pool's client certificate, unproved.

Reopened if sqlx bounds its release ping, or a third lock binding arrives (the
contract kit, at the third occurrence).
