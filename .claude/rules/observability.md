---
paths:
  - "crates/nest-rs-core/src/logging.rs"
  - "crates/nest-rs-core/src/trace_context.rs"
  - "crates/nest-rs-core/src/operation_log.rs"
  - "crates/nest-rs-core/src/panic.rs"
  - "crates/nest-rs-core/src/error_message.rs"
  - "crates/nest-rs-core/src/said_errors.rs"
  - "crates/nest-rs-core/src/beside_console.rs"
  - "crates/nest-rs-core/src/request_scope.rs"
  - "crates/nest-rs-http/src/trace_context.rs"
  - "crates/nest-rs-http/src/access_log.rs"
  - "crates/nest-rs-http/src/response_body.rs"
  - "crates/nest-rs-queue/src/envelope.rs"
  - "crates/nest-rs-opentelemetry/**"
  - "crates/*/src/unit.rs"
  - "crates/*/src/target.rs"
---

# Observability — trace context, operation spans and lines

`AGENTS.md`, *Observability*, holds what every event obeys — its target, its
level per layer, a constant message plus fields, the error chain. This file is
the model behind it, and the target table.

## Correlation is W3C Trace Context, in the kernel

**The correlation primitive is W3C Trace Context and it lives in
`nest-rs-core`.** A `trace_id` names a whole distributed operation; a `span_id`
names one unit of work in it — an HTTP request, a WS message, an MCP operation,
a queue job, a scheduled tick — and each names the span that caused it. It is
minted by whoever accepts the work, or continued from what carried it. A
primitive cannot be optional, so it depends on no crate an app may decline, no
collector and no authentication. It is read through `current_trace_id()` and
`current_span_id()` at every edge; every HTTP request the framework sends, and an
app's own reqwest client through `nest_rs::reqwest::ReqwestMiddleware`, carries it
through `HttpClientRequest`, and any other client sends `current_traceparent()`. There is no separate request id:
`X-Request-Id` is upstream data, recorded as a captured header behind a trusted
peer, never an identity (`.claude/decisions/trace-context-over-request-id.md`).

- **Trust is one decision, one list**
  (`.claude/decisions/trusted-proxy-ranges.md`). An inbound `traceparent` is
  continued only from a peer in `trusted_proxies` — the evidence
  `X-Forwarded-For` is weighed on — and restarted otherwise, which is what the specification defines
  a front gate to do; an ungated one lets a public client pick its trace and set
  `sampled` on traffic it generates. `tracestate` is forwarded **verbatim**
  wherever the trace is continued, and dropped with its `traceparent` wherever
  it is not.
- **What the caller reads back is `traceresponse`**, the working group's
  response form — standards-track rather than a Recommendation, and stated as
  such. It carries the trace this service actually used, which at a front gate
  is deliberately not the one the caller asked for.
- **`actor_id` is an audit identity, never an authorization input.** The authn
  guard writes it when it resolves a principal; absent means anonymous. It is
  ambient (`set_actor_id`, write-once; `current_actor_id()` wherever the
  framework carries work) as well as on the unit's span, under the semantic
  conventions' `enduser.id`, personal data that leaves with every span it is on
  (`.claude/decisions/actor-under-enduser-id.md`), and no sentinel is ever
  returned — `""` or `"anonymous"` would read as an actor of that name. What a
  caller may do is the ambient `Ability`; branching on `actor_id` in a service is
  an authorization decision outside a guard. **The tenant is the opposite**: an
  authorization input, made ambient by the authn guard from a verified
  principal alone (`current_tenant_id()`), and never a line field.
- **The sampling flag is shared and updatable**: a sampler decides after the
  span exists, and an outbound `traceparent` must not carry a decision nobody
  made.
- **The observability stack enriches; it never owns.** `nest-rs-opentelemetry`
  mints no identifier — its `IdGenerator` adopts the kernel's, so the export and
  the log lines name one request by one value. It adds the remote parent link
  and the sampler's verdict, and owns neither the span, the operation line nor
  the trace context.
- **An app records metrics through `nest_rs::opentelemetry::Metrics`**, whose
  instruments the OpenTelemetry Metrics API names; no `opentelemetry` type
  reaches its code.
- **A unit's duration is its edge's convention's histogram**, declared beside
  the unit (`unit!`'s `duration:`) and recorded from its span whatever the
  console or the sampler keeps, keyed by the server's values alone: a field
  holding what a client sent is `MetricAttribute::known`, `_OTHER` outside its
  set, and an error value keys as `_OTHER`, never by what it says. A unit no
  convention gives a duration declares none
  (`.claude/decisions/unit-duration-from-its-span.md`). Each declaring edge's
  suite proves its span fills every field the duration is keyed by.
- **What a driver sends is a client operation** (`nest_rs_core::client_operation`):
  timed by the driver only while something records them, named and keyed by what
  the operation does — a statement's summary, a command's name — never by a value
  it carries, and a span only under a traced unit, at most the SDK's default
  export batch of them per unit, its span counting the rest: the exporter's
  queue is every unit's, and one unit's loop takes no more of it than that.

## Propagation — task, process and response

The edge owes propagation at every boundary it crosses.

- **A task.** A framework `spawn` that does not carry the span roots its events
  at nothing; a new spawn is presumed to owe it until checked.
- **A process.** A queue job carries `traceparent` and `tracestate` in its
  envelope, and the consumer continues from them, so the job is a **child of the
  enqueue**. An envelope carrying none is a legacy or foreign payload and starts
  a trace, never a refusal. W3C `baggage` rides beside them, propagated into
  every push the job makes and trusted by nothing.
- **A response.** **A unit of work ends when its answer ends, not when its
  handler returns.** A streaming body — `#[sse]`, a download, anything over a
  `Stream` — is polled after the handler, with the edge's task-locals unwound,
  so the HTTP edge re-installs the request (`RequestContinuation`) around every
  body poll, at the body, for every streaming response — what the handler ran
  under when a route returned one, captured as its `Body` continuation —
  **whatever the access log is set to**: a primitive true for short responses
  and false for long ones is absent exactly where a long operation needs it.
- **A continuation that outlives its request inherits identity, never
  resources.** A socket opened by an upgrade takes the upgrade's trace, actor
  and the ambient values that cross a `Connection`, never its scope or its
  transaction; pinning the request's scope for the socket's life is the
  defect, so each operation it carries opens a scope of its own — a WS
  message, a graphql-ws query, mutation or subscription. Where the framework
  dispatches inside the connection, the operation is the unit and the
  connection a field (`ws.message` carries `ws.connection_id`);
  where it cannot see one, the connection is the unit (`graphql.subscription`).
  Lifecycle hooks are units too (`ws.connect`, `ws.disconnect`): a hook is
  developer code that logs and writes like any handler.

## The operation span

**`operation_span!` is the only place the canonical fields are declared** —
`trace_id`, `span_id`, `parent_span_id`, `enduser.id`, and the outcome's
`error.type`, `otel.status_code` and `otel.status_description`. `tracing` fixes a span's
fields at creation, so recording a field no span declared is a silent no-op,
and declaring a field nothing fills is the same defect with the opposite sign.

- **The span reports the route template, never the path as addressed.**
  `http.route` is what a backend groups latency on, so an id in it is one group
  per id; the addressed path is `url.path`. The exported name is `otel.name`,
  `{method} {route}` once the router has matched — the router's fallback is
  named for its mount's catch-all, `/{*path}` — and the method alone when
  nothing matched: naming an unmatched span after its URL lets one scanner fill
  a tracing backend; a method outside the known set reads `HTTP` there.
- **`otel.kind` values are the variants of `operation_log::Kind`**, and only the
  kinds this framework emits are declared; the edge that first needs another
  adds it.
- **The span says what the line says, and neither says `ok` for a unit whose
  work rolled back.** Wherever an edge files a line it records
  the outcome on the unit's span, so anything but `ok` exports as `error.type`
  with the same word and an `Error` status, or with the finer class its
  convention asks: an HTTP `5xx` its status code, an MCP tool's error in band
  `tool_error`, a JSON-RPC error its code, which `rpc.response.status_code`
  carries too. A failure the convention reads as the caller's own — an HTTP
  `4xx`, a JSON-RPC code the MCP conventions name so — records its code
  alone: the server failed nothing. A WS message, a GraphQL operation or root
  field and a graphql-ws socket, which no convention gives such a code, record
  nothing for a failure their caller earned, any answer but a `5xx`'s class,
  their line still filing `error`
  (`.claude/decisions/client-error-is-its-line.md`). A unit the server failed
  says why on its span too: the sentence its failure line files as `error`, or
  its panic line's, is its status description, kept where that line is filed
  (`operation_log::record_cause`) and written only with the error the unit's
  own line records, never for a failure its caller earned. A request cut
  before it answered is named for the template its route table entry
  recorded, never exported anonymous.

## What a log line carries

**Every log line carries the trace context of the unit that emitted it** —
`trace_id`, `span_id`, `actor_id` — **and no span state**: no span's attributes,
no span's name. The formatters (the kernel's text and JSON formats, in
`crates/nest-rs-core/src/logging.rs`) are the same two whichever subscriber is
mounted — an app's, OpenTelemetry's, or a binary's with no `App` through
`nest_rs::core::logging::install_console` — and read the
ambient correlation rather than the span scope: a span's fields belong to the
span, `tracing` would render a whole scope (one `trace_id` per nested level), and
the context outlives the span where a streaming body runs. **Never write those
three as event fields.** **One event, said once**: a line restates nothing a
field or the enclosing span carries, and no two layers emit the same event.
**The formatter escapes every value**, so no field can forge a line.

**A value is described, never quoted** — in a line, an error or a reply
(`.claude/decisions/payload-never-quoted.md`): a URL is shown through
`nest_rs_config::endpoint_shown`, a `validator` failure through
`ConfigError::validation`, a serde failure through `DecodeError`, a driver's
error through the one `SafeLink` its type has (`ContestedSafeLinkError` refuses a
second); no sentence formats a raw `ValidationErrors`, a
serde error, a driver's error or a configured string. Held by review: no lint
reads a `Display`. `SafeLink` is one reader of a chain, and a `{:?}` or a `main`
returning the error another, past it: a holder keeping a driver's error or a cause
for its own `match` hands it out as a `SaidFailure`, which reads as `error_message`
does, and what a caller handed is said by kind, never kept. A test holds a failure
carrying a marked value to `nest_rs_testing::printed`, every reader at once.

**An edge's lines carry the server's values only**: what a client addressed
reaches them as the server's own name for it — the route template, a method
from the conventions' known set or a route's, the event or tool a handler
declares — or `operation_log::OTHER` where the server declares none, and a
refused value is said by kind, with the settings that would admit it. The HTTP
access line has two stated exceptions, `client_ip` and `user_agent`, which never
leave it (`.claude/decisions/access-line-names-its-client.md`); a guard's denial
of a request says `client_ip` too, every other line inside the request reaches
them by its `trace_id`, and a refusal in front of the edge, which none joins,
says them itself. The span keeps what the telemetry conventions require or
recommend (`.claude/decisions/payload-never-quoted.md`). Held by each edge's line
tests.

**A library's events are under the same rule**, since the framework's
subscribers write them: the crate that wires a library quoting a client's
payload or a secret declares its `LibraryClamp` beside the code that wires it,
at the level below which the library quotes nothing — read off its source,
never chosen for usefulness — and every subscriber the framework ships narrows
the filter it is given by the clamps, so a clamp never opens what the filter
closes and only a directive naming the library opens it. What a clamped line
reported that an operator needs, a framework line says instead, described. A
span's fields count as an event's do: an exporter ships them whatever the console
prints, and `LogCapture` holds no span, so a span's clamp is tested by `span_enabled!`
under `filter_dispatch`.
Held by each wiring crate's unit test and `nest-rs-core`'s `LogFilter` tests.

**A port error's internal-failure variant carries its cause**: a detail and an
optional source, built by `<variant>(detail)` or `<variant>_because(detail,
source)` (`ServiceError::internal_because`, `AuthError::failed_because`), never
a cause flattened into the detail with `format!`. The `error` field is
`error_message` of the error, never a hand-flattened detail, so the detail and
the cause's chain reach the line together, a decode failure or a driver's
error in it said without its value;
the variant displays the edge's constant, and the cause sits beneath an
`OpaqueCause` link, where an edge's search for what to answer stops, and which
hands every reader the cause as `error_message` says it. Held by each type's unit
tests.

Three deviations from OpenTelemetry's log data model, each deliberate:

- **`actor_id` is a top-level key.** The model's nearest equivalent is the
  `user.id` attribute; ours is an audit identity with framework-wide vocabulary,
  kept where an operator greps it.
- **`trace_flags` is JSON-only.** A JSON record may be joined against an export
  where the sampling bit decides whether the other half exists; a human at a
  console never acts on it.
- **`parent_span_id` is a span field and never a line field.** The model has no
  ancestry, and nothing renders a scope.

## The operation line

**Every edge files one line per unit of work, on `nest_rs::operation`.** The ids
relate lines; the line names the work — which route, event, job or tool — with
the edge's identity fields plus `outcome` and `duration_ms`, in **flat** field
names (a dotted name is ambiguous to `tracing` beside a path target). An edge
without it leaves its work anonymous on the console. No edge grows a config
toggle for it — `nest_rs::operation=off` is the family's one switch, and HTTP's
`access_log` pin is the one predating it — and the target names a category of
line rather than a subsystem (`.claude/decisions/operation-target.md`).

**A health probe is the one unit the framework quiets.** A request reaching a
route its mounting crate declared a probe (`crates/nest-rs-http/src/probe.rs`)
files its `2xx` line at `debug` — the exception to `info` for an edge's success
— and any other answer at `info`; one that starts a trace starts it unsampled,
which the sampler keeps, and its duration still records. A platform asks it every
few seconds, and a healthy answer says nothing
(`.claude/decisions/health-probe-starts-unsampled.md`). Held by `nest-rs-health`'s
and `nest-rs-opentelemetry`'s suites.

**A unit has one name, typed, rooted at the crate that declares it.** A
framework edge's is `<edge>.<unit>`: the crate that owns the edge declares it
with `unit!` in its `src/unit.rs`, from the closed edge vocabulary (`Edge`), and
the unit keeps the edge it was declared under (`Unit::edge()`), so code that
branches on the edge asks the unit, never parses its name. The kernel's are
`lifecycle.<unit>` on `nest_rs::lifecycle`, declared by `nest-rs-core` alone,
the test harness's `testing.<unit>` on `nest_rs::testing`, declared by
`nest-rs-testing` alone (`testing.unit`, the unit a suite runs a service in), and
the ORM's `orm.<unit>` on `nest_rs::orm`, declared by `nest-rs-orm` alone
(`orm.seeder`).
Any other crate declares `<its library name>.<unit>` on its own target —
`nestrs_kafka.message` on `nestrs_kafka` or `nestrs_kafka::consumer` — and its
units have no edge; the edge words, `lifecycle`, `testing` and `orm` are the
framework's, and `unit!` refuses a unit named after another crate, and a
package taking the `nest-rs-` prefix (`decisions/community-naming.md`). The span
(`operation_span!`), the line's `name:` (exported as `event.name` by an OTLP log
bridge) and its message all read that one constant through `operation_line!`,
which files the line and records the outcome; a literal does not compile.
A unit is named for the term its edge's specification gives what one dispatch
serves — GraphQL's are `graphql.operation` (the document's operation),
`graphql.field` (a root field) and `graphql.subscription` (the connection) —
and a field resolved below a root field, whose count grows with the rows its
parent returns, is no unit.

**A unit that does not settle still files its line**: `outcome = cancelled` for
one stopped first — by its caller, by the server at the shutdown signal, by the
shutdown window, with its worker — and `outcome = panic` for one that unwound.
No handler's return carries either, so the line is held by the one guard
dropped with the unit's future, `operation_log::FiledOnce`, over the edge's own
`Line` (code that must notice a stop can miss it), and a panic is contained
where the unit is dispatched. HTTP's line is the one exception: its request
guard hands the line to the body, which files it at the answer's end. Where a client waits, the unwind is
answered: HTTP answers it `500` with an opaque problem document and keeps the
connection, and a body already streaming ends; MCP answers an internal error, WS
an error frame with the socket kept, or `1011` on a socket whose connect hook or
subscription unwound.

- **`panic` names the unit that unwound, never one torn down by it.** A guard
  reads an unwind in progress (`Unwinding::Own`) only where nothing but its own
  unit shares the future it is dropped with. Where siblings share one — a
  GraphQL selection's fields — the unit catches its own unwind, files `panic`
  and resumes it, and a sibling dropped by it files `cancelled`
  (`Unwinding::Shared`).
- **A unit contains its unwind through `nest_rs_core::panic::contain`**, the
  one way the process hook `#[nest_rs::main]` installs learns the unit files
  the panic itself; any other panic the hook files once, on `nest_rs::app`. A
  task the framework spawns and files the end of is contained at its spawn,
  never read off its `JoinError`, whose `Display` quotes the payload.
- **The panic field is written through `nest_rs_core::panic`'s helper**, keyed
  by `panic::FIELD` and its location by `panic::LOCATION_FIELD`, never a
  literal, and tests assert the constants.
- **Each edge's suite proves which of its units file `cancelled` and `panic`.**

**A package's unit owes what an edge's does**: a `src/unit.rs` declaring it,
its span through `operation_span!` (a hand-written span gets ids from the
exporter's own generator, which no log line carries), one line per unit
through `operation_line!` — filed on `nest_rs::operation` like every other —
`cancelled` filed from a `FiledOnce` dropped with the unit's future, and
`panic` contained where the unit is dispatched (`panic::contain`).

## Targets are constants their concern's crate owns

A target is dotted, lowercase, and rooted at the crate that emits it:

| Emitting crate | Target |
|---|---|
| a `nest-rs-*` framework crate | `nest_rs::<concern>` — `nest_rs::http`; a family member roots at its family, `nest_rs::oauth::client` |
| the shared feature library | `features::<feature>` — each emitting feature declares `pub const TARGET` at its root (`features.md`) |
| an app crate, or a single-crate project | `<app>::<concern>` |
| a community package, `nestrs-<subject>` | `nestrs_<subject>` or `nestrs_<subject>::<concern>` — its crate, never `nest_rs::` (`decisions/community-naming.md`) |

**Every string the framework interprets is a constant.** A literal target is a
typo away from an event no filter selects. **The crate that owns the concern
declares it** (`nest_rs_events::TARGET`, `nest_rs_seaorm::target::ORM`): a central
table in the kernel would have `nest-rs-core` naming concerns it does not know
exist. **Owns, not emits** — a concern several crates emit on is declared once
by the crate the others already depend on and read from there. A crate owning
one concern spells it `TARGET` at its root; a crate owning several has a
`target` module (`nest_rs_core::target`, `nest_rs_http::target`). A `*-macros`
crate emits its surface crate's constant, rooted as `macros.md` says.

**The root is the crate, never the product**: a feature in `features` emits on
`features::…` whatever the binary is called, because a target's one job is to
say where an event was emitted. **A family member roots at its family**
(`nest_rs::oauth::client`), so `nest_rs::oauth=off` silences three role crates of
one standard — prefixing on purpose, a level a reader sees in the path. **No
other target is a raw-string prefix of another**: `EnvFilter` matches with
`starts_with`, so a toggle for one would silence the other
(`.claude/decisions/operation-target.md`). Held within a crate by a unit test
over its own targets (`nest-rs-core`'s `no_target_is_a_prefix_of_another`), and
across crates by review.
