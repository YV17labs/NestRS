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
unit whose body never saw that commit answered is in doubt: the one driver
answer that replaces a failure. Once it is answered, the block answers it by its unit's
deadline, what it held running on: a body that ends on it succeeds, where a cut there
would have its job run again over what it committed. Its commit counts as seen only where
what it held ended by then: a body cut at that deadline by what follows the block, or runs
beside it, is in doubt. A body that gives up on its block
by a timer of its own is told nothing, and stays in doubt. The driver says
one doubt in one line: the commit's own, or the unit's where the body was cut first,
which a commit lost after that still follows with its own, holding the cause.

A `COMMIT` that ended badly is in doubt too, unless Postgres answered an `ERROR`,
which undid it: it never undoes what it committed. A lost connection tells
nothing, nor does a session or a server ending (`FATAL`, `PANIC`), a cancel
(`57014`), which Postgres may say once the commit is made, or what a pooler says
of the server it lost (`08`, `58`): 47 units of 6,408 over a Postgres 18.6
restarted under load were told a code, their rows there. sqlx says neither what the
server completed nor whether a statement wrote, so a transaction that only read is told
in doubt as well. What waited for a commit in doubt is not run, since it would announce a fact nothing vouches for, and the
line telling the doubt counts it.

**Refused:**

- **The net in `run_unit`.** The port sees one future per settle and cannot
  tell a commit still waiting from after-commit work still running, so a net
  there would call a slow listener in doubt. The driver, which sees both, owns
  the net; the port bounds only a failed unit's settle, by its deadline, since
  a failure stands unless the driver answers it in doubt.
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
