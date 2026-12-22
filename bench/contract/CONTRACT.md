# The scenario contract

Every provider under `../sut/` implements **exactly** this HTTP surface.
A provider that fails `conformance.sh` is not benchmarked — no number is
ever published for a non-conforming SUT.

The point of the contract is symmetry: each SUT is written the way its
own framework's documentation teaches (idiomatic NestJS vs idiomatic
NestRS), but what goes over the wire — and how deep the request travels
inside the framework — is identical.

## Tiers

| Tier | Route | Response | Measures |
|---|---|---|---|
| T0 | `GET /ping` | `200`, `text/plain`, body `pong` | Transport floor (control) |
| T1 | `GET /hello` | `200`, `application/json`, body `{"message":"Hello World"}` | Framework overhead: routing + DI + serialization |
| T2 | `GET /layered`, `Authorization: Bearer bench` | as T1 | A guarded route with one interceptor: the per-request layer pipeline |
| T3 | `GET /stream` | `200`, `text/plain`, body `chunk\n` × 16, written as 16 chunks | A streamed body: the per-frame cost |
| T4 | `POST /echo`, body `{"message":"Hello World"}` (`application/json`) | `200`, `application/json`, the body echoed | Reading and decoding a request body |
| T5 | `GET /large` | `200`, `application/json`, 1 000 items `{"id":n,"message":"Hello World"}` | Writing a large body (34 891 bytes) |
| T6 | `GET /chirps` | `200`, `application/json`, the 50 newest chirps by id, each with its author (17 606 bytes) | Reading a list and its relation from Postgres |
| T7 | `GET /chirps/{id}` | `200`, `application/json`, that chirp with its author; `404` for an id no row holds | Reading one row by its key, with its relation |

Bodies are compared **byte for byte** against `golden/`. Golden files
carry no trailing newline. The media type must match (`text/plain` /
`application/json`); charset parameters are not compared.

## Required stack depth

- **T0** — a controller/handler returning a static string. No service
  call. This is the floor every other tier is read against.
- **T1** — the request MUST traverse: router → controller instantiated
  by the framework's DI container → **injected** service method
  returning the greeting → DTO/object serialized by the framework's
  standard JSON path. Inlining the string in the handler, bypassing DI,
  or hand-writing the serialization disqualifies the SUT.
- **T2** — T1's depth behind the framework's own guard, bound on the
  route, admitting `Authorization: Bearer bench` and refusing a request
  without it (`401` or `403`), and one route-bound interceptor that runs
  the rest of the request and returns what it answered.
- **T3** — the framework's own streaming response (a `StreamableFile`
  over a `Readable`, a `Body` over a stream), never a buffered body.
- **T4** — the framework's own body binding into a DTO and its JSON
  path back; no validation on either side.
- **T5** — T1's depth, the 1 000 items built by the injected service.
- **T6, T7** — router → controller instantiated by the DI container →
  injected service → the framework's own data layer, as its database docs
  teach it → its standard JSON path. Every request reads the database and
  nothing is cached; how many queries an ORM sends is its own.

Stack depth cannot be verified by `conformance.sh` — it is enforced by
review of the SUT source, which is deliberately small enough to read.

## The database

Two tables, every column not null and no index but the keys:

| Table | Columns |
|---|---|
| `authors` | `id` uuid key, `username` text, `created_at`, `updated_at` |
| `chirps` | `id` uuid key, `text` text, `author_id` uuid referencing `authors`, `created_at`, `updated_at` |

An instant's column is typed as each framework types it. Each provider's own
migration makes the tables, and `dataset.sql` alone fills them.

The database, its rows, the pool, the server's cores and the TLS mode are the
harness's: the same for every provider, and recorded in each result. A provider
names only the variables its framework reads them from. The server keeps its
own defaults and runs on the SUT's host.

Before anything is measured, the gate asks for `/chirps` over empty tables (`[]`),
then for the golden bodies over the dataset, then counts the connections the
server holds after a burst: no more than the pool, every one over TLS.

**Authorization**: the contract holds no account, so both routes are open, each
in its framework's own way. nestrs declares each read (`#[public(Read, …)]`)
behind its `AuthzGuard`, whose visitor rules grant `Read` on the two entities,
so every query carries that scope. NestJS binds no guard: a route without one is
open.

## Runtime posture

- Production build: `cargo build --release` / `nest build` + `node
  dist/main` with `NODE_ENV=production`.
- Framework defaults **as scaffolded by each framework's own CLI** —
  no tuning, no middleware removed or added beyond what the scaffold
  ships. A NestJS SUT is `nest new --skip-tests --no-observe` as
  generated, plus the `hello` and `chirps` modules, controllers and services
  that `nest generate` writes and the `db/` files NestJS's Drizzle page shows,
  its adapter swapped for the `NodeAdapter` the
  way NestJS's HTTP adapters page shows (`npm i @nestjs/platform-node`,
  `new NodeAdapter()` passed to `NestFactory.create`). That adapter
  answers a string as `text/plain`, so T0 carries no header of its own.
- No per-request telemetry on either side: `nest new` offers the
  `@nestjs/observe` agent, which reports to a hosted service under an
  account's keys, and the SUT declines it (`--no-observe`, the CLI's own
  answer without a terminal). nestrs installs OpenTelemetry as the `main`
  `nestrs new` writes does, which exports nothing until an endpoint is set,
  as its `exported` variant sets one. Logging stays as each framework ships
  it: NestJS writes boot lines only, and nestrs writes its access line — one
  line per request at `info` — which its `quiet` variant turns off.
- No reverse proxy, no compression, which neither framework does by default,
  and no TLS on the port the load reaches. The connection to Postgres is always
  TLS, the server's certificate and name verified.
- Cold start reads differently: nestrs dials Postgres at boot, node-postgres at
  its first query.

## Variants

A variant measures one provider's own option, in a boot of its own, and is
declared in its `provider.toml`. It is never compared across providers: a
provider that does not declare it has no number for it.

| Variant | Declared as | Tier | Measures |
|---|---|---|---|
| `t1-h2c` | `h2c = "true"` | T1 over HTTP/2 with prior knowledge on the cleartext port | The HTTP/2 path, which the transport serves without an option |
| `t1-quiet` | `quiet_env = "K=V"` | T1, the SUT booted with that environment | The per-request log line's cost, by turning it off |
| `t5-compressed` | `compressed_env = "K=V"` | T5 with `Accept-Encoding: gzip, br`, the SUT booted with that environment | Content negotiation and compression of a large body |
| `t1-exported` | `exported_env = "K=V"` | T1, the SUT booted with that environment, exporting over OTLP/HTTP to the OpenTelemetry Collector the harness runs on the load's cores (`harness/otelcol.yaml`), which discards what it takes | Exporting each request's trace, durations and log line, at the SDK's defaults |

The gate checks a variant before it is measured: `h2c` answers `/hello` over
HTTP/2, `compressed` answers `/large` with a `Content-Encoding`, `exported`
hands the collector what it exports: a span, else a log record, else a metric
point, waited for before the measurement: up to 15 s, or 90 s for metrics alone,
whose reader exports once a minute.
An exported tier also records the spans, log records and metric points the
collector took, the requests its warmup and runs sent, and the spans and log
records the SDK's queues dropped, as the SDK counts them on the SUT's console
at its exit: a batch processor at its defaults drops what its queue cannot
hold, and the share it kept is read beside the figure it cost.

## Adding a tier

A new tier is a new golden file + a table row here + one route per SUT. A tier
that reads rows takes them from `dataset.sql`, and its golden is derived from the
formulae there, never copied from a provider's answer.
It exists only once every current provider passes it — a tier no
provider implements yet is dead spec.
