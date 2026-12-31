# A request's default deadline sits above every wait under it and inside the shutdown window

Settled on 2026-10-11, when the HTTP edge's default request timeout moved from
30 to 20 seconds so it would fit the shutdown window (20 s): with the old
default, a request admitted just before a stop ran inside its own budget and was
cut unanswered by the window. Correctness decided: a default the framework ships
holds its own guarantees.

The order every default keeps, from the inside out:

1. **Budgets** — what one call to a backend may take: Redis's command budget
   (10 s), the Postgres statement bound and the storage operation (15 s each), a
   social login's three provider calls (5 s each).
2. **Nets** — what a port waits before it calls its backend unable to answer:
   the authentication guard's `AUTHENTICATE_TIMEOUT`, the throttler's
   `HIT_TIMEOUT`, the queue port's `BACKEND_TIMEOUT` — **18 seconds**, above
   every budget under them, so an outage is reported with its own cause.
3. **The request deadline** — 20 seconds, counted from the request's arrival.
   What a request waits on under it gives up strictly before it: the deadline
   starts first, so at equal values it always answers in that wait's place,
   with a `503` naming nothing.
   - A net, or the hung backend it is built to name is never heard on HTTP.
   - The body-read gap — 10 seconds, half the deadline — or a body that stops
     arriving is told `503` with a `Retry-After`, an invitation to retry, where
     RFC 9110 §15.5.9 names `408`. Half rather than just under: the gap counts
     from a wait on the body, so a stall is answered `408` only when it starts
     before the deadline less the gap — in the request's first half.
4. **The shutdown window** — 20 seconds, the request deadline at most, then the
   hooks and the flush inside Kubernetes' 30-second grace period. A deployment
   whose request timeout outlasts its window, or has none, is told at boot with
   one `warn`; it is not refused, since a long-running route may accept the cut
   knowingly.

**Refused:**

- **Nets left at 20 seconds, equal to the request deadline.** Read above: equal
  is not below when one clock starts first.
- **A wider window (21 s, the request deadline 21 s, the nets 20 s).** It keeps
  every value but one, and leaves half a second between the way down and the
  grace period, where a pod is killed without a word.
- **Lower budgets under 15-second nets.** It moves four crates' defaults —
  Redis, Postgres, storage, the OAuth client — to keep three constants round.
- **Nets at twice the Redis budget, as a margin for a deployment that raised
  it.** The boot already refuses a budget at or past each net it reaches;
  the room left (8 s over the 10 s default) is what the order allows.
- **The body-read gap at the head deadline's 30 seconds.** Past the request
  deadline it never fired: at the defaults every stalled body was answered the
  deadline's `503`.
- **Refusing a request timeout past the window at boot.** A deployment serving
  long uploads with the budget off is a legitimate one; the fact supports a
  `warn`, not a refusal (`container.md`, *Discovery*).

## 2026-10-12 — a body-read gap at or past the request deadline is told at boot

The order above held only the defaults: a deployment that set the body-read gap
at or past its request deadline was answered the deadline's `503` for every
stalled body, `408` never, and nothing said why. The boot now files one `warn`
naming both values, beside the one for a deadline past the window, when the
transport is built. A warning, not a refusal, for the reason the window's warn
gives: the request is still bounded, and the fact supports no more. With the
deadline off the gap is the one bound on a body, and nothing is said.

## 2026-10-15 — a WebSocket message and an MCP operation take the request deadline's place

A socket answers one message at a time, and an MCP operation answered on an
event stream leaves its response head at once, so the request deadline reaches
neither: a handler that never answered held its socket for the connection's
four hours, or ran its tool until the client gave up. Each now has a deadline
of its own at the request deadline's rung — `WsConfig::message_timeout` and
`McpConfig::operation_timeout`, 20 seconds — above every net a handler waits
under and inside the window, and a deployment that sets one past the window, or
off, is told at boot as the request deadline's is. A `2026-07-28` stateless MCP
request holds its head until the first message, so the request deadline already
answered it; the operation deadline is the bound for every other shape.

Two members of the family have none yet. A GraphQL operation over the
graphql-ws socket is bounded in count, not in time. A gateway's connect and
disconnect hooks (`ws.connect`, `ws.disconnect`) are awaited unbounded, and a
stalled `on_connect` holds its socket before the read loop, the lifetime
ceiling and the shutdown signal are armed. Closing that gap takes a deadline in
the same set, read off the units (`<PREFIX>_WS__CONNECT_TIMEOUT_SECS`,
`<PREFIX>_WS__DISCONNECT_TIMEOUT_SECS`), or `message_timeout` extended to the
hooks, a hook past it handled as a hook that failed: `1011` for a connect, an
`error` line for a disconnect.

## 2026-10-15 — a deadline cuts a unit's body, and its commit has a net of its own past it

A deadline that wrapped a whole unit could land during `COMMIT` or its
after-commit work: a queue attempt whose write had landed was retried as a
timeout and its events emitted twice, and a request whose write had landed was
answered `503` with `Retry-After`, an invitation to send it again. Each edge
now cuts only the body it hands `run_unit` — HTTP's handler through the
`RequestDeadline` the edge hands its unit layer — so a timeout says nothing
committed. Correctness decided.

The commit runs past the deadline on the driver's task, so it sits on a rung of
its own, **after** the deadline rather than under it: the **settle net**, which
the driver declares (`UnitOfWork::settle_net`) as its statement budget plus a
second — 16 seconds over SeaORM's default. It fires only on a database that
stopped bounding its own statements, and a commit past it is *in doubt*
(`Unhonoured::IN_DOUBT`): never retried, a request answered `500` without
`Retry-After`. An edge timer wrapping a unit waits that net past the deadline,
so a request whose commit hangs can outlive the shutdown window; the transport
then drops its future, and the commit, on the driver's task, is drained by the
driver's close within the hooks' budget.

An atomic block of its own on a pool unit — a non-transactional job or tick, a
safe route — commits inside the body, so the cut could land on its `COMMIT`.
It too commits on the driver's task, which then runs what it held, and a failed
unit whose body never saw that commit answered is in doubt; who tells it, and what an
answered one does, is the entry of 2026-12-30. One doubt is said in one line: the
commit's own, or the unit's where the body was cut first,
which a commit lost after that still follows with its own, holding the cause.

Over SeaORM, a `COMMIT` that ended badly is in doubt too, unless Postgres answered
an `ERROR`, which undid it: it never undoes what it committed. A lost connection
tells nothing, nor does a session or a server ending (`FATAL`, `PANIC`), a cancel
(`57014`), which Postgres may say once the commit is made, or what a pooler says
of the server it lost (`08`, `58`). sqlx does not say which commands the server
completed, by which our own pool judges the same commit
(`the-orm-opens-its-own-pool.md`), nor can a statement's text prove that it writes
nothing: a transaction that only read is told in doubt as well. What waited for a commit in doubt is not run,
since it would announce a fact nothing vouches for, and the line telling the
doubt counts it.

**Refused:**

- **The net in `run_unit`.** The port sees one future per settle and cannot
  tell a commit still waiting from after-commit work still running, so a net
  there would call a slow listener in doubt. The driver, which sees both, owns
  the net; the port bounds only a failed unit's settle, by its deadline, since
  a failure stands, but over a commit its body was not told of.
- **A boot `Net` for the settle.** It would be a budget plus a second by
  construction, and a `Net` is declared before the config that sizes it is
  read.
- **Cancelling a statement the cut body left running.** sqlx 0.9 keeps a
  connection's backend process id private and sea-orm 2 exposes no connection
  behind a transaction, so a `pg_cancel_backend` needs a round trip per unit to
  learn it. The edge answers at its deadline without it, and the statement
  budget bounds how long the rollback waits for the statement.

## 2026-11-05 — a gateway's hooks have their deadlines

The 2026-10-15 entry's second gap closed as it proposed: `WsConfig::connect_timeout` and `disconnect_timeout`, on `message_timeout`'s range and default, read from `<PREFIX>_WS__CONNECT_TIMEOUT_SECS` and `<PREFIX>_WS__DISCONNECT_TIMEOUT_SECS`. A connect hook past it closes its socket unserved with `1011`; a disconnect hook past it is rolled back and the close goes on. A GraphQL operation over the graphql-ws socket is still bounded in count, not in time.

## 2026-12-30 — what was committed and not told is never made again

A policy's timeout, a job's and a request's cut a caller while its atomic block
committed on the pool, or once it had: the first wrote twice under a retry and
answered `Ok`, the second wrote once per attempt when a listener was slow.
Correctness decided, for whatever runs a call again:

| The time runs out | What stands | An attempt under a policy | A `transactional = false` job |
|---|---|---|---|
| before the `COMMIT` is sent | nothing | sent again, within its retries | retried |
| while it is unanswered | nobody knows | `ResilienceError::InDoubt` | dead-lettered, `outcome="in_doubt"` |
| once answered, what the block held still running, the caller ending on its block | the writes | its own `Ok` | succeeds |
| the same, the caller going on past its block, or running a call beside it | the writes | `ResilienceError::InDoubt` | dead-lettered, `outcome="in_doubt"` |

- **Who waits for a commit holds a value that says, dropped, that it was not told**
  (`UnseenCommit`). It counts on the thread, and whoever polls some work compares the
  count around that poll or that drop: the cut and its telling are in one poll, so the
  count is exact for that work and for nothing beside it. An attempt that commits
  nothing pays two reads of a thread's cell a poll.
- **The port reads it, in `run_unit`**, never a driver: one reading for every driver,
  which sees a unit opened inside another.
- **The block answers as its caller's time ends, never at its commit**: a caller still
  reads the effects of what it emitted while it has time to. The policy polls an
  attempt past its bound once more, for that alone.
- **A body that gives up on its block by itself is in doubt**, though the `COMMIT` was
  answered: nothing told it. So is one whose block its last poll does not reach.
- **A commit its caller saw answered with time left never forbids a retry**: `idempotent`
  is the developer's word, written for a method that writes on the pool, then calls a
  partner, or beside it. A block answered as its caller's time ended leaves the doubt:
  what cuts the caller next is that same end.
- **A block that left nothing to make twice leaves no doubt**: over our own pool, which
  knows what it sent, one that only read and held no work is worth another run. Held work
  counts as a write does: its listeners would run twice. Over both, so is one that can only
  roll back, whatever it wrote.
- **The policy's last poll adds an answer and never takes the cut away**: Tokio's timers
  wait too once a call spent its task's budget, so the first poll's timeout stands.
- **A run dropped past its unit's deadline is read once more for its breaker**, and what
  is answered in that read alone is left unseen: nobody hears it.

**Refused:**

- **A count of the unit's commits, read around each attempt.** The settle lowers it the
  instant the commit is answered, after the cut and before the retry reads it; a
  sibling's commit hides one's own; a unit opened inside has a count of its own.
- **A timeout waiting for the commit's own bound**: up to 16 seconds past it over
  SeaORM, 31 over our own pool, and still nothing told where the answer is lost.
- **Never retrying an attempt that committed anything**: `idempotent` would say nothing.
- **The attempt's bound as the ambient deadline**: every attempt would pay for it, where
  one more poll costs nothing until a timeout.
- **An `error` line filed as the value is dropped**: one for each client gone during a
  commit, which nobody will replay.

**Limit, named:** a SeaORM write alone on the pool, cut in flight, is sent again: sea-orm
takes the connection and sends in one call, so a value held there would call in doubt a
write that waited for a connection. A transaction the caller opens itself, over sea-orm's
`begin()`, is the same cut in its `COMMIT`: the framework never holds it, and `atomic` is
the one that tells. Our own ORM hands an app no transaction to open. Over it, a read whose
SQL does not show that it writes, of a view calling a function that inserts or of a table
whose row policy does, is taken for a read: cut in its `COMMIT`, it is sent again. A commit
made by a task the body spawned is told by that task's unit alone, or by the error it hands
back.

Held by `an_attempt_its_timeout_cuts_is_sent_again_only_where_no_commit_was` and
`a_block_answers_as_its_units_time_ends_while_what_it_held_runs` over both drivers,
`a_job_cut_over_what_its_block_committed_is_never_run_again` and
`a_job_whose_listener_outlives_its_timeout_is_not_retried` for a job over each,
`an_attempt_whose_block_left_nothing_is_sent_again` over our own pool,
`a_call_that_never_waits_is_given_up_at_its_bound` for the last poll, and
`a_failure_stands_unless_its_body_left_a_commit_in_doubt` for the port.
