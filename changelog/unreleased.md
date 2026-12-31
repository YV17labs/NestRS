# Changelog — unreleased

Every line is indexed in [CHANGELOG.md](../CHANGELOG.md).

## [Unreleased]

What is below holds breaks: compatibility with a published release no longer
holds a better design back, and the release holding a break is a major
(`.claude/decisions/semver.md`, 2026-11-25). It is numbered when it is cut, and
[Upgrading to the unreleased changes](https://nestrs.dev/main/upgrading-unreleased/)
is the order to take its breaks in.

### Added

#### Storage — one `Put` describes an upload, its user metadata read back by `head`

- **`nest_rs::storage::Put`** is what an upload stores beside its bytes: its
  content type and, through `Put::with_user_metadata`, name/value pairs stored
  as the object's user metadata (S3's `x-amz-meta-<name>`), under each name
  lowercased. It is the one value `put_bytes`, `put_stream` and `presign_put`
  take, refused at the call when the store would not hold it as written.
- **`ObjectMetadata::user_metadata`**, which `Storage::head` fills, reads them
  back, each value as the store answers it: an uploader tags a file (the
  environment it belongs to, the tenant that sent it) without encoding it into
  the key. ([Tagging an upload with user metadata](https://nestrs.dev/main/storage/#tagging-an-upload-with-user-metadata))

- **`Put::with_cache_control`** stores an object under the `Cache-Control` its
  store then serves it with, through all three calls, and
  `ObjectMetadata::cache_control` reads it back: a rendition served from a
  bucket is kept by the browser with no proxy adding the header. A presigned
  `PUT` signs it, `public, max-age=31536000, immutable` included, and refuses
  one holding a comma no space follows. (#186)
  ([Naming a cache policy](https://nestrs.dev/main/storage/#naming-a-cache-policy))

Thanks to HatemSaadallah, whose pull request (#31) brought user metadata stored
beside an object and read back by `head`.

#### Data — a keyed upsert, a scoped bulk patch, and a refused value told apart

- **`Repo::upsert_unscoped(active, key)`** writes a projection keyed by a
  natural key in one statement, `INSERT … ON CONFLICT (key) DO UPDATE …
  RETURNING`: a redelivered job or a re-imported file lands on the row it
  wrote the first time, overwriting the columns its caller set, and answers
  `Upsertion::New` or `Upsertion::Updated`. Same bar as `insert_unscoped`; it
  needs PostgreSQL 18.
  ([Inserting under a unique key](https://nestrs.dev/main/seaorm/#inserting-under-a-unique-key))
- **`Repo::update_many(patch, condition)`** sets a patch on every row a
  condition matches under the `Update` scope and its `.fields`, in one
  `UPDATE`, and answers how many rows it touched.
  ([Querying through Repo](https://nestrs.dev/main/seaorm/#querying-through-repo))
- **`RepoError::Rejected`** names a value the server refused — a data
  exception (SQLSTATE class `22`), a `NOT NULL` (`23502`) or a `CHECK`
  (`23514`) — which `RepoError::Other` carried, so a service matches it on its
  constraint and answers a `422` of its own; every edge still answers it `500`.
  ([When the database refuses](https://nestrs.dev/main/seaorm/#when-the-database-refuses))
  **Breaking** for a `match` reading such a failure as `Other`: match
  `Rejected` (upgrading, step 15).

#### Resilience — a named policy around every call to a dependency

`cargo add nest-rs --features resilience` brings `nest_rs::resilience`: a
`ResiliencePolicy<I>` per dependency an app calls, named by an `#[instance]`
marker and built by `ResilienceModule<I>`, which the module whose provider
injects it imports bare (`<PREFIX>_RESILIENCE__<INSTANCE>__*`, or
`ResilienceModule::for_root((Marker, ResilienceConfig { .. }))` to pin a base).
Every module importing one instance shares its one policy, so one breaker counts
the failures of every caller. ([Resilience](https://nestrs.dev/main/resilience/))

- **`#[resilient]` runs the method making the call under its policy**, with no
  closure to write: `#[resilient(carrier)]` sends the call once,
  `#[resilient(carrier, idempotent)]` again after a failure or a timeout. It
  takes nine keys after the field — `idempotent`, `timeout` and `retries` (a
  method pins its own, `retries` beside `idempotent`), `retry_if`,
  `retry_ok_if`, `record_if`, `fallback`, `fallback_if` and `cancel`, each
  described below — and every other setting is the policy's: a key naming one,
  before the field or after it, is refused naming its variable and its field,
  and a value of the wrong shape is one error at the value. The field it names
  is the method's `#[inject]` of the policy, so the boot still refuses a missing
  `ResilienceModule<I>`. The method answers `Result<T, ResilienceError<E>>`,
  read by its type, and its body is written as the undecorated method's,
  answering `Result<T, E>` with every coercion that method makes, sent once or
  again. It goes on any host but a WebSocket connection hook, which answers
  `()` and calls a decorated method instead: a provider, a struct built by
  hand, a native `async fn` in a trait impl, a route, a GraphQL query,
  mutation, field resolver or entity, a socket message, an MCP tool, prompt,
  resource or listing, a queue job, a scheduled tick, a listener, a health
  indicator or a lifecycle hook, each taking every key; on an `#[sse]` route or
  a `#[subscription]` it runs the call opening the stream. On a GraphQL
  operation it stays on the developer's method, as every attribute
  `#[operations]` does not consume does, under any name and any `#[cfg_attr]`,
  and the operation spells its `Result<…>` out. A misuse of the
  decorator is a compile error saying what to write: a predicate that is a
  literal is one error in the key's sentence at the value; one that is a
  constant, a function's path of another arity or a closure typed otherwise is
  one too, its note offering the closure form for a method of `self`
  (`|error| self.is_transient(error)`); and a predicate closure
  taking no argument or several, or written `async`, is refused at the closure.
  The list's first entry is the field, whatever its name, one of a key that takes
  a value included (`#[resilient(fallback)]`): a field named `idempotent` is told
  from the key by the key after it (`#[resilient(idempotent, idempotent)]`) and is
  renamed where the method is not, one named as a setting of the policy's is
  renamed, and a comma missing after the field is refused. The field is read by
  its name, so a tuple struct's position and a call in its
  place are refused saying a named field is read; a `fallback` given type
  arguments or written as a call is refused saying to name the method alone; a
  second `#[resilient]` is refused as written twice, under whatever name it is
  imported by, in a `#[cfg_attr]` or with a `#[tracing::instrument]` between
  the two; a `#[tracing::instrument]` written above it, which wraps the body in
  a future answering the method's type, is refused at the instrument saying to
  write it below, where one span covers the whole run; a `fn` that is not
  `async`, a `const fn` included, a free function, and an answer that is an
  `impl Trait` whole are refused; and a fallback pattern binding `mut` is one
  error. A refused method is its refusals, which stand in its body's place, so
  no error of rustc's joins them. An `impl Trait` inside the answer —
  `Result<impl Stream<Item = u32>, ResilienceError<E>>` on a `#[subscription]` —
  is inferred from the body, as for the undecorated method.
  Some kinds stay rustc's own: a predicate closure whose body answers no `bool`
  (`E0308`, at the body); a name `self` lacks, as the field (`E0609`, a trait's
  default body included) or the fallback (`E0599`, a function of `Self` taking
  no `self` included); a getter named as the field, or a predicate written
  `self.method` (`E0615`); a fallback whose type parameters its signature leaves
  open (`E0283`); a fallback taking other arguments than the method's
  (`E0308` at the key, `E0061` at the fallback's name); and a body consuming an
  argument the attempts lend it (`E0507` under `idempotent`, `E0382` under a
  `fallback`) or consuming or changing one `record_if` reads (`E0505`, `E0502`,
  `E0500`). A non-`Sync` argument the attempts lend is refused where the
  method's future must be `Send`, in rustc's words too: under `idempotent` as
  `E0277`, a note pointing at the key, and under a `record_if` naming an
  argument or a `fallback` alone as a future that is not `Send`, naming no key. An error that is no
  `std::error::Error` is refused saying to give the method one, as a
  `thiserror` derive does, and to hold `anyhow::Error` or a boxed error in a
  type of the app's own that is one. A parameter under a `#[cfg]` is handed to
  the fallback under that condition, the fallback declaring it under the same.
  The `debug` lines of a decorated run name its `host` and `method`. One run,
  compiled once, serves every policy and every call: a decorated method
  compiles only its own call and what its keys read of the answer. A run holds
  the call once: a
  release build holds each attempt's future where the run is, whatever its
  size, and the closure there too, so a call answering at once outside a
  transaction allocates nothing but the cancellation token it takes: a
  decorated method takes one only where its `cancel` names it, a closure only
  through `run_cancellable` or `run_idempotent_cancellable`, and each allocates
  nothing without; `run` and `run_idempotent` take a closure of no argument;
  `ResilienceMiddleware` makes none. A call waiting for a slot of the bulkhead
  or a token of the rate allocates that wait once, and a refusal its problem
  once, which the error's clones share. Past tokio's threshold for a spawned future,
  16 KiB, a call sent once boxes its closure with the future it makes, its run
  still reserving the larger of their sizes, and a debug build boxes both
  whatever their size, so a body holding a large buffer
  runs on the worker's stack its undecorated method runs on. A fallback's
  future is held as an attempt's is: in place in a release build, boxed in a
  debug build. clippy's `large_futures` says nothing of a decorated method's own
  `.await`s, whichever of its futures is large; a caller awaiting a method whose
  future is large is still told, at its own `.await`. A run lets its closure and its attempt's timer go as it answers.
  `nest_rs::prelude` brings it beside the `resilience` feature, and `run` and
  `run_idempotent` stay for a call that is not a whole method.
- **An `Err` is read by the class it carries**, a key left out reading it:
  nearest first, its own `ToProblem`, a `Problem` in its chain, then, under the
  `reqwest` feature, a reqwest error's status. One of the statuses a retry may
  cure — `408`, `429`, `500`, `502`, `503`, `504`, and what RFC 9110 has a
  client read as a server's error — is a failure, sent again under
  `idempotent` after the wait asked; any other status is the dependency's
  answer, counted nowhere and sent once, so a burst of requests for missing
  pages opens no breaker. Another policy's refusal unsent and a header `http`
  refused sent the dependency nothing and count nowhere either, so a client's
  input reaching a header opens no breaker; an `Err` saying no class stays a
  failure, and nothing is read on a call that answers. The rule whole:
  [what counts as a failure](https://nestrs.dev/main/resilience/#what-counts-as-a-failure).
- **Classifying an answer, key by key.** A key written decides its axis alone,
  whatever the class, but for a database commit in doubt in the `Err`'s chain, which
  nothing sends again: the call could write twice. `retry_if = F` (`Fn(&E) -> bool`) says which `Err` is sent again, an
  `Err` it refuses ending the run, and `retry_ok_if = F` (`Fn(&T) -> bool`)
  which `Ok` is — a dependency answering "not ready yet" as a success — the
  last `Ok` answering once the retries are spent, both beside `idempotent`
  alone; `record_if = F` (`Fn(&E) -> bool`) says which `Err` is a failure in
  the breaker, and nothing of the retry. An `Err` `record_if` refuses is the
  dependency's answer, a declined card or a missing
  record: counted as neither a failure nor a success, it leaves a closed
  breaker's window as it was and a probe's turn to the next call, with no
  line, no transition and no event, a half-open breaker staying half-open
  until an `Ok` or a counted `Err`. A timeout and a
  panic are failures no predicate reads, and a timeout is sent again by an
  `idempotent` method as its retries allow, but for [a call inside an attempt
  of its own policy](https://nestrs.dev/main/resilience/#a-call-inside-an-attempt-of-its-own-policy) that may still be sent again. A predicate is a function's path or a closure,
  reading `self` and the arguments by reference. A `retry_if`, `retry_ok_if`
  or `record_if` that panics fails its attempt as a panic in the body does, and
  so does the error's own `ToProblem` read for a class or a wait; a
  `fallback_if`, the class read in its place, or a fallback that panics, asked
  once the run is over, unwinds from the method and fails nothing more. A method declaring `idempotent`, a
  `fallback` or a `record_if` naming an argument — read by its tokens, a
  macro's arguments and a format string's captures included — lends its
  arguments to each attempt, so its future is `Send` only where each argument
  it takes by value is `Sync` — under such a `record_if` alone, each its body
  only reads; one run once under none of them, a `record_if` naming no argument
  included, owns, in its one attempt, the arguments its body names. Every method drops its
  arguments as the undecorated one does, last declared first, however its run ends, but
  for a method run once. Under none of the three keys, what its body leaves unnamed
  drops after the attempt, and an argument it names under a leading `_` drops with
  the attempt, after the others. Under a `record_if` naming an argument and no
  `fallback`, an argument the body consumes is the attempt's own: one it has not consumed when the attempt ends
  drops with it, ahead of the arguments the body only reads and in the order the body
  first names them, which a body opening on `let _ = (&out, &held);` sets last declared
  first. Below a `#[tracing::instrument]`, whose future takes them in the order the
  expansion first names them, they drop last declared first too, under every key: a
  method whose attempts borrow them opens on that statement itself. A body keeps its crate's edition for what its tail expression leaves. An answer
  counts in the breaker only in the phase its attempt was let through in: one sent before
  the breaker opened counts nowhere once it has closed again, by its probes or
  by `close_breaker()`.
- **An inner policy's refusal unsent is no failure of the policy around it.**
  One (`Open`, `Full`, `Limited`) of a run that sent its call nothing, carried
  by the `Err` of an enclosing decorated method, sent that method's dependency
  nothing ([what counts as a failure](https://nestrs.dev/main/resilience/#what-counts-as-a-failure)):
  with its keys left out it is
  counted in neither direction and sent once, whatever `Retry-After` it holds,
  its fallback still answering and its client still answered its `503` and its
  wait; keys taking it send it again after the first `Retry-After` said, its
  error's own before the refusal's, and not at all past `BACKOFF_CEILING_MS`. The `TimedOut` of the inner policy's own bound
  stays a failure, sent again. A refusal of the same policy passed on counts
  nowhere too — a probe passing on the `Open` a call it made met beside it hands
  its turn on — but a nested call whose failure was sent again, then refused
  or answered by an `Err` that sent nothing, still fails its attempt
  ([a call inside an attempt of its own policy](https://nestrs.dev/main/resilience/#a-call-inside-an-attempt-of-its-own-policy)).
  An attempt the enclosing policy's timeout cuts counts
  as a timeout in its own breaker, which so times its dependency out at its tightest
  caller's bound. A call made inside an attempt of its own policy — a decorated
  method calling another of its policy, directly or through a call under another,
  or a request a client under that policy's `ResilienceMiddleware` sends there —
  is a call that attempt makes, sharing its slot, its turn of the breaker and its
  token and counting in it as [its section](https://nestrs.dev/main/resilience/#a-call-inside-an-attempt-of-its-own-policy) states, so
  `CONCURRENCY` and `RATE_LIMIT` bound the calls an attempt fans out as they bound
  calls made alone and the attempt counts once. The method's error
  owns what it says (`'static`), one borrowing an argument being rustc's lifetime
  error at the answer.
- **A fallback answers in place of the error a run ends on.**
  `fallback = method` names an `async fn` of `Self`, handed the decorated
  method's arguments, in order, then the error by value
  (`ResilienceError<E>`), and answering what the method answers. The policy's
  refusals — a timeout, an open breaker, a full bulkhead, a reached rate limit —
  and the call's own error from its last attempt reach it, the latter as its
  [class says](https://nestrs.dev/main/resilience/#what-counts-as-a-failure);
  `fallback_if = F`
  (`Fn(&ResilienceError<E>) -> bool`) written decides
  which reach it alone. An error kept from it is the method's answer, as is an
  `Err` the fallback answers. It
  runs once the run is over, under no policy — no timeout, no retry, counted
  in no breaker — and on an edge has no time past its unit's deadline: one that waits
  is cut with it; where the attempt given up at that deadline had sent a statement in
  its unit's transaction, its savepoint's rollback comes first and the fallback is never
  asked, so one that answers at once answers for the unit only where no rollback is sent. Every
  attempt lends the arguments it is handed next, so the method binds each to a
  plain name, none `mut`, takes no `&mut`, and clones what an attempt consumes;
  a handler taking an extractor apart in its signature (`Path(id): Path<u32>`)
  names it instead (`id: Path<u32>`) and takes it apart in its body.
- **`cancel = token` hands the body its attempt's `CancellationToken`**, made
  only for a body that names it: a
  local of the body and never a parameter, cancelled when the policy gives the
  attempt up at its timeout or its unit's deadline, so work the body handed to
  another task stops with it; a name one of the method's arguments already
  binds is refused, as is an argument bound by a macro's pattern, whose names
  no attribute reads.
- **A savepoint per attempt.** Inside a unit of work holding a transaction, on
  any data driver, each attempt of a method declaring `idempotent` or a
  `fallback` runs in a savepoint of it: what the body writes is kept only when that attempt answers
  `Ok`, and rolled back otherwise — an `Ok` sent again included — so an
  attempt leaves no write for the next to repeat, nor beside what the method
  answers, nor under what its fallback writes. A statement of the unit issued
  beside the method waits until the savepoint settles; a method's future
  dropped mid-attempt, once its savepoint was answered, leaves what holds that
  savepoint unable to commit — its unit, or, nested in another attempt's savepoint
  or in an atomic block, that savepoint or block alone, the unit going on to commit
  what it wrote beside it — and dropped sooner leaves it as it was; two decorated calls joined in one unit's
  transaction take its turn in order, an attempt's savepoint holding the unit
  until it settles, its call to the dependency included, so the other waits
  inside its own bound and can be given up having sent nothing, a timeout
  counted in the breaker against a dependency that answered, and a handler sends
  such calls one after the other; a savepoint the
  database cannot settle ends the method on `ResilienceError::Unsettled`,
  attempted no further and handed to no fallback. A method run once with no
  fallback opens none, nor does any outside a transaction — no unit of work,
  or one on the pool — where an `Err` leaves what the body wrote, as with no
  policy.

- **Every wait is bounded.** Each attempt is given up past `TIMEOUT_MS`, any
  `CancellationToken` its call took cancelled; a retry waits
  `nest_rs_core::Backoff`'s jittered curve, from `BACKOFF_FIRST_MS` up to
  `BACKOFF_CEILING_MS`; a call waits
  `CONCURRENCY_WAIT_MS` at most for a slot of the bulkhead (`CONCURRENCY`), and
  an attempt `RATE_WAIT_MS` at most for a token of the rate limit. A
  duration set in code is held to its variable's ceiling, and at least to a
  millisecond for a `_MS` setting, as from the variable, or to anything above
  zero for a `_SECS` one, under a second included; the two waits are an
  `Option<Duration>`, `None` for none.
- **A call is attempted again only where the caller declares it idempotent**:
  `run` sends it once, `run_idempotent` again after a failure or a timeout, up
  to `RETRIES`, never inferred from a method's name. An `Err` is a failure as
  its class says, unless the method says otherwise (`record_if`, `retry_if`);
  an answer the dependency gave is a status no retry cures, or the call's
  `Ok`.
- **A circuit breaker** counts the latest `BREAKER_WINDOW` attempts, opens once
  `BREAKER_FAILURES` of them failed — ten of twenty by default, so a failure
  rate of 50 % after ten calls is `BREAKER_FAILURES=5` — refuses every call
  unsent for `BREAKER_OPEN_SECS` (whole seconds in the environment, an hour at
  most), then lets one probe through at a time, closing
  once `BREAKER_PROBES` probes in a row succeeded; with `BREAKER_AGE_SECS`, an outcome
  older than the age no longer counts, and a breaker a rate limit leaves no room
  for the policy's own attempts to open within its age is refused at boot (a
  response body held through the middleware counts when it ends, outside that
  bound). A call refused beside a probe is told what is left of the probe's
  bound while its call is sent or waits for its token, a millisecond once that
  bound has passed, and, for a probe whose response the middleware's caller
  still holds, the probe's whole bound, the same for as long as it is held. A
  probe whose answer was due a whole bound of its own ago — its run kept and
  never polled again, or its runtime stalled that long — hands its turn to the
  next call, and what it says late counts nowhere. Each transition is a `warn` on
  `nest_rs::resilience` and, beside the `opentelemetry` feature, one more on the
  counter `nestrs.resilience.breaker.transitions`, by
  `nestrs.resilience.instance` and `nestrs.resilience.breaker.state`. A
  transition is told once the breaker's lock is let go: its line, its count and
  its event, in the order the transitions took effect, each once, one thread
  telling at a time. A tracing layer, a meter or a subscription may read or
  switch the breaker from inside a transition's line; across threads a refusal
  can be told before the transition that caused it, and a subscriber panicking
  out of a transition's line loses that transition's count and event. A
  breaker closed, or open with time left, lets a call through or refuses it
  without taking its lock, so callers on many threads do not queue on it there;
  a success takes the lock only where it changes the window — one not yet full,
  holding a failure, or counted with an age — and a failure, a probe, a switch
  and a read of the breaker always do.
- **A breaker is read and switched by hand**: `ResiliencePolicy::breaker_state()`
  answers what a call arriving now meets, a `BreakerState` — `Closed`,
  `Open { retry_after }` or `HalfOpen` — or `None` for a policy with no breaker;
  `open_breaker(duration)` refuses every call for that long, then probes, and
  `close_breaker()` sends them again. Each forgets the window, files the
  transition's `warn` marked `manual` and counts it marked
  `nestrs.resilience.breaker.manual`, on its own replica; a policy with no
  breaker, or an opening the open times of `breaker_open` leave out, is a
  `BreakerError`, never clamped.
- **An outbound rate limit, a token bucket**: at most `RATE_LIMIT` attempts per
  `RATE_WINDOW_SECS`, a retry included. The bucket holds that many tokens,
  starts full and gains one every `RATE_LIMIT`th of the window; an attempt takes
  a token to be sent. One finding none is not sent: it waits for a token, in
  arrival order, within `RATE_WAIT_MS` and the unit's deadline, or ends the run
  refused `Limited` (`ResilienceError::Refused`, `ResilienceRefusal::Limited`),
  never attempted again. A bucket left idle sends its
  whole limit at once, then a token at a time: up to twice the limit within one
  window's length, which a dependency counting every request of the last window
  takes as half its limit. A token keeps its instant however late the runtime
  wakes the attempt before it, so two attempts sent after a wait may go out
  closer than a token's interval by that lag. Each replica counts its own
  attempts, so a limit the dependency sets for the whole app is divided by the
  replicas sharing it.
- **A bound on the bulkhead's waiters**: at most `CONCURRENCY_WAITERS` calls wait
  for a slot, and the next is refused `Full` at once; a call finding no free slot
  is refused `Limited` at once when its token, behind the line as it stands,
  lies past `CONCURRENCY_WAIT_MS` plus `RATE_WAIT_MS` from its arrival or past
  its unit's deadline, rather than after its wait. That read is advisory: a
  call may still wait for a slot and be refused by the rate after, and one
  refused at once might have been served by a token an attempt ahead of it
  gave back since. A call waits for a slot within the unit's deadline, never
  past it.
- **A refusal is answered `503`, `UNAVAILABLE`, on every edge**: a timeout, an
  open breaker — with the `Retry-After` it knows — a full bulkhead, and a reached
  rate limit — with the time to the next token — as a `ResilienceError`
  implementing `ToProblem`, whose problem rides its chain, so a queue job failing
  with it waits at least that long before its retry, up to an hour. The error is
  non-exhaustive: `Failed` carries the call's own error, `Refused` the policy's
  refusal, and `Unsettled`, the error of the unit's own database on an attempt's
  savepoint, answers the server's own error, opaquely. A refusal is one set,
  `ResilienceRefusal` — `TimedOut { timeout }`, `Open { retry_after }`, `Full`,
  `Limited { retry_after }`, one member per mechanism that refuses — which
  `ResilienceEvent::Refusal` carries too, but for a timeout, its own `Timeout`
  event; `matches!(error, ResilienceError::Refused { .. })` reads any refusal,
  `error.refusal()` hands it over and `refusal.retry_after()` the wait it knows.
  A refusal names the instance of the policy that made it: `Refused`
  carries `instance`, the marker's `Instance::NAME`, empty for the
  default instance, and a named instance's sentence says it —
  `` the call did not answer within the timeout of the instance `carrier` ``,
  ``the circuit breaker of the instance `carrier` is open``,
  ``the bulkhead of the instance `carrier` has no free slot``,
  ``the rate limit of the instance `carrier` is reached`` — so an edge's
  failure line, which files the error's chain, names the dependency that
  refused. The default instance's sentences name none, and no reply names one:
  the `503`, its code and its `Retry-After` say nothing of which policy
  refused. `ResilienceError<E>` is `Clone` where `E` is, its clones
  sharing a refusal's problem and an unsettled savepoint's cause, so a
  `#[dataloader]` method can be decorated: async-graphql hands each key of a
  batch a clone of the loader's error. Where no client reads a `503`, a
  refusal — an open breaker, a timeout, a full bulkhead or a reached rate — is
  that unit's error,
  filed by its edge at every occurrence while it lasts: a tick
  files `scheduled job failed; unavailable` at `warn` and the next occurrence
  runs, a listener fails its own unit, its transaction rolled back, filing
  `event listener failed; unavailable — dispatch continues with the next
  listener` at `warn`, and the other listeners are still called, an indicator answers down on its own probe while
  the other two stay up — a decorated liveness indicator has the orchestrator
  restart the process for a dependency's outage, a startup one holds the boot
  unfinished — an init or bootstrap hook fails the boot naming the hook, the
  chain in the error `init` returns and on no log line, and a hook of any of the
  three shutdown phases is filed at `error` while the next runs; a job is held
  back in its backend for the refusal's `Retry-After`, and dead-lettered with
  its chain on its last attempt; a `fallback` is how
  such a unit answers instead.
- **`ResilienceMiddleware`, beside the `reqwest` feature,** runs the app's own
  reqwest client under a policy: it sends again what its method (RFC 9110
  §9.2.2's, and `QUERY`) or an `Idempotency-Key` declares idempotent, its body
  one that can be sent twice, on a transport error, a timeout, a `408`, `429`,
  `500`, `502`, `503` or `504`, a `5xx` no registry names and a status past `599` — the one table a key left out reads an
  `Err` by, any other answer the dependency's, a success — honouring a
  `Retry-After` up to the backoff's ceiling, in seconds or as an HTTP-date; an
  `Err` a middleware below answers is a failure — a transport's, or a
  middleware's own whatever status or problem it holds, which may be another
  request's, a token fetch's — but for what sent nothing, which counts
  nowhere and is not sent again: a refusal unsent of a policy below, and a
  header refused below, a middleware writing a client's input into the
  request included; one added after `ReqwestMiddleware` refuses on its
  order instead, a failure; an answer sent again is
  dropped unread before the wait for its retry, holding no connection or
  stream through it. The policy covers the
  answer's body, read as it comes and never buffered: until it ends it holds
  the run's slot of the bulkhead, a read that fails is a failure in the
  breaker, and once its reads have waited for the dependency, in all, what the
  head left of the attempt's timeout, the read still waiting is given up as a
  timeout; the time its caller takes between reads counts for nothing. Dropped
  before its end, the answer counts as its head did, but for a read left waiting
  past that rest, across the deadline of the unit it is read in, or as another
  policy's timeout drops its reader: a part the dependency still owes then is a
  timeout. So a response is read or dropped, never kept: one held unread holds
  its slot, and a probe's the half-open breaker's one turn; and a body whose
  reads wait longer in all than the policy's timeout — an event stream idling
  between events, a slow download — is cut there, counted against the
  dependency, so such a client goes without the middleware or under a policy
  of its own. Added before `ReqwestMiddleware`, each attempt is a client span of
  its own carrying `http.request.resend_count`; added after it, it refuses every
  request, unsent, saying so — a failure to a decorated method around it, never
  a refusal unsent. Each request is one attempt of the rate limit, a
  redirect the client follows sent inside it.
- **No attempt outlives its unit**: each ends at the policy's timeout or the
  unit's deadline, whichever comes first, a health indicator's check included,
  and no retry starts past that deadline. An attempt its caller drops counts in
  neither direction; under a unit's deadline, one dropped past its bound has its
  call read once more as it is dropped, counting as its answer when that came in
  time and as a timeout otherwise, and one another policy's timeout cuts once sent
  counts as a timeout in a unit or outside one, in its own breaker or in the
  attempt whose turn it shares; one cut still waiting for its token counts nothing.
  A call's own error answers as its `ToProblem` says or, where it is none, by
  the `Problem` its chain carries — under the `reqwest` feature, a policy's
  refusal alone beneath a failure of the client's middlewares — opaquely where
  it carries none, and the first `Retry-After` the error says — a decorated
  method's own `ToProblem`'s, then its chain's — holds its retry back.
- **The dependency's error is on the policy's lines**: the method's error is a
  `std::error::Error` owning what it says (`'static`), and its whole chain is the `error` of the line a retry
  after it files and of the `warn` filed when it opens the
  breaker, every URL in it told by its scheme, host and numeric port and by no byte of a
  userinfo, a path, a query or a fragment
  ([what a line tells of a URL](https://nestrs.dev/main/resilience/#what-a-line-tells-of-a-url)),
  and a status reqwest's own
  sentence says by its code, never the reason phrase after it; under
  `ResilienceMiddleware` a status is said by its code alone, never a header or a body.
  The chain is put in words only where something tells it: the breaker's opening,
  a retry's line at `debug` or a subscription's event. A failing call nothing
  hears formats nothing and allocates nothing for it; an error whose `Display`
  panics as it is said counts as a panic of the call's, once, and unwinds out of
  the run, and is the caller's `Err` wherever nothing says it. A subscription
  opened between a retry's decision and its line hears no `Retry` of it.
- **A policy's state lives in its process**, each replica's breaker, bulkhead
  and rate its own, and the pages say so.
- **A policy tells what it does three ways.** A line on `nest_rs::resilience`
  for an operator: at `debug` a retry (`attempt failed; retrying the call`, or
  `attempt answered; retrying the call` for an `Ok` sent again), a retry given
  up, a wait for a token, a call the bulkhead or the rate refuses, a fallback
  answering and a savepoint the database could not settle, its `error` the
  cause's chain; at `warn` a breaker's
  transition. A call an open breaker refuses, a call its unit had no time to send (no attempt: told once as a
  `Timeout` event with a zero timeout)
  and a run ending on a timeout file no line of their own, in any configuration. A refusal is
  counted and told as its attempt ends, before its savepoint settles: a run whose last
  attempt timed out and whose savepoint then cannot settle answers `Unsettled`, its
  timeout told and counted all the same. Each line names the policy's
  `instance` and each series `nestrs.resilience.instance`, both left out for
  the default instance, which names none. Every duration a line files is in whole
  milliseconds, rounded up. An event in code: `ResiliencePolicy::events()`
  opens a subscription to each retry, attempt given up at its bound, call
  refused unsent, transition and fallback as a `ResilienceEvent`, read with
  `next().await` (no `Stream`), bounded at 256 unread events, past which it is
  told how many it missed; with none open, none is built. An event names a
  decorated method's `host` and `method`, and a call run through `run`,
  `run_idempotent` or the middleware by neither. And the state a policy holds
  now: `breaker_state()`, `breaker_stats()`, `concurrency_running()`,
  `concurrency_waiting()` and `rate_available()`, each `None` for a mechanism
  the policy has off. A call counts as running from the moment its own future
  holds its slot, and a waiter handed a freed slot reads as waiting until it
  runs.
- **Beside the `opentelemetry` feature a policy has nine instruments**, by
  `nestrs.resilience.instance`. Four counters: `nestrs.resilience.retries`,
  `nestrs.resilience.refusals` (by `nestrs.resilience.refusal` — `timed_out`,
  `open`, `full` or `limited`), `nestrs.resilience.fallbacks` and the breaker's
  `nestrs.resilience.breaker.transitions`. Five observed up-down counters,
  additive across replicas, registered as the policy is built, each only for a
  mechanism the policy has on: `nestrs.resilience.breaker.status` (by
  `nestrs.resilience.breaker.state`), `nestrs.resilience.breaker.outcomes` (by
  `nestrs.resilience.breaker.outcome`, `failure` or `success`),
  `nestrs.resilience.concurrency.running`, `nestrs.resilience.concurrency.waiting`
  and `nestrs.resilience.rate.available`. They follow the meter provider
  `OpenTelemetry::init()` seats: a counter first recorded before it counts from
  its next record after, and a policy run before it reports its observed ones
  from its next run. `refusals` counts each run ended on the policy's
  own refusal, whether its caller is answered `503` or a fallback answers in
  its place. A transition to
  `open` not marked `manual` is failures opening the breaker, a probe failing,
  or a probe its caller dropped once sent, no probe of its series having
  succeeded. A count is not always an event's: a retry the
  policy then refuses unsent is told as a retry and counted as the refusal its
  run ends on, and a timeout the run sends its call again after is told and
  counted nowhere.

Thanks to Just-Replicant, whose resilience proposal (#7) brought the bulkhead's
wait bounded by the call's deadline and the counters of retries and refusals,
both carried into this one.

#### `ReqwestError`, the error of a call made with reqwest

`nest_rs::reqwest::ReqwestError`, beside the `reqwest` feature, is what a method
calling another service with reqwest answers in error, with no wrapper to write.
`?` builds it from `reqwest::Error` and `reqwest_middleware::Error`, and
`ReqwestError::for_status(response)` from an answer whose status is `400` or
above, keeping the wait a `429`'s or a `503`'s `Retry-After` asks, which
`error_for_status()` drops: a decorated method waits it as the middleware does,
and a queue job failing with the error its own backoff, no `Problem` holding
that wait. It says its status and that wait (`status()`, `retry_after()`), and
whether a header of the request was refused, by reqwest or by a middleware of
the client, the request then never built (`is_unbuilt()`, which its `Debug`
prints; a URL reqwest refuses says `false`, raised as a redirect it will not
follow is), the status read off an answer alone: one built from
reqwest-middleware's error says none, since a status there may be another
request's, a token fetch's. Its
`Display`, its `Debug` and its chain hold no URL written whole past its origin
and no word the dependency wrote, but for what a middleware's own sentence
quotes: that sentence is told as the policy's lines tell one, each URL it writes
whole cut to its origin, one written in parts said as it reads, as is what
follows a whitespace, a control character, a double quote or an angle bracket a
URL's path, query or fragment holds unencoded, or its userinfo beside a `/`,
`?`, `#` or `\`, and each status reqwest's sentence says by its code, the phrase
its `{:?}` quotes told `ReasonPhrase(..)`. It answers every edge opaquely
through `ToProblem`, the server's own failure, but for a resilience policy's
refusal its request met, whose `503` and `Retry-After` it hands on, there and to
every reader of its chain. It is `Clone`, for a `#[dataloader]`. An error of the
app's own holds it as its `#[source]` (`#[from]`): behind
`#[error(transparent)]` no policy reads its status. A method answers it as
`Result<String, ResilienceError<ReqwestError>>`. ([Calling another
service](https://nestrs.dev/main/reqwest/#the-error-of-a-call))

#### A tick answers an error of its own

`#[cron]`, `#[every]` and `#[after]` take a method returning `Result<(), E>` for
any `E` converting into `anyhow::Error` — `anyhow::Result<()>` as before, or an
error of its own such as a `thiserror` type — and, as before, one returning `!`,
whatever its type is called; each is read by its type, so a tick can carry
`#[resilient]`. Any other answer is one compile error saying what to write — for
a box, `anyhow::Error::from_boxed` — and an error borrowing its host is refused
in rustc's own words, `E0716` for an `async` tick and `E0515` for one that is
not.
([Schedule](https://nestrs.dev/main/schedule/))

#### A unit's deadline is ambient on every edge

`nest_rs::core::Deadline` — the instant a unit ends by — is ambient in every
unit its edge cuts at a deadline: an HTTP request, a WebSocket message, a
GraphQL or MCP operation, a job attempt, a tick, a listener call, a health
indicator's check. Work inside can stop waiting before the cut; a unit nested in
another ends by the sooner.

#### `HttpsPeer`, the server an HTTP client under test calls

`nest_rs::testing::HttpsPeer` (`tls`) is a loopback HTTPS peer presenting a
`TestAuthority` certificate, answering each request from a script of
`PeerAnswer`s — a status and its headers, a whole body (the headers
`PeerAnswer::header` adds ride every answer that writes a head, a body answer
included), a body cut short or
stalled halfway, a body in two parts the suite lets through one at a time, or no
answer at all — and keeping each `PeerRequest`, its body included.

#### `Upstream`, the service a TLS double stands in front of

`nest_rs::testing::Upstream` (`tls`) is a development service as a double in
front of it dials it — `Upstream::tls(host, port)` for one speaking TLS from its
first byte, `Upstream::postgres(host, port)` for one asking with an `SSLRequest`
— whose `bridge` accepts the client's handshake with the double's acceptor and
dials the service verified against the system's trust, so a double holding
back, pacing or severing what it relays writes only that.

#### The umbrella's `full` takes `resilience`, and `reqwest-middleware` is public

- **The umbrella's `full` feature takes `resilience`.** **Breaking:** an app on
  `full` declaring a `#[config]` of its own in the `resilience` namespace fails its
  boot, its type and the framework's both claiming it: name another `namespace`,
  or list the features the app uses in place of `full`.
- **`reqwest-middleware` is public in `nest-rs-resilience`**, at the `0.5`
  `nest-rs-reqwest` already holds.

#### A module is imported as its type

`#[module(imports = [...])]` reads a module of a named instance as the type it
is, `RedisModule<Cache>`, spelled as the field injecting what it opens spells
`RedisConnection<Cache>`.

#### A job fires once across replicas through Postgres

`cargo add nest-rs --features seaorm-schedule` brings
`nest_rs::seaorm::SeaOrmScheduleModule`, the schedule port's occurrence lock in
the app's Postgres: a bare import, owning no configuration, claiming over the
pool `SeaOrmModule` opens, so an app with no Redis fires a `replicas = "one"`
job once per occurrence. Each claim is one atomic statement on the framework's
table `nestrs_schedule_claims`, on the pool and never in a unit's transaction,
pruning the claims whose hold ended as it goes; `SeaOrmOccurrenceLock` is the
lock it binds. `nest_rs::seaorm::ScheduleClaimsMigration` creates the table,
registered by `nestrs g migration nestrs_schedule_claims`. The boot proves the
table in one statement before the scheduler starts and refuses, naming the
remedy, a session that opens read-only (a hot standby, a reader endpoint,
`default_transaction_read_only`), a missing table, a schema on the role's
`search_path` closed to it, a privilege a claim takes withheld, and the pool's
connection and statement budgets whose sum reaches the scheduler's net. Like
Redis's, it fails closed: an outage skips each occurrence aloud and the
schedule resumes once Postgres answers, and an answer lost on the way back is
given up past that sum, its connection closed rather than pooled, costing that
occurrence alone rather than the scheduler's fifty-second net. A statement
Postgres refuses as a serialization failure (`40001`, a race lost under
`REPEATABLE READ` or `SERIALIZABLE`) or a deadlock it broke (`40P01`) is asked
again while the budget lasts, so a lost race is answered as lost. At most four
overrun questions are in flight per lock on the app's pool, and a statement the
pool lends no connection within its connection budget says it was never sent. It
contests `RedisScheduleModule` as one lock binding, the port's remedy naming
both, and the umbrella's `full` takes the feature.
([Schedule on Postgres](https://nestrs.dev/main/seaorm-schedule/),
[Writing an occurrence lock](https://nestrs.dev/main/schedule/writing-a-lock/))

Thanks to HatemSaadallah, whose pull request (#33) brought the Postgres
occurrence lock: the claim on the database's clock, its `ON CONFLICT DO UPDATE
… WHERE` and its `SKIP LOCKED` prune, all carried into this one.

#### `nestrs docs` prints the documentation of the release a project builds

`nestrs docs` lists the pages the CLI ships and `nestrs docs <page>` prints one,
offline, as the site's source wrote it. A page is named by its path on
nestrs.dev, a link copied from a page or its nestrs.dev URL, a line's name in it
(`/main/`, `/8.x/`) included, and a link the site has since moved prints the
page it leads to. In a project it prints only on the
release line the CLI was cut from, read off `Cargo.lock` (off the manifest
before a first build), and refuses another naming the CLI to install; a project
on 7.0 or earlier is told no CLI ships its line's docs, and an upgrade guide
prints in a project on an earlier line, the one it is written for. A new
project's `AGENTS.md` sends a coding agent there.
([Docs](https://nestrs.dev/main/cli/#reading-the-docs-offline))

#### Storage signs as the workload's AWS role where `CREDENTIALS` says `chain`

`<PREFIX>_STORAGE__CREDENTIALS` (`StorageConfig::credentials`, a
`#[non_exhaustive]` `StorageCredentials`) says what signs an `s3://` store, and
no credential is ever chosen for the deployment. `static`, the default, signs
with `ACCESS_KEY` and `SECRET_KEY` as before: an unset pair still fails the boot
naming `ACCESS_KEY`, so a secret that was not mounted never signs as a role.
`chain` signs with what the AWS default chain resolves from the deployment's own
variables, never a `.env` file's — the `AWS_ACCESS_KEY_ID` pair, a web identity
(EKS's IRSA), a container's role (ECS, EKS Pod Identity), or the EC2 instance's
over IMDSv2 alone, said at `warn` — the boot's proof of the bucket included, so
an app on ECS, EKS or EC2 sets no key. `SESSION_TOKEN`
(`StorageConfig::session_token`) carries a temporary pair's token. A fetch that
obtains no credentials is `StorageError::Credentials`, refused at once when
every attempt would meet it and retried within the budget otherwise; S3's
`ExpiredToken`, `InvalidToken` and `TokenRefreshRequired` refuse a boot as a
rejected key does; the opening line names what signs in `signing`; and a URL
presigned with fetched credentials answers an `expires_at` no later than theirs.

Newly read, and refused where nothing would read them:
`<PREFIX>_STORAGE__CREDENTIALS` and `<PREFIX>_STORAGE__SESSION_TOKEN` fail the
boot beside `memory:///`, the token beside a pair pinned in code or beside
`chain`, and a static credential, the deployment's or pinned, beside `chain`.
Under `chain` alone the store reads `AWS_ACCESS_KEY_ID`,
`AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`, `AWS_WEB_IDENTITY_TOKEN_FILE`,
`AWS_ROLE_ARN`, `AWS_ROLE_SESSION_NAME`, `AWS_ENDPOINT_URL_STS`,
`AWS_CONTAINER_CREDENTIALS_RELATIVE_URI`, `AWS_CONTAINER_CREDENTIALS_FULL_URI`,
`AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE`, `AWS_EC2_METADATA_DISABLED`,
`AWS_EC2_METADATA_SERVICE_ENDPOINT` and `AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE`,
each refused naming it when it cannot
be used; a `static` store reads none of them.
([Credentials](https://nestrs.dev/main/storage/#credentials))

Thanks to HatemSaadallah, whose pull request (#35) brought the AWS default
chain to the store.

#### Pipes: a DTO's field is normalized before its rules run

`#[pipe(Trim, Lowercase)]` on a field of an `#[input]` runs those pipes as the field is decoded, on
every edge, so its rules and the handler read what they leave: an email typed with a space is no
longer refused, and the password beside it keeps each character. An entity's column takes the same
list, `pipe(Trim)` in its `#[expose]`. A pipe of your own implements the new
`nest_rs::pipes::FieldPipe`, which `Trim`, `Lowercase` and `Uppercase` now do. (#235)
([Normalizing a field](https://nestrs.dev/main/pipes/#normalizing-a-field))

#### An upload is declared, its size and its type held

`#[upload]` declares a `multipart/form-data` body by one struct: its texts, each an `#[input]`
field, then its file, `#[file(max_bytes = 5 * 1024 * 1024, accept = ["image/png"])]`, which the
handler reads as an `UploadedFile`, a stream a store takes as it is. The texts are held to their
rules before the file is read. The type is read off the file's bytes, never off the header its
client wrote: another is a `415` the handler never sees, and a text starting with `<`, which may
be a page, is of none. Past `max_bytes` the stream fails, the
client reads `413` and the store keeps nothing. The route takes a file larger than
`<PREFIX>_HTTP__MAX_BODY_BYTES`, which holds every other route and every text beside the file, and
its OpenAPI operation says the size and the types. (#236)
([Accepting a file upload](https://nestrs.dev/main/http/#accepting-a-file-upload))

`Storage::confirm::<CoverDto>(&key)` holds a file sent through a presigned URL to the same
declaration, before anything reads it. Its refusal is the new `StorageError::Confirm`, and
`StorageError` implements `ToProblem`: `?` in a handler answers the `413` or the `415`, and any
other storage failure opaquely.
([Confirming an upload](https://nestrs.dev/main/storage/#confirming-an-upload))

`TestFormField::content_type` sends a test's file under the type a client would write.

#### `nestrs lint` holds a name to its file

`nestrs lint` reads every type a file declares and refuses a controller, a guard, a
module, a config, a service, an indicator or any other role whose last word is not its
role, or whose file, edge or first word is another's, and a file of a plural folder that
says the folder's word again. Each refusal prints the name to take or the path to move to,
and says which type holds that name where another does.
([Checking the names](https://nestrs.dev/main/cli/#checking-the-names))
**Breaking** for a project running it, the published scaffold's `lint` recipe among them:
four of the names the published generators wrote are refused (upgrading, step 31).

A test's code answers for neither its names nor its paths: what `#[cfg(test)]` or
`#[cfg(all(test, …))]` gates, and a file only such a `mod` leads to. A `proc-macro` crate
answers for its paths alone, and a workspace inside another for itself. A stem named for
an alias, or for a type handed to a macro such as `pin_project!`, reaches it.

#### `nestrs lint` refuses a path climbing more than one level

`super::super::service::PostsService` does not say where it leads. `nestrs lint` refuses
each path climbing two levels or more, in an attribute's string and a macro's argument as
in a `use`, and prints its file, its line and the `crate::` path to write.
([Checking the paths](https://nestrs.dev/main/cli/#checking-the-paths))
**Breaking** for a project holding such a path, which the published `nestrs g entity`
wrote, and for one whose `lib.rs` or entity does not parse, since the lint now reads them
(upgrading, step 32).

#### A connection pool says how many callers wait

`PoolConnections::with_pending` and `pending` hold the callers waiting for a connection, exported
as `db.client.connection.pending_requests`. SeaORM's pool counts none, and reports none.

#### An app adds a log layer of its own beside the console

`nest_rs::core::logging::install_console_with(&settings, layer)` installs the kernel's console
with a `tracing-subscriber` layer of the app's own beside it: an error tracker, a file or a
counter hears what the console writes, and nothing its filter or a library's clamp withholds.
`tracing-subscriber` is now a public dependency.
([Adding a layer of your own](https://nestrs.dev/main/logging/#adding-a-layer-of-your-own))

#### A setting read from a file is read again

`Setting::read_again` answers what the file a `<KEY>_FILE` variable names holds now, so a
credential a deployment renews in a mounted file is taken without a restart.

#### `ClientTls` says which of its material is set

`ClientTls::holds` answers whether the material of a `TlsSetting` is set: the authorities, the
certificate or its key.

#### Mail — a mail is a type, sent by SMTP over verified TLS from the unit that decided it

A struct under `#[mail(subject = "…", html)]` is a mail written in the HTML file beside it,
whose placeholders are checked against its fields. Pushed on `MailQueue`, it commits with the unit of work and a
worker importing `MailQueueModule` sends it, retried by the queue; `Mailer::send` sends one
at once. One revealing a `Secret` is pushed like any other, since every mailer's queue is
encrypted. A test reads what an app sent and pushed through `.mail_capture()`, and `nestrs lint`
reads a mail's name, `PostPublishedMail` in `mail.rs`.
([Mail](https://nestrs.dev/main/mail/))

A template is compiled with the app: `{{ name }}` writes a field, `{% if %}`, `{% for %}` and
`{% include %}` ask, repeat and include, and a value is words wherever it stands. Its styles
are written on its elements for the clients that drop a `<style>`, `src/mails/layout.html` is
the look every mail of the app shares, and the plain text is read off the page. One build says
every mistake, each with the template's line, and `link("Read it")` follows a mail's link in a
test. `text = "…"` writes a mail in plain text alone.
([Writing a mail in HTML](https://nestrs.dev/main/mail/templates/))

`subject = t!("mails.welcome", name)` says a mail in each language of the app, its HTML in
`welcome.en.html` and `welcome.fr.html`, and its field `locale` says which one its reader reads
([Writing in several languages](https://nestrs.dev/main/mail/templates/#writing-in-several-languages)).
`<img src="logo.png">` shows a file beside the template and `<img src="{{ code }}">` the one a
field holds, both carried by the mail
([Showing an image](https://nestrs.dev/main/mail/templates/#showing-an-image)).

A page another tool wrote is taken without a layout or a style: pasted in a template opening
with `<!doctype html>`. One the app holds as it sends, rendered from MJML for instance, leaves
as it stands, written by `<!doctype html>{{ page|safe }}`
([Taking a page the app made](https://nestrs.dev/main/mail/templates/#taking-a-page-the-app-made)).

`nestrs g mail posts/post_published` writes a mail, its HTML and a test in which `preview` draws
it on a page to open in a browser. In development, `<PREFIX>_MAIL__URL=file:///` keeps each mail
the app sends as such a page, listed in `target/mail/mails.html`, and sends none
([Looking at a mail](https://nestrs.dev/main/mail/templates/#looking-at-a-mail)).

Mails are signed with DKIM, by an RSA key, an Ed25519 one or both
([Signing your mails](https://nestrs.dev/main/mail/deliverability/)). `MailModule<Newsletter>`
opens another mailer, with its server and its queue, and `<PREFIX>_MAIL__FALLBACK` names the
one that takes over when a server is down
([Several mailers](https://nestrs.dev/main/mail/several-mailers/)). The server is signed in to
with a password or an OAuth token, a staging deployment says where its mails go, `Mailer::check`
asks the server, and `MailSentEvent` and `MailFailedEvent` tell how each mail ended.

An app sends through a provider's own API by one line of a module, `Foo as dyn MailTransport`,
for each mailer, and reads the identifier the provider gave a mail off `MailReceipt` and
`MailSentEvent`. The boot names each setting such a transport leaves unread, and a mail's sender
is held to the signed domain where a server that signs may take it
([Writing a mail transport](https://nestrs.dev/main/mail/writing-a-transport/)).

A field holding a `MailAttachment` is a file the mail carries: one the app made, one the
storage holds, read when the mail leaves, or an invitation its reader answers
([Carrying files](https://nestrs.dev/main/mail/#carrying-files)). `unsubscribe` lets a reader
leave in one click, `in_reply_to` files a mail in its thread, `headers(…)` writes any other,
and `<PREFIX>_MAIL__HEADERS` and `<PREFIX>_MAIL__REPLY_TO` say what every mail carries
([Writing headers](https://nestrs.dev/main/mail/#writing-headers)).

#### Encryption — what an app stores, under a key it holds

`#[queue(name = "…", job = …, encrypted)]` stores every payload and every checkpoint
encrypted, in the outbox, on the queue and in a dead letter, and hands the processor the job
as before; every mailer's queue is one. The key is `<PREFIX>_ENCRYPTION__KEY`, 32 random bytes
in base64, and `<PREFIX>_ENCRYPTION__PREVIOUS_KEYS` holds the ones a rotation replaced. A
worker draining such a queue with no key fails its boot, and a push fails with nothing stored
([Encrypting a queue](https://nestrs.dev/main/queue/#encrypting-a-queue)).

`cargo add nest-rs --features encryption` brings `nest_rs::encryption`: `EncryptionModule`
provides an `Encrypter` for an app's own values, each encrypted under a purpose declared once
with `purpose!` and bound to the row it belongs to, and a keyed hash to look one up by.
AES-256-GCM, under a key derived for each value with HKDF-SHA-256. `nestrs new` writes a key
into `.env.development` and another into `.env.test`
([Encryption](https://nestrs.dev/main/encryption/)).

#### Internationalization — every answer in its reader's language

`cargo add nest-rs --features i18n` brings `t!`, which says a sentence of `locales/<locale>.toml`
in the language its reader asked for, over every edge: `t!("posts.already_published", id)` in a
service, a denial or an error's detail. A sentence one language lacks, a value forgotten in
one, or a plural form a language needs does not compile. `number`, `date`, `time` and
`date_time` write a value the way of the language.
([Internationalization](https://nestrs.dev/main/i18n/))

A request speaks what `Accept-Language` prefers among the app's languages, and its answer says
which one it is in `Content-Language`, beside a `Vary` for the caches. `#[principal(locale)]` on
a claim wins over it, a denial included, under `Vary: *`, as does the `SavedLocale` a layer reads
in a cookie; `UriLocale`, the one an address names, wins over both and varies on nothing; a job
speaks the language its push was speaking, and `<PREFIX>_I18N__DEFAULT_LOCALE` names the one for
everybody else.
([Choosing the language](https://nestrs.dev/main/i18n/#choosing-the-language))

The framework's own sentences ship in English and in French, and `[nest_rs]` in an app's file
words them otherwise or says them in another language. A refused `#[input]` answers a `message`
beside the `code` of each rule its attributes write, `must be a valid email address`, with the
feature or without it.
([Wording the framework's sentences](https://nestrs.dev/main/i18n/#wording-the-frameworks-sentences))

#### IP geolocation — the country a client is in, from a file of your own

`cargo add nest-rs --features geoip` brings `GeoIpModule` and `GeoIp`, whose
`country_of(client)` answers the country a request's `ClientIp`, an `IpAddr` or an `Option` of
one is in: a `CountryCode`, `FR`, or none. The deployment names an MMDB country file in
`<PREFIX>_GEOIP__DATABASE`, read once at boot and kept in memory. No address is sent to anyone,
and no line of `nest_rs::geoip` holds one. (#198)
([IP geolocation](https://nestrs.dev/main/geoip/))

No file, or one that cannot be used, never stops the app: every address then has no country,
and one line says why at boot, an `info` where none is named and a `warn` with its cause
otherwise.
([What fails](https://nestrs.dev/main/geoip/#what-fails-if-you-get-it-wrong))

`TestAppBuilder::countries([("203.0.113.9", "FR")])` stands in for the file in a test, and
`Option::<IpAddr>::from(client)` reads a `ClientIp` as the client's own address, none where a
trusted proxy named nobody.
([Naming the country of an address](https://nestrs.dev/main/geoip/#naming-the-country-of-an-address))

#### `App::system_unit` — a binary runs its services in one unit of work

`app.system_unit(|| index.rebuild()).await` runs what a one-shot command does as one unit of
system work: `Repo` answers there, and a run that fails undoes all it wrote, where a command
injected the raw connection and kept half of it. `.transactional(false)` is for work that lasts.
It files one `lifecycle.system_unit` line, in a trace of its own.
([Running without serving](https://nestrs.dev/main/fundamentals/lifecycle/#running-without-serving))

#### The benchmark contract reads a database

`bench/` gains two tiers over Postgres: T6 answers the 50 newest chirps with their
authors, T7 one chirp by its id. Each run makes a database of its own on the server it
is given, over verified TLS, and drops it at its end; a result names the server, the
pool and the rows it read
([The database](https://github.com/YV17labs/NestRS/blob/main/bench/contract/CONTRACT.md#the-database)).

#### The benchmark gains a Laravel Rust provider

`bench/sut/laravel-rust` serves every tier of the contract, from Laravel's own starter.
A developer runs it on their own machine, like every other provider
([Runtime posture](https://github.com/YV17labs/NestRS/blob/main/bench/contract/CONTRACT.md#runtime-posture)).

### Changed

- In an app mounting an `#[upload]`, a declared `Content-Length` is refused unread past the body cap
  and the largest file a route takes together, and the `413` names that sum. Between the cap and
  the sum, the route answers: one reading its body still answers `413` past the cap, once it is
  read, and one reading none answers as it does any request.
- A handler two of whose parameters read the request's body does not compile, whatever extractors
  they are. A `Json` beside a `Form` already did not; any other pair answered every request an
  error.
- Two providers bound to one trait in one `providers` list do not compile, where the boot
  refused them naming one module twice.
- **The queue's documentation is one page per capability.**
  [Queue](https://nestrs.dev/main/queue/) holds the port, from the first job to
  its retries, its scaling and its tests;
  [Queue on Valkey](https://nestrs.dev/main/redis-queue/) what the Valkey
  binding adds; [Valkey](https://nestrs.dev/main/redis/) the connection every
  binding shares, each topology and its TLS. Every earlier queue route
  redirects to the section that holds its text now, and `nestrs docs` follows
  the same redirects.
- **The schedule's, events', storage's, extending's and CLI's documentation is
  one page per capability.** [Schedule](https://nestrs.dev/main/schedule/)
  holds the port, from the first job to its tests;
  [Schedule on Valkey](https://nestrs.dev/main/redis-schedule/) and
  [Schedule on Postgres](https://nestrs.dev/main/seaorm-schedule/) what each
  lock adds; [Events](https://nestrs.dev/main/events/) the bus, from the first
  listener to a stream; [Storage](https://nestrs.dev/main/storage/) the store,
  from a presigned upload to its credentials;
  [Extending NestRS](https://nestrs.dev/main/extending/) a package's module,
  transport and decorator; [CLI](https://nestrs.dev/main/cli/) the binary, from
  `nestrs new` to `nestrs docs`. Every earlier route of these sections
  redirects to the page that holds its text now, and `nestrs docs` follows the
  same redirects.
- **The WebSocket and MCP documentation is one page per capability.**
  [WebSockets](https://nestrs.dev/main/ws/) holds the gateway from its first
  message to its tests, under the feature's own name;
  [MCP](https://nestrs.dev/main/mcp/) the server from its first tool to its
  sessions. Every earlier WebSocket and MCP route redirects there, and
  `nestrs docs` follows the same redirects.
- **HTTP, OpenAPI and static files are one page per capability.**
  [HTTP](https://nestrs.dev/main/http/) holds the edge, from a route to its
  errors, its versions, its TLS, its bounds and its tests;
  [OpenAPI](https://nestrs.dev/main/openapi/) the document and how an operation
  is described; [Static files](https://nestrs.dev/main/static-files/) the front
  end an API serves beside its routes, at a route of its own. Every earlier
  `/http/…` and `/openapi/…` route redirects to the page that holds its text
  now, and `nestrs docs` follows the same redirects.
- **Security's documentation is one page per capability.**
  [Authentication](https://nestrs.dev/main/authn/) holds the JWT strategy,
  signing, passwords and their tests;
  [Authorization](https://nestrs.dev/main/authz/) the policy, the row filter,
  the by-id binding, masking, scopes, every edge and a policy's tests; the
  [OAuth 2.0 client](https://nestrs.dev/main/oauth-client/),
  [authorization server](https://nestrs.dev/main/oauth-server/) and
  [resource server](https://nestrs.dev/main/oauth-resource/) one role each;
  [Social login](https://nestrs.dev/main/social/) the providers. The recipes
  and the threat model stay under [Security](https://nestrs.dev/main/security/).
  Every earlier security route redirects to the page that holds its text now,
  and `nestrs docs` follows the same redirects.
- **The testing documentation is one page.**
  [Testing](https://nestrs.dev/main/testing/) holds the harness, from the first
  boot to what must be refused, and
  [indexes each capability's own tests](https://nestrs.dev/main/testing/#testing-a-capability).
  Every earlier testing route redirects to it, and `nestrs docs` follows the same
  redirects.
- **The database's documentation is one page per capability.**
  [SeaORM](https://nestrs.dev/main/seaorm/) holds what an app writes: entities,
  their inputs, the service and `Repo`, generated CRUD, pagination, relations
  and loaders, what a refused statement answers, and the connection.
  [Database](https://nestrs.dev/main/database/) holds the unit of work every
  edge runs in, [Migrate and seed the
  database](https://nestrs.dev/main/database/migrations/) the recipe from a
  migration to development data, and [Writing a database
  driver](https://nestrs.dev/main/database/writing-a-driver/) the port's
  contract and its binding. Every earlier database route redirects, and
  `nestrs docs` follows the same redirects.
- **Configuration's documentation is three pages, an example per idea.**
  [Configuration](https://nestrs.dev/main/configuration/) holds a config from
  its declaration to its tests: its variables' names, the `.env` files, pinning,
  surfaces and the variables nothing reads. The
  [Env-var reference](https://nestrs.dev/main/configuration/env-reference/)
  lists every variable, the process's, the console's and OpenTelemetry's
  included, and
  [Writing a config source](https://nestrs.dev/main/configuration/writing-a-source/)
  keeps the seam. Every earlier configuration route redirects, and
  `nestrs docs` follows the same redirects; a scaffold's `.env.example` names
  the pages that stay.
- **The GraphQL documentation is one page, an example per idea.**
  [GraphQL](https://nestrs.dev/main/graphql/) holds the edge from the first
  resolver to its tests: operations, relations, errors, subscriptions, query
  limits and federation are each a section. Every earlier GraphQL route redirects
  to it, and `nestrs docs` follows the same redirects.
- **The fundamentals' documentation holds an example per idea.** The kernel's
  concepts are ten pages, from [Fundamentals](https://nestrs.dev/main/fundamentals/)
  on, and four capabilities are one page each, named for their feature:
  [Guards](https://nestrs.dev/main/guards/), [Pipes](https://nestrs.dev/main/pipes/),
  [Calling another service](https://nestrs.dev/main/reqwest/) and
  [Resilience](https://nestrs.dev/main/resilience/). Every earlier fundamentals
  route redirects, and `nestrs docs` follows the same redirects.
- **The operations documentation is one page per capability.**
  [Logging](https://nestrs.dev/main/logging/) holds what the console writes and
  the operation line every unit files;
  [OpenTelemetry](https://nestrs.dev/main/opentelemetry/) the export, its
  traces, metrics and configuration;
  [Server-Timing](https://nestrs.dev/main/server-timing/) and
  [Health](https://nestrs.dev/main/health/) one capability each, health's
  indicators and their gating on it. Rate limiting is served at
  [/throttler/](https://nestrs.dev/main/throttler/), named for its feature,
  with [Writing a rate-limit store](https://nestrs.dev/main/throttler/writing-a-store/)
  for the seam, and [Rate limiting on Valkey](https://nestrs.dev/main/redis-throttler/)
  holds the Valkey store. Every earlier `/rate-limiting/…`, `/health/…` and
  `/opentelemetry/…` route redirects to the page that holds its text now, and
  `nestrs docs` follows the same redirects.
- **The pages a reader starts from are short, an example per idea.**
  [Coming from Laravel](https://nestrs.dev/main/coming-from-laravel/) is new, and
  [Coming from NestJS](https://nestrs.dev/main/coming-from-nestjs/) is one page.
  [Batteries included](https://nestrs.dev/main/batteries-included/) replaces
  `/packages/`: every umbrella feature once, with its page.
  [Why NestRS](https://nestrs.dev/main/why/) holds what `/why-not-axum/` said.
  Each upgrade guide, [from 6.x](https://nestrs.dev/main/upgrading/),
  [to the unreleased changes](https://nestrs.dev/main/upgrading-unreleased/) and
  [for the queues](https://nestrs.dev/main/queue/upgrading/), gives every break
  as a before and after with what to search for.
  [Decorators](https://nestrs.dev/main/decorators/) opens each family on code
  using it, and [Publish](https://nestrs.dev/main/publish/) runs the demo, then
  deploys it a command at a time. Every earlier route redirects, and
  `nestrs docs` follows the same redirects.
- **An upload takes a `Put`.** `Storage::put_bytes(key, bytes, &put)`,
  `put_stream(key, &put, stream)` and `presign_put(key, &put, expires)` take
  one `Put`, where the first two took a content type and the third a
  `SignedPut`; `StorageError::Unsignable` is `StorageError::InvalidArgument`,
  which all three answer, before anything reaches the store. The pull
  request's `put_bytes_with_metadata` is `put_bytes` with
  `Put::with_user_metadata`.
  ([Presigning an upload](https://nestrs.dev/main/storage/#presigning-an-upload))
  **Breaking:** pass `&Put::new(content_type)` and match `InvalidArgument`
  (upgrading, step 17).
- **A soft delete stamps a live row alone, and hands `before_save` the row as
  loaded.** `Repo::soft_delete(model)` takes the loaded `Model` of an entity
  declared `soft_delete` and stamps the `deleted_at` it declares, where it took
  any active model and a column, so an update's columns could ride under the
  `Delete` scope. `before_save` sees the row as loaded, before the stamp, and a
  tombstone is left as it stands, with no `after_save`; `Deletable::delete`
  files `row soft-deleted` only when it stamped.
  ([Soft-deleting rows](https://nestrs.dev/main/seaorm/#soft-deleting-rows))
  **Breaking:** `Repo::soft_delete(model, column)`, or one handed an active
  model, no longer compiles — pass the loaded `Model`; an entity not declared
  `soft_delete` has none. A `before_save` telling a delete by `deleted_at` reads
  it unset, and an `after_save` counting deletes is not run on a repeat
  (upgrading, step 14).
- **`soft_delete`'s `deleted_at` is `Option<DateTimeWithTimeZone>`, and no
  update input carries it.** `#[expose(..., soft_delete)]` refuses another
  `Option` at compile time — `Option<DateTimeUtc>`, a naive time — where `Repo`
  panicked setting the stamp, and refuses
  `input(update)` on that column, which every edge would have answered with a
  `500`. **Breaking:** declare it `Option<DateTimeWithTimeZone>` (both are
  `timestamptz`: no migration) and drop `update` from its `input(…)`
  (upgrading, step 14).

- **Every HTTP response stating no `Cache-Control` is sent `Cache-Control:
  no-store`**, the edge's and the CORS layer's included. OWASP's REST Security
  Cheat Sheet asks it on every API response; RFC 9111 lets a cache keep one
  that states nothing. `HttpSecurityHeaders` gains `cache_control`, read from
  `<PREFIX>_HTTP__SECURITY_HEADERS_CACHE_CONTROL` like its siblings, `off`
  dropping it.
  ([Setting the security headers](https://nestrs.dev/main/http/#setting-the-security-headers))
  **Breaking:** a route meant to be cached states its own `Cache-Control`, on
  its `304` too, or the deployment sets the variable to `off` (upgrading, step
  13).
- **`#[http_code]` takes a final status, `200..=999`**: an interim one (`1xx`,
  RFC 9110 §15.2) is no answer a route ends on, and is a compile error naming
  the range. ([Fixing the status on the route](https://nestrs.dev/main/http/#fixing-the-status-on-the-route))
  **Breaking:** a route declaring `#[http_code(100..=199)]` declares the final
  status it answers (upgrading, step 12).
- **`nest-rs-mcp` requires rmcp 3.12**, a minor of a public dependency. 3.12
  answers a body typed JSON that is no JSON-RPC message with a `400` of its own,
  which `nest-rs-mcp` reads and answers as before: no `id`, `-32700` (Parse
  error) or `-32600` (Invalid Request) in its code's words, under
  `{"code":"INVALID_ARGUMENT"}`, never serde's sentence.
- **A Redis connection's lines of the default instance carry no `instance`**,
  where they carried `instance = ""`: a field that holds nothing is left out,
  as every other optional field of a line is, and a named instance's lines
  still say it (`instance = "cache"`). **Breaking** for a log filter, query or
  alert on `nest_rs::redis` matching `instance=""`: match the field's absence.
- **`RedisModule::<Cache>` in `imports`, the turbofish the published release taught, is refused** at
  its `::`, naming the type to write. **Breaking:** write a module of a named
  instance as its type, `RedisModule<Cache>`.
- **A data driver's handle says what it holds, and nothing it owes has a
  default.** `nest_rs::database::Executor` is one method, `holds()`, answering
  `Holds::Pool` over a `HeldPool` — `transaction`, the block `atomic` opens there,
  and `outbox`, what a cancel reaches — or `Holds::Transaction` over a
  `HeldTransaction` — `after_commit`, `savepoint` and `outbox`, what a push is
  written into. The port reads `atomic`, `after_commit`, a resilience attempt's
  savepoint and a push's outbox off that answer, so a driver leaving one out no
  longer compiles: with the defaults the published release gave it, it dispatched events before its `COMMIT`
  and filed jobs its rollback undid, and a savepoint left to a default would have
  committed a failed attempt's writes beside its retry's. `atomic` answers
  `AtomicError::Unsupported` only outside any unit of work. **Breaking** for a
  data driver implementing `nest_rs::database::Executor`: answer `holds()` —
  `Holds::Pool` over a type implementing `HeldPool` (`transaction`, `outbox`), or
  `Holds::Transaction` over one implementing `HeldTransaction` (`after_commit`,
  which holds the work and hands nothing back, `savepoint`, `outbox`) — every
  method required, the outbox through the new `Outbox` (`write`) and
  `OutboxKept` (`remove`, `remove_unique`) traits, and recover your handle with
  `executor.holds().downcast_ref::<T>()`: `as_any`, `non_transactional`,
  `atomic`, `write_outbox`, `remove_outbox` and `remove_outbox_unique` are gone.
  An app changes nothing: `atomic`, `after_commit`, `Jobs::push` and `cancel`,
  `#[resilient]` and `Repo` keep their signatures.
  ([Writing a database driver](https://nestrs.dev/main/database/writing-a-driver/))
- **`Problem` is the one vocabulary an edge reads in a handler's error chain.**
  A resolver, gateway handler, tool or interceptor whose error chain holds a serde
  error answers `INTERNAL`, its chain filed at `error`, on every edge, where
  GraphQL, WebSocket and MCP answered `INVALID_ARGUMENT` and filed nothing: a
  partner's answer that did not decode was blamed on the client and hidden from
  the operator, while HTTP answered `500` and filed it. A handler decoding its
  client's own text says so —
  `serde_json::from_str(&text).map_err(|e| Problem::from(DecodeError::from(e)))?`
  answers `400` under `INVALID_ARGUMENT`, where it failed and never the value. A
  `PipeError` carries the `Problem` it
  answers (`PipeError::problem`, and it implements `ToProblem`), so a refusal a
  handler returns, bare or wrapped in its own error, answers `400`
  `INVALID_ARGUMENT` on HTTP too, where it answered `500`, and a line says it as
  `<message>: 400 INVALID_ARGUMENT`; a queue job whose method returns one, bare
  or wrapped, dead-letters at its first attempt as any client error does, where
  it was retried within its budget; and an exception filter whose
  `type Exception = Problem` reads a chain catches a pipe's refusal it found
  there, a per-argument one on GraphQL and MCP and a global data pipe's on
  WebSocket included. An HTTP interceptor failing with the
  framework's `DecodeError` — a `QueueError::Serialize` — answers `500`, where it
  answered `400`. **Breaking:** `DecodeError::in_chain` is gone; a handler
  decoding its client's own text by hand says so as above, and a client reading
  `INVALID_ARGUMENT` for an upstream's unreadable answer reads `INTERNAL`.
- **On MCP, a `Problem` under `INVALID_ARGUMENT` answers JSON-RPC's
  `invalid_params` (`-32602`)**, a `422` included, as a pipe's refusal already
  did; any other `4xx` stays `invalid_request` (`-32600`), a `5xx`
  `internal_error`. **Breaking** for an MCP client reading `-32600` for an
  argument a tool refused: it reads `-32602`.
- **A `SafeLink` names the type it says**: `SafeLink::of(&say)`, over
  `fn(&T) -> Option<String>`, the function submitted by reference. Core reads `T`
  for every sayer — bare, behind an `Arc` or a `Box`, through an `Arc<dyn Error>`,
  and inside an I/O error holding one — so a sayer downcasts nothing, and a
  package's no longer leaves its type said by its `Display` behind a pointer it
  did not read. An I/O error holding an error a `SafeLink` claims
  (`io::Error::other(DbErr)`) is said by that sayer, where the held error's own
  sentence was said. A type has one sayer: two functions claiming one refuse the
  boot, naming the type and both (`ContestedSafeLinkError`, read where the app is
  built, before any module collects), where one of them went quiet; one function
  linked twice is one sayer. **Breaking** for a package or an app submitting a
  `SafeLink`: `SafeLink::new(say)` over `fn(&dyn Error) -> Option<String>` is
  gone. Name the type and submit the function by reference —
  `fn say(error: &AcmeError) -> Option<String>`,
  `nest_rs_core::inventory::submit! { nest_rs_core::SafeLink::of(&say) }` — one
  entry per type, with no downcast and no `link_as` of its own; a sayer over
  `&dyn Error` does not compile (`E0277`).
  An app that submitted its own `SafeLink` over `reqwest::Error` drops it, or
  claims an error type of its own holding reqwest's as its `#[source]`.
  ([Writing a database driver](https://nestrs.dev/main/database/writing-a-driver/#when-the-backend-fails))
- **An attribute on a GraphQL operation applies to the method you wrote**, as on
  a route's handler, no longer to the field `#[operations]` generates. The macro
  takes off a method only what it consumes — its role, its posture, its layers,
  `#[meta]` and async-graphql's `#[graphql(…)]` — and leaves every other
  attribute there, as written and in order, on a query, a mutation, a
  subscription, an entity or a field resolver alike, a parameter keeping every
  one but `#[graphql(…)]`: a decorator under any name and any `#[cfg_attr]`, an
  instrument reading the method's own `self` and an attribute of the app's own
  apply to the method. The field carries what describes it to async-graphql:
  `#[graphql(…)]`, the docs, each `#[cfg]` and each `#[allow]`, an `#[expect]` as
  an `#[allow]` of the same lints. **Breaking:** a `#[tracing::instrument]` that
  named the field's parameters skips the method's own — `skip_all`, or its
  `Scoped<T>`, `Piped<P>` and `&Context` parameters by name; rustc's `E0277`
  names the one with no `Debug` — and spans the method's body, after the guards,
  the gate and the pipes, which the request's `graphql.field` span covers, its
  `err` recording the method's own error. A `deny`, `warn` or `#[cfg_attr]`'d
  lint level on an operation now holds its body. Rust's `#[deprecated]` on an
  operation is refused: write `#[graphql(deprecation = "…")]`, which the schema
  and its introspection show. A `#[graphql(…)]` inside a `#[cfg_attr]`, which no
  macro read, is refused: write it plain, and put the condition on the method as a
  `#[cfg]`. ([Keeping your own attributes on an operation](https://nestrs.dev/main/graphql/#keeping-your-own-attributes-on-an-operation))
- **A `nest_rs::database::atomic` block dropped before its `SAVEPOINT` was
  answered leaves its unit as it was.** Cancelled (a timeout, a `select!`)
  while its unit waited for a connection, for its `BEGIN` or for the block's
  `SAVEPOINT`, a block left its unit unable to commit, though no
  statement of its own had run; the unit now commits what it wrote beside
  the block. A block dropped before any of these already left its unit as it
  was, and one dropped once its `SAVEPOINT` was answered still leaves
  what it sits in unable to commit: its unit when it sits directly in it, and
  otherwise the block or savepoint it is nested in alone, the unit going on to
  commit what it wrote beside it. An app that relied on such a cancellation to
  refuse its unit's commit answers an error from the unit instead.
- **`nest_rs_reqwest` claims reqwest's errors as a `SafeLink`**, so an error chain
  holding one says it without the URL the request was sent to, whose path and
  query hold what the caller sent: its kind in reqwest's words and, for a status,
  its class and its numeric code (`HTTP status server error (503)`), never the
  reason phrase or a word the dependency wrote. Beneath it is said only what a type
  the crate reads tells, an I/O error's sentence or kind and a decode failure
  without its value, a failure of TLS in rustls's own words where they quote
  nothing the peer wrote (the alert a peer refusing the handshake sent, by its name;
  a port that speaks no TLS; a peer sharing no version or suite), a constant
  sentence for a timeout, a failed lookup, a closed connection, too many redirects,
  a scheme reqwest does not speak, a header `http` refused and a proxy that opened
  no tunnel, a certificate
  the client refuses by the constant reason rustls gives
  (`invalid peer certificate: BadSignature`, `: UnknownIssuer`,
  `: CaUsedAsEndEntity`,
  `: certificate does not allow extended key usage for server authentication`,
  `: certificate expired`), never the names, dates, usages or identifiers it
  holds, or a cause another crate's `SafeLink`
  claims, as that crate says it: a response body the policy cut says the policy's own sentence, and an HTTP/2 `GOAWAY` is said
  without its debug data in a program linking `nest-rs-http`; a cause of another
  type is not said, so a line holds none of hyper's other reasons, HTTP/2's other
  codes, a rejected Encrypted Client Hello or rustls's catch-alls. The error is read
  through an `Arc`, a `Box` or an `Arc<dyn Error>` around it, and inside an I/O error
  holding one, one pointer deep. An app's own `SafeLink` of `reqwest::Error` beside
  it refuses the boot: an app wording reqwest's errors its own way claims an error
  type of its own holding one as its source. reqwest-middleware's error is said as
  the error it holds: reqwest's as above, and a middleware's own failure by its
  sentence, each URL in it cut to its origin, a status reqwest's sentence says
  cut at its code and nothing said after it, and a reason phrase reqwest's `{:?}`
  quotes told `ReasonPhrase(..)`, as a resilience policy's lines tell one. **Breaking** for a log filter, query
  or alert: the published release said that sentence whole, so one matching a
  path there matches the origin (upgrading, step 10). An error handing reqwest's sentence on as its own
  (`#[error(transparent)]`) holds it as no link: on a resilience policy's lines its URL is cut to its origin and its status to its code, its
  causes said as they write themselves, and on an edge's own line nothing is cut.
  No reply carries such an error's sentence: an `HttpError::new(e, status)` over
  one answers its status's problem with no `detail`, the error kept as the cause:
  filed for the operator behind a `5xx`, read by an exception filter alone behind a
  `4xx`.
- **A health indicator's check runs under a `nest_rs::core::Deadline`**, the sooner
  of `<PREFIX>_HEALTH__INDICATOR_TIMEOUT_MS` and
  `<PREFIX>_HEALTH__PROBE_DEADLINE_MS` from the probe's start, or its request's when
  that is sooner. The two cuts and their reasons are unchanged; a check
  that reads `ambient::<Deadline>()` reads that instant, where
  it read none. A call a check makes under a resilience policy ends there, a
  timeout its breaker counts: a decorated indicator then reads `check failed`,
  filing `health indicator failed`.
- **Every page, generator and boot remedy writes a module of a named instance as
  its type**, `RedisModule<Cache>`, where the published release taught `RedisModule::<Cache>`.

- **A tick or a listener failing with a `503` is filed at `warn`**, as every
  edge files a `503` it answers: `scheduled job failed; unavailable` and `event
  listener failed; unavailable — dispatch continues with the next listener`, the
  `503` the one an exception filter answered or the failure's chain carries — a
  resilience policy's refusal among them, every occurrence while a breaker stays
  open. Each was `scheduled job failed` or `event listener failed — dispatch
  continues with the next listener` at `error`. **Breaking:** a filter or an
  alert on those lines' level or message reads the new pair.
- **nestrs.dev serves the latest release at its bare URL**, and the unreleased
  work under `/main/`, behind a banner saying so; a version select on every page
  leads to the same page on another line, or to that line's home where it has
  no such page. It touches no API.
- **A page of the latest release answers under its line's name too**:
  `https://nestrs.dev/7.x/<page>` leads to the same page while 7.x is the
  latest and stays that line's page once a newer major is, a `#fragment`
  included. Each crate's README and rustdoc link the site under the line the
  crate ships in, `nestrs --help` and `nestrs about` name the CLI reference
  there, and a scaffold's `.env.example` names its pages by `nestrs docs`.
- **`nest_rs::config::read` fills a config's default instance, through a reader
  of the namespace the config declares**, case aside. A reader of another one
  answered whatever was set there and, misspelled or left from another load,
  nothing: the config's defaults then stood for what was set, and no line said
  so. It is refused where `read` is called, as `ConfigError::ForeignNamespace`,
  naming the config and both namespaces. A named instance's config is read with
  **`nest_rs::config::read_for::<Marker, _>`**, through a reader of that
  instance's namespace, and answered as `Instanced<Marker, C>`, the type its
  module holds, so it is seeded as it is.
  ([Writing a config source](https://nestrs.dev/main/configuration/writing-a-source/#seeding-a-named-instance))
  **Breaking** for a `main` or a test calling `read` through a reader of another
  namespace, one whose variables it did read included: build the reader for the
  config's own, or declare the instance and read it with `read_for` (upgrading,
  step 18).
- **`#[expose]` refuses a key nothing reads**, at the key, naming what to add or
  drop: `service` and `complex` without `graphql`; `input` on the primary key, on
  a column `timestamps` stamps at that write or on an `ignore`d field; `validate`
  on a field no input carries; `default` and `nullable` on an `ignore`d field; an
  empty `input()` or `validate()`. A rule that checked nothing read as one that
  ran.
  ([Declaring an entity](https://nestrs.dev/main/seaorm/#declaring-an-entity))
  **Breaking** for an entity writing one, `nestrs g resource` having written
  `service` with no `graphql` (upgrading, step 20). `complex` without the flag, and
  `input` or `default` on an `ignore`d field, did not compile already, and are now
  told so at the key.
- **`#[routes]` refuses Rust's `#[deprecated]` under a `#[cfg_attr]` too**, naming
  `#[api(deprecated = "YYYY-MM-DD")]`, where only the plain attribute was refused.
  ([Deprecating a route](https://nestrs.dev/main/openapi/#deprecating-a-route))
  **Breaking** for a handler carrying one (upgrading, step 21).
- `nestrs g resource` names no service on the entity it writes, and
  `nestrs g graphql` writes `service = …` beside the `graphql` flag, the one that
  reads it, where the entity names none.
- **A Server-Timing metric's name is a `MetricName`**, a constant checked as it
  compiles, which `Timings::record` and `Timings::record_with_desc` take: a name
  that was no header token was dropped from the header with nothing said, and every
  recorded entry now reaches it.
  ([Recording a sub-step](https://nestrs.dev/main/server-timing/#recording-a-sub-step))
  **Breaking** for every call naming a string (upgrading, step 23).
- **A required scope is a `Scope` on every edge**: `Denial::insufficient_scope`,
  `RequiredScopes::new` and `ProtectedResourceMetadata::insufficient_scope_challenge`
  take one, and `Denial::required_scopes`, `RequiredScopes::as_slice` and
  `Ability::missing_scopes` answer one. A string outside RFC 6749 §3.3's grammar was
  left out of the challenge with a `warn`, which is gone with the case it said.
  ([Refusing with a status](https://nestrs.dev/main/guards/#refusing-with-a-status))
  **Breaking** for a guard or a test naming a scope as text (upgrading, step 25).
- **The protected resource and its issuers are written in RFC 3986's characters.** The
  boot refuses, naming the setting and never the value, a character no URI holds, a
  `%` that opens no escape and a percent-encoded host, and a resource whose path's
  escapes are not UTF-8, which no route could serve. `Problem::with_type` refuses such
  a `%` too, as the `const` compiles.
  ([Wire it in](https://nestrs.dev/main/oauth-resource/#wire-it-in))
  **Breaking** for a deployment setting such a URI, whose authorization server mints
  the new spelling with it, and for such a `type` (upgrading, step 26).
- **Each URI of the protected resource's document is a URL a client can open.** RFC 9728
  publishes them for clients, so the boot refuses a URI a client's URL parser refuses, in
  the resource, each issuer and the documentation, policy and terms URLs: a port or an
  IPv6 host it cannot read (an unfilled `$PORT`), and, in the last three, a value that is
  no `https` or `http` URL.
  ([Describing the resource](https://nestrs.dev/main/oauth-resource/#describing-the-resource))
  **Breaking** for a description URL written without its scheme, or as a `mailto:`
  (upgrading, step 26).
- **The test kit takes a header's value as its bytes**: `TestRequestBuilder::header`,
  `TestResponse::assert_header`, `TestResponse::assert_header_all` and
  `WsSocketBuilder::header` send and compare text outside ASCII, whatever release of
  `http` the app resolves.
  ([Sending a request](https://nestrs.dev/main/testing/#sending-a-request))
  **Breaking** for an integer, written as its text (upgrading, step 27).
- **A name holds what it takes to find its file and to tell it from its siblings, and
  nothing more**, in the framework, the demo and what the generators write. Ten public
  types take the name their file gives: `AuthzGuard` for `AbilityGuard`,
  `ColumnsRefusedError`, `JobTimeoutError` for `JobTimedOut`, `UnhonouredError`,
  `TrustedProxyError` for `NotATrustedProxy`, `QueueOutboxModule`, `QueueOutboxConfig`,
  `QueueOutboxSetup`, `RedisThrottlerStore` and `InMemoryThrottlerStore`. Two interceptors
  are named for theirs on the boot's lines: `ServerTimingInterceptor` and
  `OAuthResourceChallengeInterceptor`.
  ([Reading a name](https://nestrs.dev/main/architecture/#reading-a-name))
  **Breaking** for code naming one, and for a log filter on a `guard`, a `layer` or a
  throttler's failure (upgrading, step 29).
- **A capability no table holds is declared `#[capability]`**, with the shape, the
  refusals and the class gate `#[subject]` had: a subject is the caller a token names in
  its `sub`. A rule grants what is `Grantable`, where it was a `Subject`, and narrows what
  is `Narrowable`, where it was a `RowSubject`; `MalformedRuleError` names its `entity`.
  `nestrs g graphql` and `nestrs g mcp` write `capability.rs`.
  ([Declaring a capability](https://nestrs.dev/main/authz/#declaring-a-capability))
  **Breaking** for every `#[subject]`, and for code naming one of the traits or the field
  (upgrading, step 29).
- **A denial's line says whether it names an `entity` or a `capability`**, and a withheld
  rule's with it, where both said `subject`. An invalid rule's line says `entity`,
  `ability rule predicate does not match its keyed subject — failing closed` says
  `keyed entity`, and `a bound subject cannot be loaded` reads
  `a bound row cannot be loaded`.
  ([One class gate on every edge](https://nestrs.dev/main/authz/#one-class-gate-on-every-edge))
  **Breaking** for a log filter, a query or an alert on `subject` or on either message
  (upgrading, step 29).
- **`bin`, `lib`, `main`, `indicator`, `exception_filter`, `exception_filters`, `guards`,
  `interceptors`, `input`, `inputs`, `mail`, `mails` and `capability` are reserved words**,
  refused in any case for a module and for an `#[instance]`, and `filter` and `subject` are
  free again.
  ([What a folder may not be called](https://nestrs.dev/main/architecture/#what-a-folder-may-not-be-called))
  **Breaking** for an `#[instance]` holding one, or `OAuth` (upgrading, step 30).
- **`#[instance]` refuses a marker reading `default`**, the word a setting names the default
  instance by, as `<PREFIX>_MAIL__FALLBACK=default` does.
  ([A mailer standing in for another](https://nestrs.dev/main/mail/several-mailers/#naming-a-fallback))
  **Breaking** for an `#[instance]` named `Default` (upgrading, step 30).
- **`nestrs g auth` writes `authn/guard.rs` and a module of its own for the development
  token route**, `dev_token/`, whose `DevTokenHttpModule` the app imports; the route is
  unchanged. `nestrs g queue` writes its payload in `commands/`, and a generated listener's
  method is named for its event, `on_post_changed`.
  ([Adding the auth adapter](https://nestrs.dev/main/cli/#adding-the-auth-adapter))
- **`nestrs g queue` drains the queue its port declares, and `nestrs g events` listens for
  the event its port publishes**, writing neither again.
  ([Taking the contract a port declares](https://nestrs.dev/main/cli/#taking-the-contract-a-port-declares))
- **`nestrs g entity` writes into the layout the port's `mod.rs` declares**, `entity.rs` or
  `entities/`, and no generator gives a module a second file or joins one no `mod` line
  declares: the run refuses, naming the file.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- **`nestrs g entity` writes the entity it moves from the crate's root**,
  `crate::posts::service::PostsService` and `pub(in crate::posts)`, where it lengthened
  each `super::` by a level.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- **A payload or a checkpoint holding a `Secret` is refused on a queue stored in clear**, with
  `QueueError::ClearSecret`, where the word `<redacted>` was stored and its handler read it as
  the secret. An encrypted queue stores what the `Secret` holds, encrypted, so `Secret<T>`
  serializes only where `T` does.
  ([Encrypting a queue](https://nestrs.dev/main/queue/#encrypting-a-queue))
  **Breaking** for a job carrying one, and for a serialized `Secret` of a type that does not
  serialize (upgrading, step 35).
- **Every app with a queue, the rate limiter, an OAuth client or a social provider reads the
  namespace `encryption`**, set or not.
  **Breaking** for a `#[config]` of the app's own on it, and for an app setting
  `<PREFIX>_ENCRYPTION__KEY` to anything but 32 bytes in base64 (upgrading, step 35).
- **A queue says whether it is encrypted**: `Jobs::new` takes the `Encrypter` a push uses,
  `Queue` gains `ENCRYPTED` and `Destination` `encrypted()`, neither with a default, so none
  stores in clear for having forgotten.
  ([The binding](https://nestrs.dev/main/queue/writing-a-driver/#the-binding))
  **Breaking** for a call to `Jobs::new`, and for an implementation of `Queue` or
  `Destination` written by hand (upgrading, step 35).
- **A queue driver says of every delivery how long ago it first handed the job back**:
  `Delivery::with_deferred_for` takes an `Option<Duration>`, `None` for a job never handed
  back. A driver calling it only once it had an instant had a job delayed past a day
  dead-lettered at its first delivery to a worker that could not read it. A backend not
  declaring `DelayedPush` is counted from the push whatever it says, and `queue_kit!` holds
  both with a case of its own and a required `KitBackend::age`.
  ([Keeping a job's first hand-back](https://nestrs.dev/main/queue/writing-a-driver/#keeping-a-jobs-first-hand-back))
  **Breaking** for a queue driver (upgrading, step 35).
- **`NEWER_RELEASE_WAIT` and `NEWER_RELEASE_PATIENCE` are `UNREAD_WAIT` and
  `UNREAD_PATIENCE`**, since a job encrypted under a key its worker does not hold waits as a
  newer release's does.
  ([Rolling deploys](https://nestrs.dev/main/queue/#rolling-deploys))
  **Breaking** for a use of either (upgrading, step 35).
- **A job is at most 2 MiB of JSON**, its checkpoint too, on every queue:
  `QueueError::TooLarge` refuses a longer one before anything is stored. One held several
  times its size in every process that wrote, relayed or ran it.
  ([Declaring a queue](https://nestrs.dev/main/queue/#declaring-a-queue))
  **Breaking** for an app pushing a longer one (upgrading, step 38).
- **An outbox's claim is bounded in text**: `OutboxStore::claim` takes `bytes` beside `limit`.
  ([The outbox](https://nestrs.dev/main/database/writing-a-driver/#the-outbox))
  **Breaking** for a database driver keeping an outbox (upgrading, step 38).
- **The rate limiter on Valkey counts under the app's encryption key**, one secret fewer to
  make, hold and rotate: a bucket is the first 128 bits of its caller's keyed hash under
  `<PREFIX>_ENCRYPTION__KEY`, and `<PREFIX>_THROTTLER__PSEUDONYM_KEY` goes, with
  `ThrottlerConfig::pseudonym_key`. The counters start again once. A policy pinned in code no
  longer takes the key off a `.env` file.
  ([Setting the encryption key](https://nestrs.dev/main/redis-throttler/#setting-the-encryption-key))
  **Breaking** for an app counting on Valkey, or in a store of a community's (upgrading, step 36).
- **An app signs people in through a third party with no key that signs tokens.**
  `OAuthClient` holds the `Encrypter` its flows are kept with: `new` takes it, `authorize` and
  `callback` take no `JwtService`, and `callback` is a method. `SocialProvider::authorize`,
  `SocialRegistry::authorize` and `SocialStrategy::new` lose the same argument, and
  `resolve_provider` hands its closure the `Encrypter`.
  ([Redirecting to the provider](https://nestrs.dev/main/oauth-client/#redirecting-to-the-provider))
  **Breaking** for a call to any of them (upgrading, step 36).
- **`OAuth callback rejected` has one set of fields**: `reason`, which gains `expired`,
  `provider`, and `error`, the whole chain.
  **Breaking** for a query on `token_reason` or `expected`, which are gone (upgrading, step 36).
- **A `#[config]` states `ProviderResidency`**, as every decorator building what the
  container holds does, so it hosts `#[hooks]` with no line of its author's.
  A `Config` implemented on a struct without the decorator states it by hand.
  **Breaking** for an `impl ProviderResidency` written beside a `#[config]`, and for such an
  `impl Config` without one (upgrading, step 37).
- **An interceptor or an exception filter written for one edge names its view**,
  `impl Interceptor<HttpView> for …`, and the compiler refuses it on another edge's host, where
  it ran and found nothing to read. `cx.view()` is that edge's view, with no `Option`. One
  naming no view runs on every edge. `Layer::serves` is gone, and the app's list says the
  edge, `GlobalInterceptors<(AuditHttpInterceptor,), HttpView>`, as
  `#[interceptor(stage = unit, view = HttpView)]` does.
  ([Naming its edge](https://nestrs.dev/main/fundamentals/interceptors/#naming-its-edge))
  **Breaking** for an `impl Layer` writing `serves`; a layer writing none compiles as it was
  (upgrading, step 39).
- **A row is read by any UUID.** A route bound with `bind`, a `#[crud]` operation and an MCP
  resource take an id of any version, where they took a v7 alone, so a table whose keys
  another system drew is read by them too. GraphQL says `id must be a UUID` of what is none.
  ([Binding a route to a row](https://nestrs.dev/main/authz/#binding-a-route-to-a-row))
  **Breaking**: an id of another version answers its row, a `403` or a `404`, where it
  answered `400`; `nest_rs::seaorm::graphql::parse_v7` is `parse_id`, and
  `nest_rs::core::UUID_V7_REQUIRED` is gone (upgrading, step 41).
- **`#[crud]` lists a resource under its host's own name.** `CountriesResolver` serves
  `countries`, where it served `countrys`, its singular and an `s`, and a controller's default
  summary reads `List Countries`, where it read `List Country`. `singular` and `plural`, which
  7.1 added, still write what the name cannot give.
  ([Mounting the GraphQL twin](https://nestrs.dev/main/seaorm/#mounting-the-graphql-twin))
  **Breaking** for a GraphQL client asking the old name, and a pinned OpenAPI document moves by
  its summaries (upgrading, step 42).
- **A test names the policy its socket's ability stands for.**
  `app.graphql_socket().ability::<AuthzAbility>(ability)` holds that factory's rules alone, where
  the ability stood for every policy: an `AuthzGuard` a resolver names under a second factory
  withheld nothing, and a test read a column the app withholds.
  ([Driving a GraphQL subscription](https://nestrs.dev/main/testing/#driving-a-graphql-subscription))
  **Breaking**: a suite calling `ability` names the factory, and a test expecting what a second
  policy withholds fails (upgrading, step 44).
- **A refusal's fields and its line speak to two readers.** `Problem::errors`,
  `PipeError::details` and `into_details` answer the sentences their client reads, owned where
  the first two lent them, and a guard's `4xx` files its `reason` and its cause, never the
  message its client is told, which may be in any language.
  ([Answering errors](https://nestrs.dev/main/i18n/#answering-errors))
  **Breaking** for a caller keeping the reference, and for an alert reading a denial's message
  off its `error` field (upgrading, step 49).
- **A resource's check is attached from the kernel.** `IndicatorEntry`, `IndicatorFuture` and
  `IndicatorRun` are `nest_rs::core`'s, beside `ProbeKind`, so a package attaches one without the
  `health` feature. `nest-rs-redis`, `nest-rs-seaorm` and `nest-rs-storage` attach theirs whatever
  features are on.
  ([Attaching a check from a module](https://nestrs.dev/main/health/#attaching-a-check-from-a-module))
  **Breaking** for a module importing the three names from `nest_rs::health`, and for a manifest
  naming the `health` feature of one of those crates, which is gone (upgrading, step 50).

### Security

- **An input runs the rules of all it holds.** A type's rules ran where it was an argument, and
  nowhere where it was a field, until `#[validate(nested)]` was written on it: leaving it out
  compiled, and let in what the type refuses. An `#[input]`, a `#[config]` and an `#[expose]`d
  entity's inputs now run them at any depth, through an `Option`, a list, a map, a pointer and a
  tuple, and `#[validate(skip)]` is the line that says they do not. A `Box` or a `Secret`
  around one value is held to its rules as an argument too. What would run no rule and say
  nothing does not compile: a value written where nothing reaches it, such as an address in a
  tuple beside a date, as a field or as an argument, and a `context`. A `schema` judges the
  whole once every field passed, where it ran before what they hold and could read a value its
  own rules refuse.
  ([Validating a body](https://nestrs.dev/main/pipes/#validating-a-body))
  **Breaking**: what a client sent and was let in is refused, `nested` is a compile error, and
  a refusal names the field `r#type` as `type` (upgrading, step 51).
- **A sign-in's cookie is encrypted for your app alone.** It was a token signed with the key
  that signs access tokens, under the same issuer and audience: whoever held it read the
  flow's `state` and PKCE verifier, and a verifier that skips a token's `typ`, as RFC 8725
  §3.11 warns some do, took it for an access token. It now goes under
  `<PREFIX>_ENCRYPTION__KEY` and shows nothing but which key.
  ([Carrying the transaction in a cookie](https://nestrs.dev/main/oauth-client/#carrying-the-transaction-in-a-cookie))
  **Breaking** for an app with an OAuth client or a configured social provider: its boot is
  refused without the key, and a sign-in begun before the deployment starts again
  (upgrading, step 36).
- **An empty storage key is refused.** `Storage` took it for the bucket's own address:
  `get_bytes("")` answered the listing of its objects, and `presign_get("")` signed a URL
  giving it to whoever holds the URL. Every call naming one object now refuses a key that is
  empty, or slashes alone, with `StorageError::InvalidArgument`, before anything is sent;
  `list("")` still lists everything.
  ([Storage](https://nestrs.dev/main/storage/#listing-and-deleting))
- **No statement of the framework calls what another role left on the app's
  `search_path`.** Postgres prefers the function or the operator that takes the arguments
  exactly as given, wherever it stands on that path (CVE-2018-1058). A role that may create
  in one of its schemas, every role in the `public` of a database upgraded from Postgres 14
  or older, could have its own code run as the app's role: as a unit kept its jobs in the
  outbox, as the relay filed them, as a job claimed an occurrence through Postgres, and at
  the boot. Each argument now has the type the server's own takes. A query of your own is
  still open to it: take the right back
  ([Who may create in the database](https://nestrs.dev/main/security/threat-model/#what-the-framework-does-not-do)).
- **A guard bound on a GraphQL field or entity decides there, whatever `GlobalGuards` lists.**
  Bound on a `#[field_resolver]` or an `#[entity]`, or on the resolver serving it, a guard was
  dropped there where the app's pool listed it too: the pool had run it at the root field, or
  at `_entities`, and decided about that one. Beneath a `#[public]` query, a field its author
  had closed answered anyone. A `#[meta]` on an `#[entity]` or its resolver, a role or a rate
  limit, was read by nothing where the pool alone listed its guard: a pooled guard that may
  read it now runs there too, once per reference. 7.0.12 ran the whole pool there, so a pooled
  `ThrottlerGuard` counted every reference, whatever that `#[meta]` was. A rate limit written
  in both places counts each call of the field or the entity, as it did where no pool listed
  it: keep it in one.
  ([Reading the parent](https://nestrs.dev/main/graphql/#reading-the-parent-a-field-is-handed),
  [guarding the fields a router
  calls](https://nestrs.dev/main/graphql/#guarding-the-fields-a-router-calls))
- **A field holding what the container provides is refused without `#[inject]`.** Held by
  value, bare or in an `Option`, a provider, a `#[config]` or a type a framework module
  provides was filled with its `Default` in silence: a config blind to its environment, a
  guard with an empty list, a service that was `None` for good. It is a compile error at the
  field, on every struct a decorator builds, giving the line to write, in the words an
  `Arc` without `#[inject]` is refused in. A provider the app registers by hand is refused
  too once it states `ProviderResidency`.
  ([Injecting a dependency](https://nestrs.dev/main/fundamentals/providers/#injecting-a-dependency))
  **Breaking** for such a field (upgrading, step 37).
- **A WebSocket gateway's sockets sit in a registry of its own, which no other
  gateway's push reaches.** On 7.x every gateway without a namespace shares one
  registry. Before that line's patch, a gateway open to visitors sat there
  beside gateways behind a guard, and a broadcast or a room emit crossed the two
  postures both ways; the patch refuses that mix at boot, and gateways
  identifying their callers by different guards still share it. Each gateway now
  holds its sockets, rooms and connection numbers in `WsServer<TheGateway>`, and
  a provider reaches them only by naming the gateway. A connection's id answers
  only in the registry that issued it, a handle is typed by its gateway and lent
  for its unit alone, and `WsClient::emit` files a refused row's line naming its
  event
  ([Isolating each gateway's sockets](https://nestrs.dev/main/ws/#isolating-each-gateways-sockets)).
  **Breaking:** `nest_rs::ws::Global`, `WsServer`'s default type parameter,
  `#[gateway(namespace = …)]`, `Registry` and `WsClient::registry()` are gone,
  `WsNamespaces` is `WsRegistries`, a handler takes `&WsClient<Self>`, which is
  no longer `Clone`, `ConnId` is no longer a `u64` and `WsView::client()` is
  gone; a broadcast that counted on another gateway's sockets reaches its own
  gateway's alone, and a connection's number, its text and `Peer::connection`
  included, no longer tells apart the connections of gateways that shared a
  registry (upgrading, step 19).

- **A presigned `PUT` signs a `Put`'s user metadata**, each entry beside its
  type, and `PresignedRequest::headers` lists every one for the uploader to
  send verbatim. A store's verifier may fold Unicode whitespace padding a
  signed value: RustFS 1.0.5 then keeps the value as an RFC 2047 encoded-word,
  which `head` returns as is, so an app comparing what it reads with what it
  signed sees a mismatch, never a value of the uploader's choosing.
  ([Tagging an upload with user metadata](https://nestrs.dev/main/storage/#tagging-an-upload-with-user-metadata))
- **`presign_put` refuses a type or a user metadata value holding a space or a
  comma.** SigV4's canonical form signs a value with each run of spaces made
  one and a header's lines joined by commas, so a URL signing
  `text/plain; charset=utf-8` let its uploader send another spacing, or two
  lines, the app never signed. **Breaking:** write `text/plain;charset=utf-8`
  (upgrading, step 17).
- **A type or user metadata value holding two spaces in a row is refused by
  every upload call**, which object_store signs squeezed to one.
- **`put_bytes` and `put_stream` refuse a content type no header carries as
  written** — a control character, a byte beyond ASCII, a blank or padded
  value — with `InvalidArgument`, on every store. On `s3://` one holding CR, LF
  or DEL panicked inside the upload and the others reached the store;
  `memory:///` stored each.

- **An update leaves its row inside the caller's grants, or is refused and undone.**
  `Repo::update` and `Repo::update_many` read an `Update` rule's `.when` on the row as it
  was, never on the row written, so an update could hand a row to another tenant. The
  statement now answers whether the row as stored, its triggers' and generated columns
  included, still meets the grants: `RepoError::Forbidden`, a `403`, where it does not. A
  state an update may leave, a draft being published, goes in the rule's new `.from`
  ([Leaving a state](https://nestrs.dev/main/authz/#leaving-a-state)). A second `.when` or
  `.fields` on one rule narrows it, where it replaced the first, and a rule holding a
  malformed relation at any depth fails `build()`, where a negated one matched every row.
  **Breaking** for an update leaving the state its own `.when` names, and for one entering a
  denial's: `cannot(Action::Update, …)` on archived posts let a post be archived, and now
  answers `403` unless said in `.from` (upgrading, step 34). A refusal also leaves the
  transaction it ran in unable to commit, unless `atomic` holds the update, and on the pool
  an update under a `.when` runs in a transaction of its own.

- **A write naming another tenant tells no key held there.** Over a key
  `UNIQUE (org_id, slug)`, a create, a `Repo::update` or a `Repo::update_many` setting
  `org_id` to an org its caller's grants do not hold met the key before the grants were
  checked: a `409` where that org held the slug, a `403` where it did not. Where its own
  values leave an `eq` or an `is_in` of those grants, it is now refused before it is sent,
  with that `403`. What the statement answers above still judges the rest, and the key
  answers first there: a rule asking anything else, a relation among them, and
  [the types only the database compares](https://nestrs.dev/main/seaorm/#when-the-database-refuses).
  So refused, a `Repo::update` of an absent row answers `Forbidden`, where it answered
  `NotFound`, and a `Repo::update_many` matching no row does too, never `0`; neither leaves
  its transaction able to commit outside an `atomic`. **Breaking** for a service matching
  that `NotFound`, and for a `BEFORE` trigger rewriting such a value into the caller's own:
  move that line to the entity's `before_save` (upgrading, step 34).

- **A write that waited for its row asks its rule of the row as it is.** Where another
  transaction moved a row while a `Repo` write waited for it, a `cannot` through a relation was
  asked of the parent the row had left: a page moved into a locked folder was deleted, though
  no caller may delete a page there, and an update that `.from` bars there was made. So with a
  `has_many` starting from another column than the primary key, and with a `belongs_to` on
  PostgreSQL 19. The rule is now asked of the row as the other transaction left it, by
  `delete`, `soft_delete`, `update` and `update_many`. A row moved between two parents its
  caller may both reach was left out of the write, and is now written. A subquery in the
  condition given to `update_many` had both faults, and holds as a rule now does. What either
  reads in the other table stays as it was when the write began. Also fixed in 7.2.0, but for
  `update_many`, which 7.x has not.
  ([Relational scoping](https://nestrs.dev/main/authz/#relational-scoping))

- **A rule on a relation holds what its relation says.** Where the filter handed to
  `related` is an `any`, the relation's own `on_condition` was one more way into it, so
  the rule reached rows neither names; it now narrows the filter whole. A `has_many` to
  its own table compared each child to itself, so a denial on it barred nothing and a
  grant admitted nothing; it is now asked of the row.

- **`Repo::update` refuses the soft-delete stamp.** An update setting a
  `soft_delete` entity's `deleted_at` to a value is refused, naming its table
  and column, before the caller's grants are read and before anything is sent:
  an `Update` grant deleted a row its `Delete` grant refused. A null stamp
  passes. `Repo::update_many` and `Repo::upsert_unscoped` refuse it too.
  **Breaking** for code deleting a row through an update: call
  `Repo::soft_delete` or `Deletable::delete` (upgrading, step 14).

- **The CORS layer's own answers carry the transport's default headers**: a
  refused origin's or preflight's `403` and an admitted preflight left with
  none of `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, the
  `Cross-Origin-*` pair, HSTS under TLS or `Server`. Every answer the HTTP
  transport writes now takes one header policy. hyper's own `400`, `431` and
  `414` to a request head it cannot read are written before any request
  exists, and still take none
  ([Limits](https://nestrs.dev/main/http/#limits)).

- **The lockfiles resolve serde_json 1.0.157, past RUSTSEC-2026-0649,
  RUSTSEC-2026-0650 and RUSTSEC-2026-0659.** RUSTSEC-2026-0650 was reached:
  every edge parses a request into a `serde_json::Value` before typing it; the
  other two sit on paths nestrs does not call. An app runs
  `cargo update -p serde_json`, its own lockfile deciding the version it builds.

- **Under the `reqwest` feature, beneath a failure of a reqwest client's
  middlewares, every reader of an error's chain answers a resilience policy's
  refusal alone.** Core's chain search, which every edge, the queue and
  `ResilienceError`'s `ToProblem` read, walked past `reqwest_middleware::Error`
  into what a middleware's own failure holds, so an app's error holding one as
  its `#[source]` answered a token fetch's `401` as its client's own credentials
  refused, and a job failing on it was dead-lettered at its first attempt.
  `nest-rs-reqwest` now declares that error a boundary of core's readers, as it
  declares how it is said, bare or held by an I/O error, as a reader over a
  body's stream holds it: beneath it only a policy's refusal is answered,
  anything else being the server's outbound failure, answered opaquely and
  retried. The boundary is declared under `nest-rs-reqwest`'s `middleware`
  feature, which the `reqwest` feature turns on: without it nothing declares
  that boundary, and a chain is read beneath the error as before.
  `#[error(transparent)]` over the error hides it from every reader, the
  boundary included. **Breaking** for a client branching on such a status, which
  reads `500` `INTERNAL`, and for an alert on an edge's `error` lines or its
  `5xx` rate: the edge files that request's chain once at `error`, as it files
  any opaque failure, and a job's line says a retry where it said a dead letter
  (upgrading, step 11). `nest_rs::core::Failure::find`, the search an exception
  filter's `Exception` is found by and an interceptor or a layer calls, holds
  the boundary too, so a type beneath that error — reqwest's own, an I/O error,
  a `Problem` but a policy's refusal — is no longer found there, nor a filter
  catching it reached, and a job no longer waits a `Retry-After` a middleware's
  own problem asks, its queue's own backoff waited instead.

- **rustls says nothing on a line.** Its default `logging` feature, which the
  workspace's requirement turned on for every crate taking rustls or
  tokio-rustls, sends `log` records quoting what a peer sent — a refused SNI at
  `warn`, a whole ClientHello at `trace` — and only a binary linking
  `nest-rs-http` clamped them. Both are now taken without it, rustls's other
  defaults (`aws_lc_rs`, `prefer-post-quantum`, `std`, `tls12`) named; no
  dependency of the framework's turns it on.

- **Only a route's posture opens its reads.** `#[routes]` probed every
  parameter's type for a `RouteResponseShaper`, and a route taking one, any
  crate's, read under its guards' ability with no posture: two routes under the
  same guards and none declaring one answered `current_ability()` `None` and
  `Some`. The class gate is now `nest_rs_authz::class_gate::<A, S>`, emitted from
  `#[authorize(A, S)]` or `#[public(A, S)]` as on every other edge, and no
  parameter's type is read for it. **Breaking:**
  `nest_rs::http::RouteResponseShaper`, `ResponseShaping`, `RouteFuture`,
  `ShapedEndpoint` and `nest_rs::authz::http::Authorize` are gone; a route that
  read scoped rows through such a parameter declares its posture, and code that
  shaped a response through the trait moves to an interceptor. The boot
  refusals of a gate a parameter's type declared, and of a shaper on an `#[sse]`
  route, go with what they refused.
- **An HTTP reply's `detail` is a sentence written for the client, never an
  error's `Display`.** `HttpError::new(e, 4xx)`, a `ResponseError` writing no
  `as_response` and `ProblemDetails::from_error` sent the error's sentence as
  `detail`, a denylist of wordings its only filter: a driver's
  `10.0.0.3:5432 as svc_ledger`, and a partner's `?token=…` once its
  `reqwest::Error` was wrapped in `#[error(transparent)]`, reached the client.
  Each now answers its status's problem with no `detail`, the error kept as the
  cause, which the edge files behind a `5xx` and nothing files behind a `4xx`, an
  exception filter its one reader; the framework's own refusals (`Json`, `Query`, `Form`, `Multipart`,
  `Path`, a body read, a path parameter) write theirs. WebSocket, MCP and
  GraphQL already took only a sentence passed in. **Breaking:**
  `ProblemDetails::from_error` is gone; a client's sentence is a `Problem`'s
  `with_detail("…")`, a decode of its own text
  `Problem::from(DecodeError::from(e))`, and a `ResponseError` whose `Display`
  was the client's implements `ToProblem`.
- **An error value leaves in the trace and the log exports as its line says it.** An
  error recorded as a value (`error = &e as &(dyn std::error::Error + 'static)`) was
  exported with each cause's own `Display`, so a driver's error or a decode failure
  sent the collector the value it quotes. The exports, and a line written on stderr
  before the subscriber stands, now say what `nest_rs::core::error_message` says.
  ([A failed span says why](https://nestrs.dev/main/opentelemetry/#a-failed-span-says-why))
- **A duration is never keyed by what an error says.** An error value recorded in a
  field keying a unit's duration, `error.type` included, was exported as a metric
  attribute by its own `Display`, the value it quotes included, each sentence a series
  of its own: it keys the duration as `_OTHER`, or as the member it names of a
  `MetricAttribute::known` set.
  ([What the framework records on its own](https://nestrs.dev/main/opentelemetry/#what-the-framework-records-on-its-own))
- **A bearer challenge's error code is a `BearerErrorCode`**, held to RFC 6750 §3's
  grammar as the constant compiles, where any string rode the challenge: one outside
  ASCII left raw, and one holding a `"` ended the parameter early. A `401` answered
  from a denial always carries one challenge, the bare `Bearer` where no code is named.
  ([Naming why a credential was refused](https://nestrs.dev/main/guards/#naming-why-a-credential-was-refused))
  **Breaking:** `Denial::invalid_credential`, `stamp_bearer_error` and
  `bearer_error_described` take one, `Denial::bearer_error` and `AuthError::error_code`
  answer one, and `nest_rs::http::challenge` declares no code (upgrading, step 24).
- **A config read through a reader built in another case runs the retired-key
  refusal.** `ConfigService::for_namespace("HTTP")` read `http`'s variables and
  skipped the check on the keys 7.0 retired, so a `<PREFIX>_HTTP__HSTS` still set
  was dropped with the policy it wrote. A reader now holds its namespace in
  lowercase, and `ConfigService::namespace` answers it so.
- **A named instance's read runs the retired-key refusal.** The keys 7.0 retired
  were looked for under the namespace their config declares alone, so an app
  reading `HttpConfig` for an instance `Internal` started with
  `<PREFIX>_HTTP__INTERNAL__HSTS` set and the policy it wrote dropped. The read is
  refused as `ConfigError::Retired`, naming the instance's variable and the one
  that replaces it; under a config pinned in code, one only a `.env` file sets is
  said retired at `warn`. No module of the framework opens a config with such a
  key per instance.
- **A password holding a `/` is no longer shown with its endpoint.** Written with its
  `/`, `?`, `#` or `\` unencoded, `https://svc:2024/s3cr3t@idp.example/token` reads as
  the host `svc`, a port and a path, and a line showed the rest of the password as that
  path. A URL holding an `@` after its host is now shown by its scheme alone,
  `a https: URL`, and one naming no host as `a URL naming no host`, since what reads as
  its scheme may be the credential. A deployment that set such a URL, which never reached its host, looks in
  its logs for an endpoint holding an `@` — the OAuth client's, the JWK Set's and storage's
  failure lines, and the OTLP boot line, at `info` on each start — and rotates what it
  finds.
  ([Writing a reader of your own](https://nestrs.dev/main/configuration/#writing-a-reader-of-your-own))
- **A URL the deployment hands to others carries no credential.** A user or a password in
  one booted, and left with it: to each browser signing in, from the OAuth client's
  `AUTH_URL` and `REDIRECT_URL` and a social provider's `REDIRECT_URL`; in every presigned
  URL, from storage's `ENDPOINT`; in every token, from the `ISSUER` and the `AUDIENCE` of
  an app whose key signs, HS256's shared secret included, and from a registered client's `resources`; to anyone, from OpenAPI's
  `TERMS_OF_SERVICE`, `CONTACT_URL` and `LICENSE_URL`. The boot refuses each in every
  profile, read or pinned, naming the setting and never the value. RFC 9728's document
  already refused one, and now does however it is written, `https:/user:password@host`
  included. An `@` in a path or a query is no credential and boots as before.
  **Breaking** for a deployment setting such a URL: name the host alone, and rotate the
  credential, since what was handed out holds it (upgrading, step 28).
- **`migrate` empties no deployed database unasked.** The generated binary ran `fresh`,
  `refresh` and `reset` on whatever database it was given; it is now one call of
  `nest_rs::seaorm::migrate::<Migrator>()`, which refuses the three outside a declared
  development or test unless the command names the environment
  (`migrate fresh --in production`), a `down` past what is applied before undoing
  anything, and an unknown word before connecting.
  ([Migrate and seed the database](https://nestrs.dev/main/database/migrations/))
  **Breaking** for a script running one of the three in a deployment, once the app's own
  binary, which no upgrade rewrites, is replaced by that call (upgrading, step 33).
- **A database's notice is written under no plain level.** sqlx files a server's
  `NOTICE` or `WARNING` whole, and one a function or a trigger raises quotes the row it
  was given: an app at `info` wrote it. A filter naming `sqlx::postgres::notice` opens it
  ([Opening a library's lines](https://nestrs.dev/main/logging/#opening-a-librarys-lines)).
- **A guard on a gateway decides each of its messages.** It decided the upgrade alone: a role
  beside a message, `#[meta(Roles(&["admin"]))]` under a `#[use_guards(RolesGuard)]` on the
  struct, was read by nothing, and any caller the upgrade admitted was served. A guard
  declaring `GuardFor<WsView>` now decides the connection, then each message, as a
  controller's decides each route, and a rate limit there counts both. One declaring
  `GuardFor<HttpView>` alone, as `AuthnGuard` does, decides the connection alone: the boot
  refuses a message whose `#[meta]` it may read and no guard deciding the message may,
  naming the line to add.
  ([Guards and posture](https://nestrs.dev/main/ws/#guards-and-posture))
  **Breaking** for a gateway binding `ThrottlerGuard`, a guard repeated beside one of its
  messages, one whose `check` reads the request, or one declaring the request alone over such
  a message (upgrading, step 40).
- **A nested GraphQL query no longer exhausts the process's memory.** `with_ability` and a
  second policy multiplied the grants an ability held by those they gave. Around a
  `#[field_resolver]` whose type leads back to itself, each level a client nested multiplied
  them again, and one small query within the default limits could abort the process. An
  ability now holds each set of rules whole, side by side, and rules it holds already add
  nothing. Two policies show the columns each shows alone, and no other.
  Exposed on 7.0.14 to 7.1.0: an app whose interceptor calls `with_ability` on such a field,
  giving two grants or more for one action on one entity, a grant on `Manage` counting for
  every action, to any caller the root field above it admits. Also fixed in 7.1.1.
  ([Reading through Repo](https://nestrs.dev/main/authz/#reading-through-repo))
- **A loader reads each key under the ability in force where it is asked.** A field took its
  loader under the ability it was entered with, so a body calling `load_one` inside its own
  `with_ability` answered rows its rules refuse. One asked by a bare `#[public]` operation
  read under what the caller's guard had granted, and so did the stream of a bare `#[public]`
  subscription, where the body's own reads are refused: they now read nothing. A key carries
  what judges it, so a batch runs its method once for the keys asked under each ability, and
  one operation holds one loader of a type, where a list narrowed field by field held one an
  item. The type is `nest_rs::graphql::DataLoader`.
  ([Reading a loader](https://nestrs.dev/main/seaorm/#reading-a-loader))
  **Breaking** for a field importing async-graphql's `DataLoader`, a method whose error is not
  `Sync`, and a loader asked under narrower rules (upgrading, step 45).
- **A loader's batch never runs under more than an app's own value hands it.** An
  `AmbientValue` whose `carry` answers a narrower value for `Continuation::Batch` than for
  `Continuation::Answer` crossed whole with a field's keys. It crosses as it says of a batch now;
  one handing a batch nothing leaves those keys' reads withheld, whether the field or its request
  holds it, and so does one judging no answer where the request's judges one. A `carry` building
  the value it answers a batch costs no batch.
  ([Reading a loader](https://nestrs.dev/main/seaorm/#reading-a-loader))
  **Breaking** for an `AmbientValue` crossing into an answer and not into a batch, or into an
  answer for some of its values alone (upgrading, step 45).
- **An `#[entity]`'s loader reads what its body may read.** It read under what the
  `/graphql` request was granted, past what a policy in `GlobalGuards`, or an interceptor
  around `_entities`, narrowed the entity to. Exposed on 7.0.14 to 7.1.0: a subgraph whose
  `#[entity]` body asks a loader, where two `AbilityFactory` types meet on `/graphql`, or an
  interceptor narrows `_entities` and not the entity again. Also fixed in 7.1.1.
- **A row behind a type alias is refused where a method answers it.** `Json<Rows>`, with
  `type Rows = Vec<secret::Model>`, compiled and answered every column of its table, on every
  edge, where the `Model` derived what that edge asks. The build now says ``a row crosses no
  wire``, as it did of the type spelled out.
  ([Declaring an entity](https://nestrs.dev/main/seaorm/#declaring-an-entity))
  **Breaking** for a method answering one (upgrading, step 46).
- **A route answers what every policy over it grants.** At a request, an `AuthzGuard` took the
  place of the one before it: under a pool's policy granting nothing, a controller's granting
  all answered `200`. Each now narrows what the request holds, as at a GraphQL field, an MCP
  tool or a WebSocket message.
  ([The modules](https://nestrs.dev/main/authz/#the-modules))
  **Breaking** for an app writing two `AbilityFactory` types that meet on one request (the
  pool's and a controller's, a controller's and a route's, two in one list, the pool's and an
  endpoint's over a hand-written MCP handler), or replaying its `AuthzGuard` after another
  principal was attached (upgrading, step 48).
- **A replayed `AuthzGuard` narrows a GraphQL operation, a message and an MCP operation too.**
  Under `#[force_guards(AuthzGuard)]`, after a guard attached another principal, the unit went
  on reading the first one's rows. It now reads what both are granted, as a route does.
  ([The modules](https://nestrs.dev/main/authz/#the-modules))
  **Breaking** for an app replaying it so (upgrading, step 48).
- **`with_ability` around a route's guards narrows it.** In an `#[interceptor(stage = unit)]` it
  runs before any guard attached an ability, so it withheld nothing on HTTP, where a message, an
  MCP operation or a job was narrowed. The ability a guard attaches inside now holds those rules
  too, on a route, a `/graphql` or `/mcp` request and a gateway's upgrade.
  ([Reading through Repo](https://nestrs.dev/main/authz/#reading-through-repo))
  **Breaking** for an app declaring such an interceptor (upgrading, step 48).
- **A job opened inside `with_ability` runs under the rules it was given.** Where no unit ran
  around it, the rules were lost where the job began, and its reads took every row. A batch, a
  task or a commit hook captured there, or re-entered there, holds them too, one the job
  captured before it was narrowed included. So does a job opened by what was captured under an
  ability and runs in a request reading under none, which lost it.
  ([Reading through Repo](https://nestrs.dev/main/authz/#reading-through-repo))
- **The access line names who sent the request.** Since 7.0 no line and no span held the
  client's address, and the access line had lost its user agent, so nothing traced an attack, or
  a run of failed sign-ins, back to its source. `http.request` says `client_ip` and `user_agent`
  however the request ended, its span `client.address` beside `user_agent.original`, and a
  guard's denial of a request, the rate limit's among them, `client_ip`; every other line inside
  the request holds the same `trace_id`. A request the CORS policy refuses gets no access line,
  so its refusal says both fields itself, and the lines of a connection dropped or cut off say
  `client_ip`. The address is the one `ClientIp` answers, read from a forwarding header behind a
  trusted proxy alone. The user agent is the client's own text: it is cut at 512 bytes, on the
  span too, and escaped as every value is, so it forges no line. `cx.peer()` gains `proxy`, the
  trusted proxy that named no client: a denial and the access line both say it then, and
  `address` stays empty, so a guard admitting an address admits no caller for its proxy's.
  **After the update your app writes its clients' addresses, which are personal data**: bound
  how long you keep those lines and spans, and behind a proxy list it in
  `<PREFIX>_HTTP__TRUSTED_PROXIES`, or every line names the proxy.
  Also fixed in 7.2.0, but for `cx.peer()`'s `proxy` and an HTTP/2 stream cut at the send
  deadline, which 7.x has not.
  ([Tracing a request to its source](https://nestrs.dev/main/logging/#tracing-a-request-to-its-source))
- **A reply shows a changed row only to who may read it.** Over SeaORM, a row reached to change
  it was shown to its caller without asking whether that caller may read it, where the `Read`
  rule is one the database alone decides, on a relation most often: the reply of `#[crud]`'s
  create and update, on HTTP and GraphQL, and that of any service answering a row of
  `Repo::scoped(Action::Update)`, `scoped(Action::Delete)`, `with_tombstones`,
  `CrudService::access` or `Repo::update`, on every edge. A read of the same row refused it.
  `Repo` now asks the database which of those rows the caller may read, and a reply holding any
  other is refused, as it already was where a column of the row decides: `403` on HTTP and
  `FORBIDDEN` elsewhere. The refusal undoes the write on HTTP, WebSocket and MCP. A GraphQL
  mutation undoes it where the `null` reaches the root field, and keeps it where the client
  selected the key, or nullable columns, alone
  ([one unit per operation](https://nestrs.dev/main/database/#graphql-one-unit-per-operation)).
  Also fixed in 7.2.1, but for a creation's reply.
  ([What a reply shows of a row](https://nestrs.dev/main/authz/#what-a-grant-may-withhold--exposenullable))
  Exposed: since 7.0.0, an app whose `AbilityFactory` lets a caller `Create`, `Update` or
  `Delete` rows it does not let them `Read`, and that answers such a row, where the `Read` grant
  or denial is written with `related`, or compares a column with a value of another type (`7_i64`
  on an `i32`) or by an order on a type such as `Decimal`. No line told of it. Once upgraded,
  each reply refused files `a reply's row is withheld from its caller` at `warn`, with
  `reason="row_not_granted"`, the entity and the handler: one named there for the first time
  showed such rows before.
  Not covered: a route of yours answering the row it inserted shows it, the values the server
  filled included, to a caller whose `Read` rule, one of those above, does not admit it. Nor is
  `Repo` asked of a row that `Repo::unscoped`, `unscoped_by_id`, `insert_unscoped`,
  `insert_unscoped_or_existing` or `upsert_unscoped` answered, the existing one included, of one
  built by hand or kept, of one read under another ability, or of one of an entity with no
  primary key. Read such a row again through `Repo::scoped(Action::Read)` before you answer it. A
  `#[ComplexObject]` written by hand on a wire type, `{:?}` on a row and GraphQL's `__typename`
  ask nobody's grants, as before.
  Upgrading: nothing to edit where who changes a row may read it after the change. An update of
  `#[crud]`, its `PUT` or its GraphQL mutation, that moves a row out of its caller's own sight, a
  transfer or an archive, answered the row and is now refused, the `PUT` writing nothing, and so
  is a creation whose reader is granted after its service returned (upgrading, step 52). In a
  route of yours, a row that a later write of the same request makes readable is refused too, and
  so is one an `atomic` block took out of its caller's sight before it was undone: read it again
  before you answer it. Behind `#[crud]`'s update, so is one that an `after_commit`, a listener or
  a deferred trigger makes readable, whose service inserted a new version of the row for one:
  write what grants the reading in the service. Where the row does not decide its `Read` rule, each
  statement reaching it to change it sends one more, which reads those rows whole, and `#[crud]`'s
  create and update send another as the service returns: three more for a `PUT`, one for a `POST`.
- **A refused reply answers its refusal, whatever status its route set.** A reply holding a row its
  caller may not read answered `201` under a `Created`, or the status of `#[http_code]` or of a
  `(StatusCode, Json)`, its body the refusal's document, and the write was committed: `#[crud]`'s
  create filed a row for a caller who may not read it, and `Location` named it. It now answers
  `403`, undoes the write and sends no header the route wrote, over every rule of `Read`. Not on
  7.x, where such a route keeps its status.
  ([What a reply shows of a row](https://nestrs.dev/main/authz/#what-a-grant-may-withhold--exposenullable))
  Upgrading: grant who creates a row its `Read`, or answer no row (upgrading, step 52).

### Fixed

- A `COMMIT` over SeaORM that nothing confirmed, its connection lost or its server stopped as it
  answered, is told in doubt, and never run again. An `atomic` block on the pool failed as if
  nothing it wrote stood, so a queue ran the attempt again and made its effect twice; a unit
  said `transaction commit failed` over rows that were there. An `ERROR` Postgres answers is
  still a refusal, but for those that do not say it was undone, a cancel (`57014`) among them.
  Such a job is now dead-lettered with `outcome="in_doubt"`, and a block's cancelled `COMMIT` is a
  `RepoError::Other`, a `500`, where it was a `QueryCanceled`, a `503`. Also fixed in 7.2.0.
  ([A deadline cuts the body, never the commit](https://nestrs.dev/main/database/#a-deadline-cuts-the-body-never-the-commit))
- What an `atomic` block on the pool held for its commit runs though its caller is cut while it
  commits, where the row stood and its events were never sent, with no line. A commit in doubt
  sends none, and its line counts them, under `discarded`. Also fixed in 7.2.0.
- A job whose body went on past an `atomic` block failed by a connection lost on its `RELEASE` or
  its `ROLLBACK TO` is retried, as after any other statement, where it was dead-lettered.
  Also fixed in 7.2.0.
- A `#[resilient]` method, a call by hand and a request `ResilienceMiddleware` runs are not
  sent again over a commit in doubt either, SeaORM's or our own ORM's, though the policy's own
  timeout cut the attempt as it committed: the run ends on `ResilienceError::InDoubt`, an opaque
  `500` no fallback answers. Only a version holding a resilience policy needs it: 7.2.0 has none.
  ([What counts as a failure](https://nestrs.dev/main/resilience/#what-counts-as-a-failure))
- A commit in doubt is seen beneath what hides a failure's cause from a client: a
  `ServiceError::internal_because`, an `.opaque()` on HTTP or WebSocket, a `ReqwestError`. A job
  answering one was run again, and wrote twice. Also fixed in 7.2.1, but for
  `ReqwestError`, which 7.x has not.
- An `atomic` block on the pool whose `COMMIT` was answered answers it as its caller's time ends,
  while what it held runs on: a `transactional = false` job that ends on it succeeds, where a slow
  listener had it dead-lettered in doubt, and a safe request answers in place of a `503`. One that
  goes on past its block, or runs a call beside it, is in doubt there: dead-lettered, or a `500`. A
  block that sent no statement and held no work leaves nothing in doubt. Also fixed in 7.2.1. **Breaking** for a database driver of your own: `run_unit` reads no
  `UnhonouredError::IN_DOUBT` off a failed unit's settle, but an `UnseenCommit` its driver held
  (upgrading, step 5).
- A commit in doubt inside a unit on the pool files one `error` line, where the unit repeated
  the commit's own. A dead-lettered job's says `its commit was not confirmed`, where `did not
  answer in time` was untrue of a connection lost at once. Also fixed in 7.2.1.
- Under timeouts shorter than a dial, the pool of our own ORM fills: a dial goes on for the pool
  one second after its caller is cut, where each caller dialled again and left nothing. What
  refuses a dial nobody waits for is said at `warn`. SeaORM's pool is sqlx's, and is as it was.
- What a factory opened closes before all it declared it reads, and what a listed provider
  opened before all it injects, whatever the order of `imports`: a client could find its pool
  closed.
  ([Closing what it opened](https://nestrs.dev/main/extending/#closing-what-it-opened))
- A cycle of singletons through what a factory declared it reads fails the boot, which names
  the chain. It booted: the factory ran without the input it declared or, where a port handed
  it over later, neither side was ever dropped. **Breaking** for a module written by hand whose
  `provide_factory_after` names a provider that injects, at any depth, what the factory builds:
  drop that input, or move what both need into a factory of its own (upgrading, step 43).
- The boot no longer files `skipped lifecycle hook` for a hook of the framework's own with
  nothing to do, `EventsModule`'s on an app that imports it.
- A provider a test's double stands in for no longer has its configs loaded, where a missing
  variable of one failed the test.
- A `Denial` a handler returns answers its class, its sentence and its wait over HTTP and
  WebSocket, as over GraphQL and MCP. Both said `INTERNAL` and filed an `error` line; behind a
  `503` the chain is now filed once, at `warn`. A status stated by hand,
  `HttpError::new(denial, StatusCode::NOT_FOUND)`, stays the answer.
- An interceptor failing a unit with a `Denial`, its own or the one `HttpView::of(cx)?` raises
  off an HTTP unit, is filed as every other error, its whole chain, where HTTP, GraphQL,
  WebSocket and MCP answered `500` with no line saying why. What the client reads does not
  change.
- A part of a `multipart/form-data` body handed to a store with `into_byte_stream()` is read no
  more than 64 KiB, and the frame reaching them, past what the store took, and so is a part the
  app skips. With `compression` on, a body that compresses well was held in memory, decoded,
  ahead of a slow store, up to `max_body_bytes` a request; one sent plain was held back by its
  connection. Also fixed in 7.2.1.
  ([Streaming the file into storage](https://nestrs.dev/main/http/#streaming-the-file-into-storage))
- A request's own body that is cut, does not decompress or ends inside a form's part answers
  `400`, as an extractor does, and files no line, where the route read it and handed the failure
  to `.opaque()`, returned it in an `anyhow` chain or through an error whose `to_problem` answers
  `None`. It answered `500` and filed `request failed` at `error`: any client could fill an app's
  error alerts. One past the cap or stalled, already answered `413` and `408`, files none either.
  A status stated by hand, `HttpError::new(e, StatusCode::BAD_GATEWAY)`, stays the answer; its
  `500` is nobody's choice, as over a `Denial`. The `500` of a body read from another service
  stays, with its line, and so does that of a text that is not UTF-8 under
  `into_string().opaque()`, or of a body past the route's own `into_bytes_limit(n)` or
  `extract_with_limit` in an `anyhow` route. Also fixed in 7.2.1, where a `500` stated
  by hand stands too.
  ([Keeping a failure from the client](https://nestrs.dev/main/http/#keeping-a-failure-from-the-client))
- `/mcp` answers a request's body it cannot read `400`, `408` or `413`, whether or not its
  sessions are all taken. It answered `500` to one cut on the way with a place left. The `detail`
  of its `413` reads as every other route's. Also fixed in 7.2.1.
- A form's next part asked for while the one before is still held, two parts kept in a `Vec` for
  instance, answers `500` on every route, its line saying to read or drop the first. It answered
  the client `400` where the route returned the failure as it came. Also fixed in 7.2.1.
- A route takes `Result<T>` of any extractor (`body: Result<Json<CreatePost>>`), to answer what
  the extractor refuses itself; the rules of the value it read are still answered before the
  handler runs. `FromRequest` said so, and no `#[routes]` compiled one.
  Also fixed in 7.2.2.
- `Storage::put_stream` holds the size of the part it is filling, whatever the size of the chunks
  it is given. Each small chunk kept a buffer of its own: 4 MiB sent byte by byte held 400 MiB.
  Also fixed in 7.2.2.
- A `multipart/form-data` body whose first part, or whose next one, does not start within 64 KiB
  is refused `400`. It was read on to the body cap and searched again from its start at each
  chunk, so one sent byte by byte burned a core. Also fixed in 7.2.2.
- The global pipe the docs print refuses U+0000 at any depth and alters nothing. The one before
  it trimmed every text at the top of a JSON body, a password too: an app that copied
  `TrimStringsPipe` replaces it, and trims a value with `#[pipe(Trim)]` on its field.
  Whoever registered with a space at either end of their password then signs in without it, or
  resets it. Also fixed in 7.2.1.
  ([Running a pipe on every route](https://nestrs.dev/main/pipes/#running-a-pipe-on-every-route))
- A pass of the outbox's relay, and a call of `push_many`, hold 16 MiB of jobs at most, where
  a hundred large ones took their whole size in memory several times over.
- Static files answer `.ics`, `.vcf`, `.docx`, `.xlsx`, `.epub`, `.heic` and eleven other
  kinds under their own type, where a browser was told `application/octet-stream`.
- Two `#[process]` methods of one name, in two modules of one worker or in two mailers
  (`MailQueueModule` beside `MailQueueModule<Newsletter>`), each drain the queue they
  declare over Redis: one queue was never drained, and jobs of the other ran on the wrong
  method. `queue_kit!` gains the case, which a driver keyed by the method's name fails.
- A token endpoint refusing the OAuth client's request is said by its code,
  `invalid_client` for instance, and no longer with the description the server wrote, which
  may repeat a credential.
- `Storage::head`, `get_bytes` and `get_stream` read an object whatever its
  `Content-Disposition`, `Content-Encoding` or `Content-Language` holds, which
  a presigned `PUT`'s uploader sets unsigned: one outside visible ASCII failed
  all three.
- `get_bytes` and `get_stream` read an object whatever its `Content-Type`,
  `Cache-Control` and user metadata hold, which neither returns; `head`,
  which returns them, still fails on one outside visible ASCII, as
  `StorageError::Head`.
- That failure's chain says which header the object holds unread — `S3: the
  object's user metadata holds a value outside visible ASCII, which this client
  cannot read` — where it ended on `S3`, and never the value.
- `presign_put` and `presign_get` refuse an `expires` a fraction of a second
  past seven days, where it was signed shortened to the week; on `memory:///`
  they refuse an `expires` outside one second to seven days with
  `InvalidArgument`, as `s3://` does, where they answered `Unsupported`.

- `Repo::insert_unscoped_or_existing` refuses a row carrying a non-null
  soft-delete stamp, which it wrote beside the live row holding its key,
  never meeting it. **Breaking** for an import inserting a row already deleted
  through it: insert that row with `insert_unscoped` (upgrading, step 14).

- An HTTP answer carrying an interim status — a response built by hand, an
  error rendered at a `1xx`, a layer's answer, a `101` on HTTP/1.0 or HTTP/2 —
  is answered the opaque `500`, its unit of work rolled back and the refusal
  filed at `error`, where hyper wrote a bare `500` over it on HTTP/1, hung the
  stream on HTTP/2, and the unit committed.
  ([Fixing the status on the route](https://nestrs.dev/main/http/#fixing-the-status-on-the-route))
- A `204`, a `205` and a `304` hold no body, whatever their route wrote. Over HTTP/2 the body went
  out with its `Content-Length`: a client such as curl refused the stream of a `#[http_code(204)]`
  route returning a value, though its unit of work had committed. HTTP/1 sent the body of a `205`.
  The access line counts `0` for each. Also fixed in 7.2.1.
  ([Fixing the status on the route](https://nestrs.dev/main/http/#fixing-the-status-on-the-route))
- A text redacted against the chain it was built from no longer says a
  driver's sentence twice: where a `SafeLink`'s sentence goes on from its
  link's own `Display` (a resilience refusal's `…: 503 UNAVAILABLE`), a text
  already spelling the sentence keeps it as it is.
- An edge's search of a failure's chain reads a link handed out as a pointer —
  an `Arc` or a `Box` of the type, an `Arc<dyn Error>` holding one — as every
  `SafeLink` does: a `Problem` named as a source behind one answers itself,
  where it was answered opaquely, and an opaque failure's cause behind one stops
  the search, where a `Problem` below it answered the client.
- `nest-rs-reqwest`'s suite compiles and passes without its `middleware`
  feature; `just lint` checks every crate's targets without its default
  features.

- An `#[expect]` on a GraphQL operation, written plain or under a `#[cfg_attr]`, is
  checked on the developer's method alone, the field's generated wrapper carrying
  it as an `#[allow]` of the same lints, under its condition. The wrapper was
  handed the expectation too, and a lint the wrapper does not trip left it
  unfulfilled — a warning, an error where `unfulfilled_lint_expectations` is
  denied.
- A gated `#[subscription]` — `#[authorize(A, S)]` or `#[public(A, S)]` — answers
  a stream a type names or a boxed one (`BoxStream<'static, T>`), decorated or
  not, where it failed with `E0308` at `#[operations]`; its items are filtered by
  the rows they hold, as an `impl Stream`'s are.
- A field answering a `Result` under another name whose error async-graphql cannot
  answer is told so first, in one sentence at its return type, rustc's unmet bounds
  following.
- `nest_rs::core::error_message` reads a driver's error behind an `Arc`, a `Box` or an
  `Arc<dyn Error>` as the error it holds, so a line naming one as its `#[source]` no
  longer quotes a value: the database's, the storage's, an MCP session's, HTTP/2's, a
  decode failure and a joined task's.
- The JWK Set fetcher and the OAuth client read a `Retry-After` in both forms
  RFC 9110 gives it, an HTTP-date counted from the answer's own `Date`, where
  each read only its seconds; the OAuth client no longer takes `+5`, and reads
  a value past what fits as the longest wait rather than none.
- A docs page's link to a file or a folder of the repository, and its `git clone`
  of it, open its line's branch — `release/<major>.x` on a released line's page —
  where they opened `main`; the build refuses a link naming a ref of its own or a
  path its line's branch does not hold. No API is touched.
  ([The demo apps](https://nestrs.dev/main/publish/))
- A named instance's variable is no longer reported as `config variable read by no
  config` when `main` reads the vendor's config before the boot: until a module
  registers a config, a variable a linked `#[instance]` marker could read is left to
  it, and judged once one has.
- A run-together name (`<PREFIX>_HTTP_PORT`) is no longer answered with a variable
  only a reader over a custom source, a test's `with_vars` included, or the check of
  a seeded config asked for: setting that variable changed nothing.
- A push through `WsClient::for_test` files no shed-frame line. A handler or a hook
  tested on its own pushed into an outbox closed from the start, so each `emit` and
  `broadcast`, and each `to` a room it had joined, filed `server→client frames shed:
  recipient outbox full (slow/dead client)` at `warn` on `nest_rs::ws`, and a test
  asserting that its handler warns of nothing failed. The answers are unchanged,
  `Ok(false)` and `Ok(0)`.
- Static files answer `404` for a socket or a device as for a FIFO, and open none of
  them: a socket answered `500`, and a request for a FIFO released the process
  waiting to write to it. A directory the process may enter but not list answers its
  `index.html`, where it answered `500`.
  ([What is never served](https://nestrs.dev/main/static-files/#what-is-never-served))
- A `#[crud]`, a `#[routes]` or an `#[operations]` on a struct its edge does not
  decorate — `nest_rs::http::crud` on a `#[resolver]`, `nest_rs::graphql::crud` on a
  `#[controller]`, either edge's block on a bare struct — is one error at the type the
  block names, saying the import or the decorator to write, whatever the block
  declares and its service offers; rustc's errors named the macro's hidden items. On
  an `#[injectable]` or `#[mcp]` struct, rustc's own `E0119` stays beside it.
  **Breaking** for an `#[operations]` block, or GraphQL's `#[crud]`, left with no
  operation on a controller or a gateway: it compiled and served nothing (upgrading,
  step 22).
- `nestrs g graphql` flags an entity whose `#[expose(...)]` is written by its path or
  under a `#[cfg_attr]`, each header of it, and leaves one that a build already
  flags, naming the lines that take its condition; it said the file held none and
  asked for a second `#[expose]`, which breaks the entity. An `#[expose(...)]` over
  the entity's `Model` that does not parse refuses the run, naming the file and the
  line, where the run wrote into it.
  ([Adding an edge to a port](https://nestrs.dev/main/cli/#adding-an-edge-to-a-port))
- A line a generator adds lands below the whole declaration before it. It landed inside a
  `use` group broken over several lines, or above a file's `//!`, and the tree no longer
  compiled. A source it would edit that does not parse refuses the run, by file and line.
- The next steps of `nestrs g feature` and `nestrs g entity` name no generator the
  workspace refuses. `nestrs g entity` reads the registered migrations for it, so a
  `crates/migrations/src/lib.rs` that cannot be read refuses the run, and nothing is
  written.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- `nestrs g entity` moves a lone entity its feature imports in a `{…}` group.
  `use super::{entity::Model, …}` and `use sea_orm::{entity::prelude::*, …}` were refused.
  A group over several lines importing `entity` by name was left naming a module that is
  gone: it now refuses the run, as does a `super::` path inside a group of the entity,
  which the run lengthened twice.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- `nestrs g entity` moves a lone entity whose `mod entity;` has a comment beside it, where
  the run left two modules declared. It refuses, by file and line and before it writes, a
  second `entity` module, a `mod` or an `include` whose file is found from `entity.rs`, and
  a table no module in `entities/` can be named for: `super`, `blog-post`, or `mod`, whose
  file replaced the folder's index.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- `nestrs g entity` refuses a port that already names a type the entity brings, naming the
  file. It wrote the entity, and the operations it re-gated and the grant it printed stayed
  on the type the port had.
  ([Adding an entity](https://nestrs.dev/main/cli/#adding-an-entity))
- `nestrs g entity` takes the capability's own two lines out of the port's `mod.rs`, and no
  other. The released line, retiring a `subject.rs`, also took out `mod subject;` and
  `pub use subject::Post;` standing in an inline module, for a `#[subject]` of its own, or
  in a comment, and said success.
  ([Granting a generated operation](https://nestrs.dev/main/cli/#granting-a-generated-operation))
- A module named for a Rust keyword is spelled `r#match` and stands in `match.rs`. An
  entity over the table `match` was declared `pub mod match;`, which does not compile, and
  a generator looked for a port's `mod r#match;` in `r#match.rs`.
- Ctrl-C on `nestrs run` leaves the shell's prompt to the command it runs, and a signal sent to
  `nestrs` alone reaches it: on Unix the command takes the place of `nestrs`, its code included.
- `nestrs info | head -3`, and any other command whose reader leaves, is done whole: it panicked.
  Also fixed in 7.2.1.
- A generator refuses to join a `mod` or an import a test build alone reads, under
  `#[cfg(test)]` or `#[cfg(all(test, …))]`, where it took it for one every build reads.
- The architecture rules a scaffold writes say that the process's variables, never a
  `.env` file, overlay a `for_root` pin, and that `#[module]` refuses a turbofish.
- The RFC 9728 pointer joins each `Bearer` challenge an app writes on a `401`, wherever a
  list or another header line holds it, each parameter named once and the app's own
  `scope` kept. It landed in the last challenge of the list, whatever its scheme, wrote
  `scope` twice, dropped the header's other lines, and was left out where a quoted string
  held text outside ASCII or the word `resource_metadata`. A scope refusal completes the
  challenges standing in the same way, where it replaced the header; its parameters now
  read `error`, `scope`, `resource_metadata`.
  ([Completing a challenge of your own](https://nestrs.dev/main/oauth-resource/#completing-a-challenge-of-your-own))
- `#[graphql(derived(name = "…", into = "…"))]` on a `#[field_resolver]` serves the field it
  names, converted from that one's answer under the same guards. The schema left it out, and
  since 7.0.14 it did not compile. It is refused where it names no field or no type, or says
  `owned`, which left the field out in silence, on a `#[query]`, a `#[mutation]` or a
  `#[subscription]`, and where `into` spells a `Model`. A second `#[graphql(…)]` on a method or
  an argument is read as the first is, where rustc refused it.
  ([Deriving a second field](https://nestrs.dev/main/graphql/#deriving-a-second-field))
  **Breaking** for one of the first (upgrading, step 47).
- A query or a mutation answers a slice lent as long as the program, `&'static [&'static str]`,
  in an `Option`, a `Vec` or another such slice too. It did not compile (`E0477`).
- A refusal under several policies names the fewest scopes that open what each refusing one
  lacks, where it named none and the client could not tell that a wider token would do.
  ([Answering a token that is too narrow](https://nestrs.dev/main/authz/#answering-a-token-that-is-too-narrow))
- A write refused at a site gated on `Manage` names each column one of its actions refuses,
  where it named the first refusing action's alone.
- A percent-encoded resource, or one with a slash before its query, is served at the URL
  its challenge advertises, where it answered `404`.
  ([Serving a resource with a path](https://nestrs.dev/main/oauth-resource/#serving-a-resource-with-a-path))
- A created resource's `Location` and a list's `Link` are written for a path outside
  ASCII, in the caller's spelling, where `http` 1.6 dropped them in silence. One no
  header carries is said at `error` on `nest_rs::http`, naming the header, and leaves
  none standing, the body's own included.
- The `Link` to the next page keeps the caller's query, `first` and `after` replaced: a
  client following it from `/posts?tag=rust` read the next page of every post. A page's
  head now repeats that query, which a proxy's buffer must hold (nginx's
  `proxy_buffer_size`, 4 or 8 KB by default). Also fixed in 7.2.0.
  ([Following the next link](https://nestrs.dev/main/seaorm/#following-the-next-link))
- A Server-Timing description outside ASCII leaves whole, where `http` 1.6 refused it
  and the whole header with it.
- A record of the `log` crate is exported under its own target, as its line names it,
  where every one left under the target `log`.
  ([Logs](https://nestrs.dev/main/opentelemetry/#logs))
- The JSON console writes an integer as the exported record types it: a number where 64
  signed bits hold it, and a string of its digits past them. A `u128`, a duration in
  `_ms` among them, was a string whatever its size, and a `u64` a number whatever its
  size.
  ([Picking text or JSON](https://nestrs.dev/main/logging/#picking-text-or-json))
- `LogCapture` reads an error value as its line says it, its causes included, and a
  record of the `log` crate under the target its line names.
- A second `install_console`, or an `OpenTelemetry::init` beside the console, is refused and
  changes nothing: it left every line filed while another is written discarded for the rest of
  the process, and `tracing`'s level at the refused subscriber's where that was more verbose.
- That refusal is said whatever the other threads do: with one of them filing its first line at
  that instant, `install_console` or `OpenTelemetry::init` could answer that its subscriber was
  installed, where it was not.
- An `#[inject]` field under a `#[cfg]` leaves its host compiling where the condition is
  false: its initialiser and its entries in the access graph stayed, naming a field no
  longer there.
- `EphemeralDatabase` never drops a database whose test still runs, where a test past five
  minutes lost its own to the next one that opened; what a killed run left still goes then.
  Also fixed in 7.2.1.
  ([Booting on a throwaway database](https://nestrs.dev/main/testing/#booting-on-a-throwaway-database))
- A `#[config]` its `schema(function = "…")` refuses names its namespace,
  `<PREFIX>_HTTP__*`, where the boot error named a variable `__ALL__` nothing reads. Also fixed in
  7.2.1.
- A refused GraphQL argument is spelled along its own type: an input's key takes that input's
  spelling, and one under a JSON scalar, a `Json<T>` or a map, stays as its rules name it, where it
  took the spelling of any other input serving that word. **Breaking** for a client reading such a
  key: `displayName`, right by chance under a `T` serde renames, is now the Rust field's
  `display_name` (upgrading, step 51).
  ([Reading the field errors](https://nestrs.dev/main/graphql/#reading-the-field-errors))
- `nestrs g` writes a file it changes beside it, then puts it in its place, so a full disk or an
  error half way leaves what was there, where it left the file cut. It is still written in place
  where no other can take its place: mounted alone, of several hard links, or of an owner the
  sandbox does not map. Also fixed in 7.2.1.
