---
paths:
  - "**/service.rs"
  - "**/entity.rs"
  - "**/entities/**/*.rs"
  - "crates/nest-rs-seaorm/**/*.rs"
  - "crates/nest-rs-database/**/*.rs"
  - "crates/nest-rs-orm/**/*.rs"
  - "crates/nest-rs-orm-macros/**/*.rs"
  - "crates/nest-rs-events/**/*.rs"
  - "crates/nest-rs-seaorm-macros/**/*.rs"
  - "demo/crates/migrations/**/*.rs"
---

# Data layer — transparent security and transactions

## Every access through a service, every service through `Repo`

`CrudService` is the entity's API and the one audited choke point.
Controllers, resolvers, gateways, tools and dataloader code **delegate**; they
never touch `Repo` or the ORM. `Repo` runs every query on the ambient executor
and filters reads **and** by-id writes by the ambient ability's condition — no
ability in a job is system work, unscoped, and outside one denies every row, a
save or a create then running no hook and sending nothing. Binding a row by id (`bind = S`) goes
through `CrudService::access`.

**`Repo` hands out no connection and no statement**, held by types: its selects
run on the ambient executor themselves, and the handle a unit installs is private
to its driver, so a downcast of the port's reader finds nothing to run a statement
on; a `RepoSelect` implements none of sea-orm's traits, so nothing rewrites what
`Repo` filtered or moves a hidden column into an exposed slot, and an order key is
a column of the entity (`.claude/decisions/repo-hands-out-no-connection.md`).
What the types leave, raw text in a condition (`Expr::cust` and every other call
writing text unescaped), `Repo` holds where it lands: a condition is one parenthesized
operand beside the scope, and text that would leave it is refused before any statement
(held by `select.rs`'s, `page.rs`'s and `repo.rs`'s tests, on Postgres by the e2e's
`select.rs`). Clippy names the same calls where they are written —
`disallowed-methods` and `disallowed-types` in the root `clippy.toml` and in the one
`nestrs new` writes, an `#[expect]` the visible opening, on the module when a derive
expands to the call. A scaffold's migrations crate carries an empty file of its own, a
migration being DDL no request's value reaches.

**The named exceptions — there are no others.** The ability filter is dropped
only through a named escape, and each escape's rustdoc states the bar its
callers must clear; the method's doc is the authority, not this list.

- **`Repo::unscoped` / `unscoped_by_id`** — reads with no ability:
  pre-authentication credential lookup, `CrudService::access` (which must tell
  `Denied` from `Missing`, so it filters explicitly after the load), and global
  uniqueness probes such as `resolve_unique_slug`.
- **`Repo::insert_unscoped`** — the write pendant: pre-principal provisioning
  (a social-login user) and principal-less system work. An authorized create
  stays on `Creatable`. Its on-conflict forms, under the same bar, meet the
  live row already holding a unique key in the statement itself —
  `insert_unscoped_or_existing` returns it, `upsert_unscoped` overwrites it —
  so a collision a concurrent caller may cause never aborts the unit and needs
  no savepoint; no savepoint wraps every write by default, a round trip per
  write on the hot path. No ability-less write reaches stored rows by a
  condition; `update_many` does, under the `Update` scope
  (`.claude/decisions/upsert-and-bulk-patch.md`).
- **`Repo::with_tombstones`** — the ability-scoped read that keeps
  soft-deleted rows: an administrator's view of deleted records, a retention
  job. Every other read hides them, but one scoped to `Delete` or `Create`. It
  reads only: no `Repo` write un-deletes a row (`Repo::restore` is planned).
- **A truly contextless path** — a factory as the app boots, where no executor
  exists, or an indicator's check, whose probe has no caller to read for — keeps
  an injected `Arc<DatabaseConnection>`. A lifecycle hook is a unit, and so is
  what a binary runs through `App::system_unit`: each reaches `Repo` like any
  handler.
- **The transactional outbox** (`SeaOrmOutbox`) — the framework's statements
  on its own table, `nestrs_outbox`: a push's record and a cancel's removal
  join the transaction the caller's unit already holds, and the relay claims
  on a transaction of its own. No developer row is read or written.
- **The schedule's occurrence lock** (`SeaOrmOccurrenceLock`) — the
  framework's statements on its own table, `nestrs_schedule_claims`, on the
  pool and never in a caller's transaction, so a claim commits whatever the
  unit around it does. No developer row is read or written.
- **The migration runner** (`migrate`) — the framework's statements on its own
  table, `nestrs_migrations`, and on the catalog, and the files compiled into
  it, on a session of its own. Its own statements read no value of a developer
  row; a file's may.
- **A job unit opened outside every unit** — `nest_rs::database::run_unit` is
  the edge port, so a unit opened on a task of its own takes the scope its
  spec declares: a job unit is an edge's or the kernel's (a queue attempt, a
  tick, a lifecycle hook, a third-party consumer). Feature code naming
  `ExecutorScope::Job` — a job unit opened on a task spawned off a request —
  is read as an escape.

**A statement the framework writes calls the server's own functions and
operators alone.** Postgres prefers a nearer match another role left on the
app's `search_path` (CVE-2018-1058), so each argument is cast to the very type
the server's own takes, and a function taking any type says `pg_catalog.`; the
path stays as the app set it, for its own triggers. A new statement joins
`nest-rs-seaorm`'s e2e `search_path`, with a trap for each function and operator it
calls. The framework's own ORM names the schema of each instead, and of each type,
since a column's type is the app's and casting the value closes nothing on its
side: an operator is written by `operator!`, a type by `Named`, what takes no schema
(`LIKE`, `IN (SELECT`, `IS DISTINCT FROM`, `nullif`) by what it stands for, and a new
one joins `nest-rs-orm`'s e2e `search_path`, with its trap.

**No public function widens the unit it runs in.**
`nest_rs::authz::with_ability` only narrows — the intersection with the
ability the unit holds, or a guard attaches inside, the given one in a job, which
holds none, nothing in a request no guard authorized — and the ability is ambient
through a type only `nest-rs-authz` builds, so the ability guard is the one place it comes from
(held by types). A unit `run_unit` opens inside a request runs under the
request's scope whatever its spec declares, and a capture re-entered inside
another unit (`RequestContinuation::scope` and `enter`, `TaskContext::carry`)
holds each value as its `AmbientValue::reenter` returns there: a job's scope
as the request's, the ability narrowed to the one that unit reads under, or given
where it reads under none
(held by the port's and `nest-rs-authz`'s tests). The executor installers are
the port's `__private`. A service test runs its body in a unit of the app's
binding (`TestApp::unit` under an ability, `system_unit` as system work).

No webhook ingress exists; `Repo::unscoped`'s rustdoc states the bar a
signature-authenticated one must clear before it ships. Auditing the escapes
is one grep per name, `clippy::disallowed_` for a raw fragment.

**A soft-deleted row is hidden by `Repo`, declared once on the entity.**
`#[expose(..., soft_delete)]` registers the entity, and every `Repo` read and
update — the ability-less escapes included, since hiding a tombstone is no
authorization filter — ANDs `deleted_at IS NULL` after the ability's
condition; `Deletable::delete` then stamps rather than erases. `Delete` alone
reaches a tombstone: `Repo::delete` is the hard purge, and `Repo::soft_delete`
stays idempotent. **A delete alone stamps a stored row**: every other write
refuses the stamp, or an `Update` grant would delete what `Delete` refuses. `Create`'s check of a fresh row tests the ability alone, so a
row inserted already deleted (an archive import) is no denial. A service never
writes the condition.

**`Repo` has no scoped bulk delete.** A retention purge selects through
`Repo::scoped(Action::Delete)` and deletes row by row through `Repo::delete`,
bounded per run — the demo's notifications purge is the shape.

**A database failure is classified once and said once.** What the data layer
hands out is a `RepoError`, never sea-orm's `DbErr`: every method of `Repo`,
`RepoSelect`, `CrudService` and `retry_on_conflict` answers one, `ServiceError::Db`
holds one, and the driver boxes one in `AtomicError::Database` and
`OutboxError::Database`. Its variant is the class every edge answers — a unique
violation is a conflict, a row a write found gone is not found, a write the
caller's grants do not cover (a column `.fields` withholds, a create its scope
refuses) is forbidden, a statement Postgres cancelled (`57014`) is unavailable,
a `503` said at `warn` and retryable inside a transaction, anything else is
opaque — so `ServiceError`, `#[crud]` and the product `match` it rather than the
driver's error. The server's message and `detail` quote the input it refused, so
a `RepoError` holds the SQLSTATE and the names the server reported, never its
words, by every reader; a `DbErr` a caller holds of its own (a migration, a
seed, a transaction it opened) is said through `RepoError::from`, and one still
in a chain through the driver's `SafeLink`. Held by the unit tests beside each,
and through `Repo` by the in-process suite's Postgres double
(`.claude/decisions/repo-hands-out-no-connection.md`, 2026-11-11). **A `#[crud]`
create or update a unique key
refuses names the input's fields the key holds** under `errors`
(`{"email": [{"code": "unique"}]}`), never the value: the binding reads the
keys of every `#[expose]` entity's table and its partitions from the catalog
once at boot (`pg_index`, `pg_inherits`), under an edge rendering the write and
within the pool's bounds, never on the transaction the violation aborted, so the
request pays nothing; a key it did not read, or over columns the input does
not carry, names nothing (`.claude/decisions/create-fills-what-the-grants-pin.md`).

## The ambient context

Singletons read per-request state from core's one ambient context, never from
a task-local of their own: the **executor** (`nest-rs-database` owns the seam,
the `Executor` trait and the one install and read API, `nest-rs-seaorm` the
pool-or-transaction handle, tier 2, which nothing public names) and the
**ability** (`nest-rs-authz`) are two of its values, and a package adds its own
by implementing `AmbientValue`, whose `carry` says how far the value travels and
`reenter` what a captured value is inside another unit it is re-entered in
(`.claude/decisions/ambient-carry.md`).

**A continuation that can outlive the transaction never holds it.** Where a
unit continues after the future that accepted it, the executor steps down to
the pool — a `Pool` unit of the binding that opened it: a streaming body, a
DataLoader batch, work held for the commit (an emitted event's dispatch, whose
listeners each open a unit of their own through that binding) — and is dropped
on a task handed to
`TaskContext`, a connection's next message and a job's envelope, where a write
opens a unit of its own. The ability crosses everywhere but a job's envelope.
One exception is planned: a mutation operation's batches on the
operation's own transaction, joined before the field's savepoint settles.

**The executor** is installed by each edge running its unit of work through
the one port, `nest_rs_database::run_unit`, over the `dyn UnitOfWork` the
driver's binding provides — resolved once at mount or boot, never per unit,
the bus preferring the one its emitter ran under;
with none bound a unit runs bare, a host whose generated code runs `Repo`
(`#[crud]`, a bound row, a GraphQL-exposed entity's service —
`#[expose(service = S, graphql)]`) is refused at boot naming the binding, and
any other `Repo` call fails closed
(`.claude/decisions/declared-need-refused-at-boot.md`). A driver implements
that one trait and binds it through `nest_rs_database::provide_unit_of_work`,
which serves every edge and the kernel's own units; an app lists no data
context. Each edge commits on its own unit's outcome: an HTTP request on
its success — a handler `Err` or a `4xx`/`5xx` it answered rolls back,
whatever a filter or an interceptor then answered (a safe method runs on the
pool, the unit opened by the edge's `run_unit` around the request's whole
pipeline, and so does a request carrying units of its own, `/graphql` and
`/mcp`; what the router answers itself opens none); a GraphQL operation
once it executed with data in its answer, each mutation root field in a
savepoint of it rolled back when the field answers `null` for an error
(`.claude/decisions/graphql-transactions.md`);
a WS message on its success — an error frame fails it, whatever a filter or an
interceptor then answered, and a frame no handler reads opens none — a connection
hook unless it unwound or was cut at
its deadline; an MCP operation on `Ok` with no tool error in band (`isError`); a
queue attempt, a tick, a listener call, a lifecycle hook and a binary's
`App::system_unit` (system work, under the Job scope) on `Ok`. A unit of its
own gets a **lazy** transaction — `BEGIN` deferred to the first data-layer touch, **a read included**. Guards
run inside the unit, so a denied unit never touches the data layer and opens
no transaction at all.

**The ability** is what `AuthzGuard` attaches (`cx.attach`): ambient for the
rest of the unit once its guard stage passed. A unit whose posture names
nothing — a bare `#[public]`, one stating none — runs under the `ReadsWithheld`
marker its guard stage attaches, as a WS connection hook does, and
`current_ability` withholds the ability there, so a read no posture named fails
closed, as a write does before its hook — and `nest-rs-http` knows
nothing of authz or the ORM
(`.claude/decisions/unmasked-reply-withholds-the-ability.md`). A job withholds
nothing: `Repo` reads no ability there as system work, wider than the one it holds.

## What waits for the commit — the event and the job

Only the unit of work holding the transaction knows whether its writes
landed. `nest_rs_database::after_commit(work)` hands work to the transaction
the ambient executor holds (`HeldTransaction::after_commit`), and runs it at
once on the pool; every unit settles through its driver's `OpenUnit::settle` (SeaORM's
`LazyTransaction::finalize`), which runs it once the transaction committed (or
the unit succeeded with nothing to roll back) and drops it on every other
outcome; whoever waits for that commit, a unit or a block on the pool, waits for
it by `wait_for_held_work`, the port's, as long as its caller has time and never
past it, so a slow listener never turns a committed write into a timeout. Held work runs under what its
unit carried into the commit: the pool, the scope, the ability and every
value that crosses. A panic in it is contained
and logged at `error` — the commit already stood, and an unwind would turn it
into a failed attempt a queue replays.

**`EventBus::emit` dispatches through `after_commit`, without being asked.**
An event announces a fact, and a fact its transaction rolled back never
happened: a listener never pushes a job, notifies or calls out about a write
that did not land, and a statement it fails never poisons its emitter's
writes. With nothing to wait for it dispatches before `emit` returns. **Each
listener is a unit of its own, settled on its `Result` within its own
deadline**: opened through the binding its emitter ran under, the app's for an
emitter under none (a task handed to `TaskContext`, whose listeners run under a
request's scope and the ability it carried), bare in an app binding none, one
transaction unless `transactional = false`, its `Err` rolled back and filed at `error` — at
`warn` once a layer answered it, or for a `503` a filter answered or its chain
carries — while the chain goes on — so an event a listener emits waits for that listener's commit. An open `EventBus::stream` reads the event at that same point, ahead of the listeners, and opens no unit.

- **Waits:** every unit of its own — a mutating HTTP request, a GraphQL
  operation (a savepoint per mutation root field), a WS message or connection
  hook, an MCP operation, a queue attempt, a scheduled tick, a listener call, a
  lifecycle hook, a binary's `App::system_unit`.
- **Runs at once:** a pool — a safe request, a GraphQL query, a subscription,
  `transactional = false`.
- **Not waited for:** a transaction the caller opened itself (a `db.begin()`,
  as inside `retry_on_conflict`) — its commit is the caller's, so the caller
  emits after its own `commit`. A listener reached sooner runs in a unit of its
  own beside it, never inside it; in an app binding none it runs bare, with no
  executor, so its `Repo` call fails closed
  (`.claude/decisions/listener-transaction-of-its-own.md`).
- **Handed on:** an atomic block (`nest_rs_database::atomic`) hands its
  after-commit work to the enclosing unit on release and drops it on
  rollback; on the pool it is a transaction of its own and settles its work
  like any boundary.
- **Written into it:** a job pushed inside a transaction the binding opened
  (`push`, `push_many`) is a record of that transaction, filed by the queue
  port's relay once it committed and never on its rollback, so its receipt is
  honest; a unique key is checked then, a record whose key another job holds
  superseded at `info`. A pool and a binding keeping no outbox file it at once,
  a `db.begin()` of the caller's own changing nothing: a push beside one follows
  the unit around it (`.claude/decisions/transactional-outbox.md`).
- **Refused:** a WS broadcast, a storage write. Each is a call whose answer its
  caller reads — a send failure, an object key — and a deferred call would
  report `Ok` for work that may never be done. Inside a transaction it happens
  where it is written; work that must follow the commit is an event whose
  listener does it.
- **Another ORM's driver** says of each handle what it holds
  (`Executor::holds`): `Holds::Pool` or `Holds::Transaction`, each a trait with
  no default method, so rustc lists what it leaves out. A transaction
  (`HeldTransaction`) holds the work `after_commit` hands it, which runs under
  the `Commit` capture taken where the work was registered, its own pool
  re-installed inside under the scope read there (the trait method's rustdoc);
  it opens the savepoint an atomic block and a resilience attempt run in, and
  answers the `Outbox` a push is written into. The pool (`HeldPool`) opens an
  atomic block's transaction of its own and answers the `OutboxKept` a cancel
  reaches; the port runs `after_commit`'s work at once there. An outbox comes
  with an `OutboxStore` its binding binds beside the relay's module; a handle
  answering `None` keeps none, and its pushes are filed at once.

## What a create fills — the grants first, then the entity

**An authorized create's server-side columns are never a service's to
stamp.** The tenant and the author are `Create` grants in the
`AbilityFactory`: `Creatable` fills what they
pin and the input left unset, then re-checks the row against them, and a
column they leave undecided is refused, never guessed. An author is a grant of
its own, declared only for a subject that can author, so it never narrows an
update or delete. What no grant decides — the v7 key, a constant
(`#[expose(default = …)]`) — every insert through `Repo` fills from the column
defaults `#[expose]` registers, the shape `soft_delete` registers in, so the
entity's `ActiveModelBehavior` stays its own and `timestamps` stamps
`created_at`; a table no transport exposes carries no `#[expose]` and its
migration defaults the key to `uuidv7()`
(`.claude/decisions/create-fills-what-the-grants-pin.md`). Held by
`nest-rs-authz`'s and `nest-rs-seaorm`'s tests.

## What a write sets — the grant's columns

**A grant's `.fields` limits what a write chooses, in the write's own statement**:
`Repo::update` and `Creatable` read the columns set before a hook, a pin or a default
fills the row, refuse by name one no grant of the action permits, sending nothing,
and hold the row to a grant per column in its `WHERE` or a create's re-check, so a
relational rule is exact and no round trip is added. A row's columns are the union of
the grants it meets, on a write as on a reply. The key addresses a row and is `when`'s
to hold; a soft delete's stamp is the framework's. A replacement carries back what it
read: under such a grant `Updatable::update` drops a column left as it stands from the
statement, only where the caller may read it, or the refusal would tell it what the
row holds. An update is held to its rules' `.when` on the row as stored too, by the statement's
own answer: a refusal, or a drop before it, leaves its transaction unable to commit, and a
caller goes on past an `atomic` that answered `Err`, never one dropped (`atomic(timeout(d, update))`,
not `timeout(d, atomic(update))`). What an update may leave is said in `.from`, asked of `old` in
that same answer. A create or an update whose values alone leave an equality or a list its
grants ask is refused unsent, or a unique key would tell of a row held there
(`.claude/decisions/field-grant-limits-a-write.md`). Held by `nest-rs-authz`'s
and `nest-rs-seaorm`'s tests.

## Write capability is segregated, never a placeholder

`CrudService` carries the **read** half only. The write half is three opt-in
traits a resource implements when it genuinely offers the operation:
`Creatable`, `Updatable`, `Deletable`. A read-only resource declares no
`Create`/`Update` type — no `_unused` stub, no no-op conversion.

**`#[crud(service = UsersService)]` reads every type off the service it
names**, reached through the host's `#[inject]` field of that type — the
entity off `CrudService`, the inputs off `Creatable` and `Updatable`, the
answer off the entity's sealed `Exposed` — and **generates only the
operations a resource has** (`ops = [..]`, all five when omitted), over HTTP
and GraphQL alike: an op whose trait the service lacks is refused naming the
trait and the op, so a forgotten operation is a build break, never a no-op
mutation on the wire (`.claude/decisions/crud-reads-the-service.md`). A method the block
writes takes its op over, and a key only that op reads (`api(<op>(…))`,
`paginate`) is then refused, never dropped.

## The wire row — judged where it is built

Exposure is `#[expose]` (`AGENTS.md`, hard "no"); a column a later migration
adds never leaks by omission, and the entity *is* the wire contract, so a
handler returns the exposed type (`Json<User>`), never `Model`: **an `#[expose]`d
`Model` crosses no wire**, held by rustc: `#[expose]` emits, on it and on its
`ModelEx`, the impl of every trait that carries a row (serde's, `JsonSchema`, and
under the `graphql` feature async-graphql's `OutputType` and `InputType`), bounded
on what nothing answers, so using one reports what to answer instead and writing
another overlaps it, and refuses at the derive what it can read there.

**A wire row is judged once, on its whole `Model`, where `From<&Model>` builds
it** (`nest-rs-authz`'s `judged.rs`): the ability installed there decides at
`Read` which rows the caller may read and which columns, a rule the row cannot
decide counting as the last statement of `Repo` that reached it found it, and as nothing on
a subscription's push. A column its grants withhold is no value in the row — an
`Option` column, or one `#[expose(nullable)]` declares, reads `None` — so no shape
a body puts the row in ships it; a grant on `Read` or `Manage` withholding any
other column is a `MalformedRuleError` at `build()` naming it, and every edge's
schema says exactly what a reply can hold (the key required, nullable where a grant
may withhold it and described so — on the row's schema, never a route's, so it holds
whatever the posture). A job holding no ability is system work and reads every exposed
column, a row that answers inside a job and on a push to other connections alone;
anywhere else with no ability the row answers no one. A reply reads
`Read`'s grants whatever its posture's action: a write's `.fields` names writable
columns.

**The row carries who judged it, and answers no one else**: no public constructor
(a private proof field), no `Deserialize`, and the id of the ability that judged
it, which its `Serialize` and each of its GraphQL columns check against the one
installed where it answers. So a row carried into another request, a cache and a
publisher's push answer no one, a row judged for a caller refuses on a push to
other connections (`WsServer`'s `broadcast`, `emit_to`, `emit`), a system row
answers no caller, and a `#[field_resolver]` under such a parent refuses before it
runs (`nest_rs_graphql::__private::ParentProbe`). A row its grants refuse answers its
key alone in a GraphQL mutation's reply, which names the row it wrote, and
`FORBIDDEN` everywhere else, its key included, never `{}`; a list a body built
holding one fails the whole reply closed, which a `Repo` read never hands it. Held by `nest-rs-authz`'s
`judged` suites and `nest-rs-seaorm`'s `expose/dto.rs`.

`#[authorize(Action, Entity)]` or `#[public(Action, Entity)]` beside the
operation is the arming declaration on every edge: the decorator emits the gate,
and the unit reads under the caller's ability, an entity's posture and a
`#[capability]`'s alike, a visitor's where it names an entity; a unit declaring
neither withholds the ability from its reads. A site gated on `Manage` holds a row to every concrete
action where it reads (`condition_for`, `can`), and its reply shows what the
caller may `Read` (`.claude/decisions/denial-holds-whatever-the-token.md`). **The
gate is one function**, `class_gate`, on every edge; a capability
has no rows, so its posture licenses no visitor's read. A subscription's
items are pushes: what its stream builds as the socket polls it is judged for the
subscriber, and an item a refusal makes — a row, a list's, or one inside an
`Option` or a `Result` — leaves the stream; an object of the body's own holding one
arrives, its row answering no column. A `belongs_to` reads its
link off the judged row, so a key the grant withholds reads `null`; a `has_many`
groups its children by their key in the batch, its `#[expose]` its visible
opening. An MCP tool's answer is written inside its site; a GraphQL field's, root or
nested, which async-graphql resolves once the field returned, resolves under what it
judged its rows by (`nest_rs_graphql::__private::FieldAnswer`, through core's
`AnswerContext`, what crosses into a `Continuation::Answer`: the ability alone) — the
field resolvers below it, the batches it reads and a subscription's items included —
so an ability the field's own guards attached answers as one its request carried.
What a refused row or a
row judged for another caller files is one line per operation and per fact, naming
the unit as its `mounted` line does: the serializer hands its refusal to the edge
answering, which files it there (`nest_rs_core::__private::answering`), and one no
edge claims is filed where it is met; a GraphQL column names its root field's site,
which the operation notes as each root field runs, never the alias a client wrote,
and a refusal a scalar meets serializing a row (async-graphql's `Json`, which writes
`null` for it) is its root field's answer, the refusal's code, filed naming that site.

**A row of the framework's own ORM goes out by `.expose()`**
(`.claude/decisions/the-orm-exposes-its-rows.md`), which `RowJudge` judges on the ability's own
rules, asked of the row in memory by `ErasedCondition::decide`. A change to it keeps: `decide` never
answers another thing than the database, so a new kind of `Node` does not compile until it says what
it is of a row, `Undecidable` where the row alone does not tell, and enters `nest-rs-orm`'s e2e
`truth.rs`; `hold`, by which a condition reads a row, is written by `#[entity]` alone; what a column
is on every wire is its type's `WireType`, never a branch of a macro; and each field a GraphQL object
gains asks whom its row was judged for. What the row does not tell, the database says: a row is read by
`Entity::read` alone, and a statement answering whole rows writes them by `reading`, by `answered_to`
where it locks, whose null says that the row changed while it was waited for: `Lease::read` asks
again before anything reads it; what is not known is withheld; an answer that outlives its request's
own learns apart, by `answered_apart` or `AnswersApart`; a unit, a block and an attempt each run in an
`OpenBlock` of their own, settled as kept once the server answered, before which nothing beside them
shows a row by what they read; and a `Node` is told only where `decide` always decides it, which
`truth.rs` holds.

**A dispatched method answers no `Model`**, `#[expose]`d or not, held by rustc: every
type its return type spells is asked of `nest_rs_core::__private::RowProbe`, a
route's `#[api(response = T)]` and a GraphQL `derived` field's `into` included, and
opened as deep as it holds another, so an alias hides none. An edge says what its own
wrappers hold by implementing `Holds<ItsView>`, and a new wrapper of an answer takes
one. **What no type tells stays the body's
visible line**: a column a body reads off a whole `Model` and answers as its own
value — `initials(row.name)`, `row.email` in a DTO — a row a body serializes by
hand (`serde_json::to_value`, a push), and one a DTO's field or an app's own generic
wrapper holds, read in review
(`.claude/decisions/mask-provenance.md`, 2026-11-08 and 2026-12-29).

## Extractors and the carried ability

**`#[authorize(A, bind = S)]`** loads and authorizes through the service into the
operation's `Authorized<A, E>` parameter, and needs an `AuthzGuard` on the route:
on HTTP and GraphQL 404 absent, 403 denied; on an MCP `#[resource]`, through the
same load, one *Resource not found* for both, which hides existence.

Each edge's authz half lives in `nest-rs-authz` and its data-layer half in
`nest-rs-seaorm`, each behind the matching edge feature — **the split avoids a
dependency cycle.** What they guarantee:

- **The guard attaches the ability, and the request carries it**: on every
  edge `AuthzGuard` attaches the caller's ability at the request — a route's
  guards, a gateway's upgrade, the `EndpointGuards` a module declares for
  `/graphql` or `/mcp` (one authn→authz ordering) — and it is ambient for
  every unit the request carries: each GraphQL operation and MCP tool call,
  each WS message, a hook holding it off its reads. Nothing re-runs the chain below
  the request. A
  `#[public]` unit no ability reached, on an opened MCP endpoint or under an open
  upgrade, takes its actor's rules, or the visitor's, at its own `AuthzGuard`, the
  pool's included. **A visitor reads only inside a unit naming its read**
  (`#[public(Action, Entity)]`): `current_ability` answers none for a visitor
  anywhere else in a request, a bare `#[public]`, a nested GraphQL field, a relation's
  batch, so each fails closed where no line names the read. A job holding one reads by its
  grant, `with_ability` being the line there, and `TestApp::unit` stands in for a unit
  naming its read.
- **A dataloader batch** runs off-task under what its request carries into a
  batch — the request's values, never one field's, and the pool — captured where
  the request seeds its loaders (`RequestBatches`); nothing is bound for it. **Each
  key carries what judges the code asking for it and the batch lacks**
  (`AnswerContext::asked_of`), so a batch runs its method once for the keys asked
  under each ability, in turn, a key whose asker's reads are withheld reads nothing,
  and one group's error fails its own keys alone. No method starts once the
  operation is gone. A generated loader answers wire rows, judged under its key's
  ability. A field takes `nest_rs::graphql::DataLoader`, never async-graphql's.
- **Every narrowing holds its rule sets side by side** (`Ability`): a guard over
  another policy (`AuthzGuard<F>` beside another factory's, at one request or at a unit
  it carries), one replayed under another principal at either, `with_ability`, a
  capture re-entered. A row meets each one's condition, so a host opens nothing the
  pool, its controller or its endpoint refuses, shows the columns each one alone shows,
  and rules already held add none; the
  sets are never multiplied out, capped nor dropped
  (`.claude/decisions/repo-hands-out-no-connection.md`, 2026-12-29). The ability holds
  the policies applied to it and whom each decided for, for whom it changes nothing again
  (`AmbientAbility::holds_for`), and keeps what it was
  narrowed to under each further one and each rules given (`narrowing.rs`), so the rows
  under a policy share one ability and a batch; a visitor's is narrowed to visitor
  rules.
- **No edge has a data context of its own**: each runs its unit through the
  port, so commit and rollback cannot drift between edges.

## Queue attempts and ticks

**The unit is the edge's own `run_unit` around the pipeline** — a queue
attempt's, a tick's and a listener call's through `run_unit_bounded` — so the
interceptors and exception filters run inside the transaction, and a failure
a filter answers still rolls it back.

**One transaction per attempt is the default**, settled through the same
`finalize`: a job failing halfway leaves nothing for its retry to write again.
Being lazy, it needs no safe/mutating verb — a job that never touches the
database opens none, and **a read is a touch**, so a read-only job pays a
`BEGIN`/`COMMIT` and holds a connection for the attempt.

**`transactional = false`** runs on the pool, for two shapes only: a job
bracketing long work that is not the database's, and a job keeping a
`Checkpoint` — a save is stored at once while a rolled-back attempt undoes its
writes, so a retry would resume past undone work. The decorator refuses a
`Checkpoint` on a transactional method. Such a job owns its idempotency.

**An abandoned attempt holds its row locks until its statement drains.**
Dropping an attempt mid-statement — a worker's drain window closing, the
scheduler stopping a tick at its shutdown bound — leaves its transaction open,
because sea-orm cannot send the rollback while the connection is busy. The
framework owes the event: one `warn` on `nest_rs::orm` with
`outcome = "abandoned"` for a drop before settling; a drop during it leaves the
settle running on the driver's task, which the close drains. A body cut at its
deadline is settled, not abandoned, but its rollback likewise waits for the
statement it left running, which the statement budget bounds: nothing cancels
that statement sooner.
A worker's `shutdown_timeout` is therefore the ceiling on how long a dying
worker holds locks.

**An escaped executor fails the attempt whether or not it had opened
anything** — a spawned task holding it can still open a transaction and write,
so `FinalizeOutcome::Escaped` carries no "nothing opened" flag a reader would
take for a promise.

**An unsettled attempt carries why, and the database says so.** A failure
*before* `COMMIT` left nothing durable, so connection loss and conflicts are
retryable; *at* `COMMIT` only a serialization conflict or deadlock is, and an
in-doubt commit aborts, because replaying what may have landed writes twice.
The framework replays only what it knows rolled back (`retry.rs` holds the
two predicates), so **a timeout, a unit's or a policy's attempt's, is retryable
only when it cut the body**: a
commit that did not answer within the driver's settle net, or met anything but
an `ERROR` that undid it, is in doubt (`UnhonouredError::IN_DOUBT`;
`is_refused_commit`), an atomic block's own on the pool as a unit's,
dead-lettered, reported `retryable=false`, and never sent again by a resilience
policy, a method's or a client's. Whatever decides another run reads it off the chain
(`nest_rs_database::__private::is_in_doubt`), before any status or disposition and
beneath what hides a cause from an answer. A caller cut before it was told has no
error to read: its driver's `UnseenCommit`, dropped unanswered, tells `run_unit` and
the policy's run around it (`decisions/deadline-order.md`). **The promise is the transaction's, not the attempt's**:
work stepped outside it — an HTTP call, an S3 write — is replayed with the
body.

**The transaction bounds a retry, never a redelivery.** Delivery is at least
once (`AGENTS.md`, hard "no"), so a worker dying between `COMMIT` and recording
the outcome redelivers a job whose writes landed. The default removes the need
for an idempotency key against the framework's retry, not against the
backend's redelivery; `transactional = false` needs one against both.

**A schedule reports the classification and does not act on it**:
`#[every]`/`#[cron]`/`#[after]` have no retry budget or dead letter, so the
next occurrence is the same either way.

## Dataloaders and relations

**A `#[dataloader]` batch method** lives on the service, uses `Repo`, and
returns `Result<HashMap<…>, E>` — infallible only when it truly cannot fail.
A database error is never an empty batch.

**Relations resolve themselves.** A `belongs_to` or `has_many` field marked
`#[expose]` on an exposed entity becomes a GraphQL field resolved by a
dataloader that `#[expose(name = "…", service = <Path>, graphql)]` emits on the
owning service, reached from the inverse side without naming the other service. Every
batch goes through `Repo::scoped(Action::Read)`, so row filtering applies, and
builds each wire row judged for the caller (*The wire row*).
The serving adapter imports the target's module, and a schema serving a
field whose loader's owner the app does not reach — a relation, a root field's
or a `#[field_resolver]`'s `&DataLoader<L>` parameter — is refused at boot naming
that module. Leaving a relation unexposed opts it out; write a
`#[field_resolver]` for a custom shape.

**A service touching another entity injects that entity's service; the FK
loader belongs to its owner's service**, never the consumer's.

async-graphql allows one `#[ComplexObject]` per wire type, so a custom
`#[field_resolver]` and an auto-resolved relation cannot share an entity: pick
one source per type.

## The framework's own pool

`nest-rs-database`'s `postgres` feature opens the connections of the ORM to come, reached
through `__private` alone until it is handed to apps
(`.claude/decisions/the-orm-opens-its-own-pool.md`: what the pool guarantees, and what it
refused). Three things a change to it keeps: a setting of a connection comes from the URL
and from nowhere else; a session is spoken to through `Connection`, which closes it on
any exchange that did not end; and an error, a line or a metric says a server's code and
the names of the schema, its words only where a connection was opening and they quote
nothing. A command that needs a session to itself opens it with `DirectDialer`, never from
the pool and never through a pooler
(`.claude/decisions/migrations-go-up-and-down.md`).

A unit of work runs on it through `DatabaseUnitOfWork`. A change to it keeps: a statement takes
its unit's turn from `UnitTurn` alone, and a write condemns its unit until `keep` vouches for it; a
transaction ends on a task of the pool's, a block's own as a unit's; every wait is bounded, and
`settle_net` stands past their sum; and a `COMMIT` is judged by the commands the server completed,
never by a code alone, one nothing answered being in doubt wherever it was sent, with its marker in
the error's chain.

Its entities, conditions, reads and writes
(`.claude/decisions/the-orm-types-its-entities.md`, `the-orm-types-its-writes.md`) keep
these: a table is written with the filter of its live rows, and a write with the reading of
the row it leaves, in `table.rs` alone; a relation read with rows is a table with its own
filter, in the `ON` or in its own statement, and its keys go in one array
(`.claude/decisions/the-orm-loads-its-relations.md`); nothing is joined to a row a statement locks, an
`EXISTS` included, which PostgreSQL would ask again of the row it pointed to before
(`.claude/decisions/the-orm-walks-and-locks.md`); a text reaches a statement as a
`&'static str`, and a value through `Sql::bind`, which writes its type; many rows are one
array a column, and one their statement leaves out is told by the path of one row; what a
write sets a column to is an implementation of `Settable`, for an insert and an update
alike, kept in one `Changeset`; a row is made whole by `FreshRows::row` or by
`RepoScope::changing`, and each ends by `Changeset::fits`; a type the database compares
otherwise than Rust does is read by no field; a column's type is one implementation of
`Scalar` and of the capabilities it has, never a branch elsewhere, and an operator asks
for one, so a `Secret` is never ordered and a document never compared whole; one holding a
`Secret` is never sent.

**Every path to a row takes its caller's filter**
(`.claude/decisions/the-orm-holds-every-row-to-its-caller.md`). A statement that finds rows takes a
`RowFilter`, which `held` alone writes, with what a row can fail behind its `CASE`; whose rows
they are comes from `RepoScope`, read off the unit, every rule set of its ability asked; a verb
is a builder of `nest-rs-orm` whose constructor stays in the crate. A write is judged by its own
statement, and its reader asks for the answer, through `judged` or beside a count; a key a write
gives is asked in its own statement, by `Reference::all`; a refusal names columns, never a value.
What a statement asks of its rows goes to `RepoScope` as its `Criteria`, held to the columns its caller
may read: a new field of one does not compile until `asks` answers for it. A group is written by
`by_group` alone, and a select inside a statement by `inner` alone, each of which fences what a row can
fail (`.claude/decisions/the-orm-selects-values.md`); a new place for a select answers `asks` for it, and
ends its `EXISTS` by `closed`. Whose rows a relation reaches is said by the statement that starts,
`Sql::starting`, or by the select inside it, `inner`, and by nothing in between.
What a delete takes with it is `RepoDeletion`'s alone. The types hold the filter; review holds that
a new path joins its table in `nest-rs-orm/tests/e2e/repo_scope.rs`. What links two rows is an entity
of its own, whose rule is asked beside those of its two ends, and a write through a relation finds its
links by `LinksOf` alone (`.claude/decisions/the-orm-links-its-rows.md`). Outside `Repo` and the
migrations, `nest-rs-orm` sends three things alone, and none answers a row of an entity: an advisory
lock; what `seed` asks before it boots, its lock and whose the database is; and what moves its counted
columns past the keys a seeder gave (`.claude/decisions/the-orm-seeds-its-database.md`).

An entity belongs to the innermost module whose folder holds it, and the boot compares those of
the modules an app imports with their tables, so a schema that is not theirs refuses it
(`.claude/decisions/the-boot-holds-entities-to-the-schema.md`). What an entity comes to say of its
table goes in `TableShape`, from the entity and from the catalog, and `differences` compares it:
never a check of its own, which review holds; the draft of a migration answers each of its
differences in a `match` of its own
(`.claude/decisions/a-migration-is-drafted-from-the-entities.md`). No text of an expression leaves
the catalog of an app's database, since it may hold a value.
