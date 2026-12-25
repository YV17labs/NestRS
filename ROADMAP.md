# Roadmap

This file explains three things: what is planned, in what order, and what makes a release a major. Nothing here is
promised until a release's changelog lists it. Each item starts only once the owner says yes to it by name, and
`Status` records that yes.

Last reviewed **2026-12-03**, against two references and their registries on that day: NestJS 12.6.3 on npm, and
Laravel Rust 0.1.5 on crates.io (`laravel-rust`, MIT, in beta since 2026-12-01). The review of 2026-11-17 read NestJS
alone, and named it 12.1 where npm held 12.5.1. On 2026-12-22 the registries alone were read again: NestJS 12.7.6 and
Laravel Rust 0.5.0. An item names the version it was written against, and both references are read again when it starts
(§ 6).

**Each item is delivered when it is done**: one item, one release, then the next. An item's changes are built side by
side; items follow one another in the order § 5 gives.

| Status | Meaning |
|---|---|
| Proposed | Written down and sized, with no yes yet |
| Accepted | The owner said yes; its open questions are answered below |
| In progress | Being built by its issue's assignee, on the branch named here |

**A finished item leaves this file.** The change that finishes it removes its row and its section from § 5 and leaves
one line in § 3; its changelog entry and its docs page hold everything else. This file lists what is left to build.

---

## 1. The principle: the design comes first

**What makes the framework considerably faster, safer or simpler is built whatever it breaks**
(`.claude/decisions/semver.md`, 2026-11-25): the release holding the break is a major, it ships when it is ready, and
its changelog says what a program changes. A major line lasts until something better is found, no longer.

New capabilities arrive as minors. [The semver policy](https://nestrs.dev/semver/) lets a minor add each of these:

- a tier-1 item;
- a crate, an umbrella feature, a decorator key or a variable;
- a variant of a `#[non_exhaustive]` enum, or a field of a type with private fields;
- a field of a `#[config]` struct, built over `..Default::default()`.

**Every item in § 5 but item 11 is additive.** Each one is a new crate, or new features of an existing one, with new
variables and new `nestrs_*` tables. None of them changes something 7.0 already exposes. Item 11 replaces `sea-orm`, a
public dependency, so it lands in a major (§ 2). The others build on extension points 7.0 already has, checked in the
code on 2026-11-17:

| Seam in 7.0 | Where | What it carries |
|---|---|---|
| A guard may read the request body and set it back | `crates/nest-rs-http/src/raw_body.rs` | verifying an inbound webhook's signature (item 6) |
| An authn strategy receives the whole request, cookies included | `nest_rs::authn::Strategy::authenticate(&mut Request)` | sessions and API keys (item 8) |
| One execution pipeline, with its layers, for HTTP, a GraphQL field, a WS message, an MCP operation, a job attempt, a tick and a listener | `.claude/decisions/one-execution-pipeline.md` | idempotency and locale negotiation on every edge (items 5, 7) |
| `Problem` has private fields and carries `Retry-After` | `crates/nest-rs-core/src/problem.rs` | new codes, translated problems (items 5, 7) |
| A push inside a unit commits with its transaction | `.claude/decisions/transactional-outbox.md` | mail, outgoing webhooks and workflow starts bound to the commit (items 4, 6, 10) |
| Named instances of a resource | `.claude/decisions/named-instances.md` | named storage stores (item 3) |
| Ports with vendor bindings, refusing in-memory stores in production | `.claude/rules/architecture.md` | the locks and idempotency stores on Valkey and Postgres (items 2, 5) |
| Framework tables named `nestrs_<pattern>`, with migrations the CLI registers by reserved name | `transactional-outbox.md`, entry of 2026-10-21 | the tables of locks, idempotency, webhooks and workflows |
| In-process TLS test doubles | `nest_rs_testing::TestAuthority` | testing SMTP, an LLM server and a webhook receiver without a new CI service |

---

## 2. What makes a release a major: a better design, or a public dependency's major

A public dependency is one whose vocabulary an app writes in its own code (`.claude/decisions/public-dependencies.md`). Its
next major can only land in a NestRS major, and the README promises exactly that. **These libraries' release clocks are the
latest a major can come; a better design brings it sooner.** The table is their state on 2026-12-22.

| Library | `main` pins | Next major | Recent pace | What an app writes in it |
|---|---|---|---|---|
| `redis` | `=1.8` | **2.0.0-rc.6** (rc.1 on 2026-10-24, rc.6 on 2026-12-12); no date given for the final (point 1) | 1.0 in December 2025 | `RedisConnection` implements its `ConnectionLike` |
| `async-graphql` | `=7.2` | 8.0.0-rc.5, unchanged since 2026-04-21 (point 2) | 7.0 in January 2024; last stable release on 2026-01-20 | resolvers, derives, `Context` |
| `rmcp` | 3.12 | none on its roadmap | 1.0, 2.0 and 3.0 between March and July 2026, the last with the MCP `2026-07-28` rewrite | MCP tool and model types |
| `validator` | 0.21 | its next minor (a `0.x`) | 0.20 in January 2025, 0.21 in July 2026 | `#[validate(…)]` |
| `reqwest` | 0.13 | its next minor (a `0.x`) | 0.12 in 2024, 0.13 in December 2025 | the client an app builds; `ReqwestError` reads its `Response`, says its `StatusCode` and converts its `Error` |
| `reqwest-middleware` | 0.5 | its next minor (a `0.x`) | about once a year | `ReqwestMiddleware` and `ResilienceMiddleware` implement its `Middleware`; `ReqwestError` converts its error |
| `rustls`, `tokio-rustls` | 0.23, 0.26 | 0.24 in development builds, no release candidate | — | `nest-rs-testing` alone |
| `sea-orm` | `=2.0` | — (item 11 replaces sea-orm) | 1.0 in 2024, 2.0 in July 2026 | entities, `Repo`'s builder |
| `chrono` | 0.4 | none: declared unmaintained (RUSTSEC-2026-0543); item 11 moves to jiff (point 3) | 0.4.46 in December 2026 | the instants `nest_rs::seaorm::now` and an entity's timestamps hold |
| `syn` | 3.0 | none in sight | 2.0 in 2023, 3.0 in July 2026 | a decorator crate, through `nest-rs-codegen`'s root |
| `tokio`, `serde`, `http`, `tracing`, `schemars`, `uuid` | — | none in sight | stable for years | — |

**What waits for the next major**:

1. **`redis` 2.0**, once it is final: 7.0 shipped on 1.8, since no release candidate holds a release
   (`public-dependencies.md`, 2026-11-18). `nest-rs-redis` passed every topology's suite against rc.3. A NestRS command
   API in place of implementing redis's `ConnectionLike` would then turn redis majors into NestRS minors, at the price of
   the vocabulary an app writes today.
2. **`async-graphql` 8.** rc.5 cannot be taken: one failing nullable field answers `data: null` for the whole response,
   and it still requires the `lru` RUSTSEC-2026-0253 names, so the advisory's ignore stays either way
   (`.claude/upstream/async-graphql.md`). 7.2.1 crosses the twelve-month freshness bar on 2027-01-20 if nothing ships
   before.
3. **`chrono`'s successor, jiff**, comes with item 11: sea-orm and sqlx do not carry it, and `time` would change how REST
   spells an instant (`public-dependencies.md`, 2026-11-18).

**A major takes everything only a break can**: the dependency's move, what a minor deprecated, each listed under its
changelog's *Deprecated*, and every design compatibility held back, each with its upgrading entry. It ships when it is
ready (`semver.md`, 2026-11-18). The unreleased line (`changelog/unreleased.md`) holds the breaks taken so far.

**The next major waits for item 11 whole** (the owner, 2026-12-24): the change that removes SeaORM, then the ones that
bring ours to the level of Laravel's. Until then `main` gathers what is merged, and the published line gets its fixes as
patches.

What async-graphql 8 would require was measured against rc.5 on 2026-11-18. GraphQL Playground is gone upstream, so the
`playground` setting and its variable become GraphiQL's. Every `DataLoader` a `#[dataloader]` builds takes a `Spawn` and
a `Timer`. A field whose name has a digit before a letter is spelled anew (`get_2fa` becomes `get2fa`). And a `?` on a
foreign error compiles again in a resolver, so the refusal nestrs holds at compile time would have to hold at run time.

---

## 3. What both references ship that NestRS already does

### NestJS 12

Between 2026-08-21 and 2026-12-02, NestJS published nineteen new first-party packages and moved its core from 12.0 to
12.6. On 2026-12-22 most of them are `1.x`; `observe`, `store-kit` and `skills` are still `0.x`. These map to what NestRS
already ships:

| NestJS package | NestRS today |
|---|---|
| `@nestjs/observe` | `nest-rs-opentelemetry`: OTLP for logs, traces and metrics to any backend |
| `@nestjs/mcp` | `nest-rs-mcp`: Streamable HTTP, guards per tool, sessions bound to their principal. No stdio (see § 4) |
| `@nestjs/authorization` | `nest-rs-authz`: abilities, row-level filtering, per-field masking, on every edge |
| `@nestjs/outbox` | the queue's transactional push: a push inside a unit commits with it, and a relay files it (`transactional-outbox.md`) |
| `@nestjs/http-client` | the app's own `reqwest` client with `nest_rs::reqwest::ReqwestMiddleware` (trace context and client spans), `nest_rs::reqwest::ReqwestError` the error of a call made with it, and `nest_rs::resilience::ResilienceMiddleware` for its timeouts and retries |
| `@nestjs/resilience` | `nest-rs-resilience`, unreleased: `#[resilient]` on the method making the call, on every edge, for a timeout, retries, a circuit breaker, a bulkhead, a rate limit and a fallback, under a named policy per dependency (`docs/src/content/docs/resilience/index.mdx`) |
| `@nestjs/platform-node` (core 12.3) | the HTTP server of NestRS's own, on hyper (`.claude/decisions/http-server.md`) |
| `@nestjs/store-kit` | the framework's tables, named `nestrs_<pattern>`, with migrations the CLI registers by reserved name; item 11 gives every capability that keeps rows one store to write |
| `@nestjs/skills` | `nestrs new` writes an `AGENTS.md` and the `CLAUDE.md` importing it; nestrs.dev publishes `llms.txt` for each documented line, under that line's path; `nestrs docs` prints an agent the docs of the release its app builds, offline, and the `AGENTS.md` sends it there |
| core 12.2 to 12.6, a bound on every buffer and every wait | every wait the framework owns is bounded (`.claude/rules/container.md`): a WebSocket message is 64 KiB by default against their 1 MiB |

### Laravel Rust

Its docs held 67 pages in eleven categories at 0.1.5. These map to what NestRS already ships:

| Laravel Rust | NestRS today |
|---|---|
| Routing, handlers, middleware, requests, responses, validation | `nest-rs-http`: `#[controller]` and `#[routes]`, extractors, guards, pipes, interceptors, problem details |
| Service container, the context | modules and dependency injection, checked at boot; the ambient context of a unit |
| Database, models, relationships, migrations, seeding, pagination | `nest-rs-seaorm` today, on Postgres; items 11 and 12 |
| Redis | `nest-rs-redis`: Valkey standalone, Sentinel and Cluster, each over TLS |
| Queues | `nest-rs-queue`, at least once, with the transactional outbox |
| Task scheduling, events | `nest-rs-schedule`, `nest-rs-events` |
| WebSockets, broadcasting | `nest-rs-ws`: gateways, rooms and a push to the sockets of the process holding them; event streams over SSE |
| File storage | `nest-rs-storage` on `s3://` and `memory:///`; item 3 adds `file://` |
| HTTP client | the app's own `reqwest` with `ReqwestMiddleware` and `ResilienceMiddleware` |
| Rate limiting | `nest-rs-throttler`, with its Valkey binding |
| Authentication, hashing, social login | JWT with JWKS, Argon2id, an OAuth 2.0 server, OAuth clients and social sign-in with PKCE; item 8 for the flows |
| Encryption, key rotation | `nest-rs-encryption`: queued payloads, queued mails, a sign-in's cookie and an app's own values; item 19 for a column |
| Authorization | `nest-rs-authz`: abilities, row-level filtering and per-field masking on every edge |
| Logging, tracing | `tracing`, and OTLP for logs, traces and metrics |
| Testing | `nest-rs-testing`: `TestApp` on the real module, against real services |
| Docs per version, a version select | nestrs.dev: the latest release at the bare URL, `main` and every older major under their own path behind a banner, each built from its branch (`docs-line-per-branch.md`) |
| Docs that show each idea: a short text, then its example, on two menu levels | nestrs.dev: one page per capability, an example per idea, on two menu levels (`docs-an-example-per-idea.md`) |
| A benchmark of its own | `bench/`: a Laravel Rust provider serves every tier of the contract (`bench/contract/CONTRACT.md`); no figure is published |

What it ships and NestRS does not is § 5's: mail (item 4), notifications (16), a cache (17), a front end's first hour
(18), sessions, email verification and password reset (8), encrypted columns (19), durable workflows (10), MariaDB
(12). What NestRS ships and it does not: GraphQL, OpenAPI, MCP, metrics, the outbox and row-level filtering.

## 4. Not planned, and why

- **An outbound `HttpModule` / `@nestjs/http-client`**: it is a hard "no" in `AGENTS.md`. The app keeps its own `reqwest`.
- **`@nestjs/drizzle`**: NestRS supports one ORM: SeaORM today, its own once item 11 ships; Drizzle is one of that
  item's references.
- **`@nestjs/mau` (`nest deploy`) and the hosted `@nestjs/observe` dashboard**: they are SaaS. Operating an app is its
  backend's tooling.
- **MCP over stdio**: a server run as a subprocess of an AI client is a local tool, not a backend.
- **An `@OnOutboxMessage`-style delivery API**: a job runs through the queue's one consume loop (`transactional-outbox.md`).
- **`@WithoutOverlapping` on `#[cron]` / `#[every]`**: the run lease was built and removed (`schedule-run-lease.md`).
  Item 2's `with_lock` covers a body that must not overlap.
- **Proprietary mail HTTP APIs** (Resend, Postmark, SendGrid, SES) **and proprietary LLM APIs**: by the value "open source
  only: a backend's server is free software". Every one of those mail providers accepts SMTP, and LLMs are reached through
  the OpenAI-compatible protocol that free servers speak.
- **A proprietary database** (SQL Server, Oracle): by "open source only", NestRS never ships nor maintains one. Whoever
  needs it plugs it in through item 22's contract, and the community keeps it.
- **MongoDB's own server**: it has been under the SSPL since 2018, which the OSI does not accept as open source, and
  Percona's distribution keeps that license, so it stands with the proprietary ones above. Its open equivalents are
  welcome: a candidate of § 5.
- **MySQL**: open source too (GPLv2), and set aside by "fewer drivers, each complete" (the owner, 2026-12-24). It gives no
  row back from a write, bounds a `SELECT` alone and makes no UUID v7, so each guarantee would take a detour of its own to
  write, test and keep, beside MariaDB, which needs fewer. Whoever has it plugs it in through item 22's contract, or moves
  to MariaDB or Postgres.
- **SQLite**: an embedded engine with one writer at a time, which replicas on several hosts cannot share. The outbox they
  relay and every claim between them need a server every replica reaches.

**Set aside on 2026-12-03**, read in Laravel Rust or in NestJS 12 and each the owner's to overturn:

- **Inertia, server-rendered views and head metadata**: NestRS's contract with a front end is its API, one OpenAPI or
  GraphQL document and the typed client generated from it, the same for a browser, a phone and another service. Item 18
  answers a front end's first hour without binding a page to a handler.
- **SMS and chat providers as channels** (Telnyx, Twilio, Slack): proprietary, by "open source only". Item 16's channel
  is a trait an app implements in a file, and its webhook channel reaches any chat tool that gives a URL.
- **A string helper trait and odds-based execution**: the standard library and the ecosystem's crates hold them, and no
  NestRS concern is attached to either.
- **CQRS buses and sagas** (`@nestjs/cqrs`): events, the queue and item 10 cover them in one vocabulary.
- **A REPL and a hosted module graph**: operating an app is its backend's tooling.
- **Browser monitoring** (`@nestjs/observe-browser`): it feeds a hosted product. A browser's spans join an app's through
  `traceparent`, which the HTTP edge reads.

---

## 5. Proposed

The table lists the items in the order they were written down; *The order*, below it, is the order they are built in.
Effort is in engineering hours, review and gates included. It is a guess calibrated on the 7.0 foundation work.

| # | Item | Crate | Effort | Needs | Status |
|---|---|---|---|---|---|
| 2 | Distributed locks | `nest-rs-locks`, plus Valkey and SeaORM bindings | 25–40 h | — | Proposed |
| 3 | Storage, completed | `nest-rs-storage` | 10–20 h | — | Proposed |
| 4 | Mail | `nest-rs-mail` | 10–15 h | — | In progress |
| 5 | Idempotency keys | `nest-rs-idempotency`, plus Valkey and SeaORM bindings | 30–50 h | — | Proposed |
| 6 | Webhooks | `nest-rs-webhooks` | 40–60 h | item 5 helps | Proposed |
| 7 | Internationalization | `nest-rs-i18n` | 30–50 h | — | Proposed |
| 8 | Authentication flows | `nest-rs-authn`, plus new crates where a port is new | 70–110 h | item 4 | Proposed |
| 9 | Language models | `nest-rs-ai` | 50–80 h | — | Proposed |
| 10 | Durable workflows | `nest-rs-workflows` | 100–180 h | item 2 helps | Proposed |
| 11 | An ORM of our own | `nest-rs-orm`, `nest-rs-orm-macros`; `nest-rs-database` gains the connection and the engines | 250–400 h | — | Accepted |
| 12 | A second engine: MariaDB | `nest-rs-database` | — | item 11 | Accepted |
| 16 | Notifications | `nest-rs-notifications` | 40–70 h | item 4; item 11 for its in-app channel | Proposed |
| 17 | Cache | `nest-rs-cache`, plus a Valkey binding | 30–50 h | — | Proposed |
| 18 | Front ends in the workspace | `nest-rs-static-files`, `nest-rs-cli` | 30–50 h | — | Proposed |
| 19 | Encrypted columns | `nest-rs-encryption`, `nest-rs-orm` | 10–20 h | item 11 | Proposed |
| 20 | Speed, tier by tier | `bench/`, and the crates it points at | — | item 11 | Accepted |
| 21 | Less to write, simpler to look at | the crates that own each decorator | — | item 11 for a part | Accepted |
| 22 | A database of the developer's own | `nest-rs-database`, `nest-rs-testing` | — | item 12 | Accepted |

Items 16 and 18 were asked for by the owner on 2026-12-03, and stay `Proposed` until the questions their sections list are
answered.

### The order

The items are numbered as they were written down, and built in this order:

1. **Mail** (4), which keeps no row, and beside it **less to write** (21), but for the part the ORM settles.
2. **The ORM** (11), designed and approved, then **speed, tier by tier** (20), then
   **MariaDB** (12), then **a database of the developer's own** (22). The owner moved the ORM up on
   2026-12-22: every item that keeps rows waits for it.
3. **What keeps no row either**: notifications but for its in-app channel (16), cache (17), front ends (18).
4. **What keeps rows**, each writing its store once, on item 11: encrypted columns (19), locks (2), idempotency keys (5),
   webhooks (6), authentication flows (8), the in-app notification channel (16), workflows (10).
5. **Storage completed (3), internationalization (7) and language models (9)** keep no row and wait for nothing: each is
   taken when an app asks for it.

`nest-rs-orm` and `nest-rs-orm-macros` are the owner's names (2026-12-02).

Every crate name follows `.claude/rules/naming.md`. The shared word is the market's, read off the NestJS package where
one exists and off the word both references share otherwise (`notifications`, `cache`), as `storage-port-by-url.md` did
for `nest-rs-storage`. A new crate's name is the owner's to confirm.

Ours are held to semver from their first release: each design is settled before it ships, not iterated in public.

### 2. Distributed locks — `nest-rs-locks`

- **NestJS**: `@nestjs/locks` 0.0.6 ([docs](https://docs.nestjs.com/reliability/locks)). It offers leases renewed every
  `ttl/3`, fencing tokens, a signal when a lock is lost, `withLock`, leader election, and Postgres and Redis stores checked
  by a contract suite.
- **Laravel Rust**: locks inside its cache (`SET NX PX`, an owner-checked release), with no fencing token.
- **Today**:
  - `replicas = "one"` on `#[cron]` and `#[every]` claims each occurrence on one replica, in Redis or in the app's
    Postgres (`SeaOrmScheduleModule`); that matches `@OnOneInstance`;
  - there is no general lock, no fencing token and no leader election.
- **What it serves**:
  - code that must run on one instance at a time: a nightly export, a reconciliation, a migration step;
  - a job body that must not overlap the previous run: `with_lock` inside it;
  - continuous work with exactly one leader: a stream consumer, a cache warmer;
  - fencing tokens that let the database refuse a write from a holder that paused and lost its lease.
- **Builds on**: the port-and-bindings shape. `RedisLocksModule` covers the three Valkey shapes with TLS (Lua, hash tags in
  cluster). `SeaOrmLocksModule` uses the `nestrs_locks` table and a fencing sequence. A contract kit in `nest-rs-testing`.
- **Constraints**: `schedule-run-lease.md` stands: `#[cron]` and `#[every]` gain no overlap lease.

### 3. Storage, completed — `nest-rs-storage`

- **NestJS**: `@nestjs/storage` 0.0.5 ([docs](https://docs.nestjs.com/application/file-storage)). It offers local,
  S3-compatible and in-memory disks, named disks, local signed URLs with key rotation, safe uploads (type detected from the
  bytes, size cap without partial files, generated keys), and serving with `Range` and `ETag`.
- **Laravel Rust**: `local`, `public` and `s3` disks, temporary URLs, and a local disk whose every path is confined to
  its root.
- **Today**: `s3://` and `memory:///`, presigned `GET` and `PUT` (with the content type bound), `head`, streams, listing,
  resumable transfers, the boot proof and health, and signing as the workload's AWS role through the default chain where
  `<PREFIX>_STORAGE__CREDENTIALS=chain`.
- **What it serves**:
  - a single-server deployment, or development without an S3 server: `file://`, with HMAC-signed URLs the app serves;
  - several buckets in one app: named stores, `Storage<I>`;
  - an upload a client cannot disguise or use to overwrite another file: detection from the bytes (`415`), a size cap
    (`413`), keys generated by the server;
  - downloads that resume and cache: `Range`, `ETag`, `If-None-Match`, reusing `nest-rs-static-files`'s ranges.
- **Constraints**: it reopens two refusals of `storage-port-by-url.md` (`file://`, named stores), each a dated entry
  there. Binding `content-length` on an S3 presign stays limited by object_store.

### 4. Mail — `nest-rs-mail`

- **NestJS**: `@nestjs/mail` 1.0.1 ([docs](https://docs.nestjs.com/application/mail)). It offers typed mail classes,
  templates escaped by default with a derived text part and locale variants, SMTP (TLS, AUTH, pool, DKIM), a file
  transport for development, an in-memory transport with assertions for tests, and sending after the commit through the
  outbox.
- **Laravel Rust**: a mail declared by a derive with its subject and view, Resend and SES transports and no SMTP, mail
  components, a preview in development, and a queued send held in memory until its transaction commits.
- **Today**: a mail is a struct under `#[mail]`, its subject and text checked against its fields; `nest-rs-mail` is the
  port and its SMTP transport, over verified TLS; a mail pushed on `MailQueue` commits with its unit and waits
  encrypted, so a reset link is pushed like any other, and `Mailer::send` sends one at once; `.mail_capture()` reads
  both in a test. Mails are signed with DKIM; the server is signed in to with a password or an OAuth token; an app names
  several mailers, each with its server and its queue, and one takes over from another; a staging deployment sends to
  one address; `Mailer::check` asks the server; two events say how a mail ended. A mail carries files, made by the app
  or read from its storage, an invitation, a one-click unsubscribe link, its thread and any other header.
  It is written in HTML, in a template compiled with the app, with its layout, its styles and its plain text, and a test
  follows its links.
- **What remains**, all of it before the item leaves this file: a mail in its reader's language; images sent with the
  mail; a folder of pages to look at in development, and `nestrs g mail`.
- **What it serves**:
  - transactional mail (welcome, receipt, password reset) that **never leaves for a rolled-back transaction and survives
    a crash after the commit**: sent from a unit, it rides the queue's outbox;
  - templates checked at compile time, safe from injected markup;
  - tests that assert on what was sent without an SMTP server.
- **Constraints**:
  - SMTP alone (see § 4), on `lettre`, with verified TLS; a plaintext opening is a visible line;
  - credentials and the DKIM key are `Secret`s;
  - delivery is at least once, so a duplicate is possible and the docs say so;
  - no address appears in a log line or an error;
  - tests run against an in-process SMTP double over TLS, with no new CI service.
- **Taken from the references**: a failure that says whether it is permanent, and a mail that reaches nobody when one
  recipient is refused, so a retry never sends twice (NestJS); the subject on the declaration and the preview (Laravel
  Rust).
- **History**: a mail module was declined on 2026-10-08, when NestJS had none. The owner reopened it on 2026-11-17 and
  said yes on 2026-12-03, and confirmed the crate's name on 2026-12-22.

### 5. Idempotency keys — `nest-rs-idempotency`

- **NestJS**: `@nestjs/idempotency` 0.0.4 ([docs](https://docs.nestjs.com/reliability/idempotency)), after the IETF draft
  `draft-ietf-httpapi-idempotency-key-header`. It offers a fingerprint of the request, `409` while in flight, the stored
  response replayed, `422` when a key is reused with another body, a scope per user, encrypted records, and Postgres and
  Redis stores.
- **Laravel Rust**: none.
- **Today**: a queue job is idempotent by `Attempt::job_id`, by contract. An HTTP route or a GraphQL mutation has nothing:
  a client retrying a `POST` after a timeout runs it twice.
- **What it serves**: payments, orders, anything a mobile client retries on a bad network. One `#[idempotent]` on the
  route makes a retry return the first answer instead of charging twice.
- **Builds on**: the core pipeline (HTTP and GraphQL), and the store bindings as in item 2.
- **Constraints**: replaying a response means storing it, and `AGENTS.md` refuses a payload value in a stored record. The
  proposal is to store it encrypted, always, by `nest-rs-encryption`. It needs the owner's yes, because it reads against a
  hard "no". Without it, the item ships deduplication without replay.

### 6. Webhooks — `nest-rs-webhooks`

- **NestJS**: `@nestjs/webhooks` 0.0.4 ([docs](https://docs.nestjs.com/http/webhooks)), signing per
  [Standard Webhooks](https://www.standardwebhooks.com/).
  - Outgoing: dispatch through the outbox, endpoints per tenant, retries over about two days, endpoints disabled after
    failing, a delivery log, rotating secrets, SSRF protection.
  - Incoming: signatures verified on the raw body (Standard Webhooks, Stripe-style, GitHub), deduplication.
- **Laravel Rust**: none of its own; Slack's signed interactions alone.
- **Today**: `RawBody`, and a guard that can read it. No signing, no delivery and no endpoint registry.
- **What it serves**:
  - a SaaS notifying its customers' systems, signed and retried, sent only once the change has committed;
  - receiving Stripe or GitHub events with the signature checked in a guard, where `AGENTS.md` puts every authentication
    decision.
- **Constraints**:
  - delivery rides the queue;
  - SSRF follows OWASP: https only, and the resolved address is checked, then pinned for the connection;
  - secrets are encrypted at rest, by `nest-rs-encryption`;
  - the delivery log keeps status and timing, never a response excerpt;
  - tests run against an in-process HTTPS receiver double.

### 7. Internationalization — `nest-rs-i18n`

- **NestJS**: `@nestjs/i18n` 0.0.3 ([docs](https://docs.nestjs.com/application/i18n)). It offers the locale resolved per
  request (`Accept-Language`, query, header, cookie, with fallbacks), catalogs with CLDR plurals, translated errors and
  validation messages, formatting, and a locale on GraphQL, WS and messages.
- **Laravel Rust**: none.
- **Today**: `Vary: Accept-Language` and the ambient context. Every problem and validation message is in English.
- **What it serves**: an API answering each client in its language, its errors included, on every edge.
- **Constraints**:
  - negotiation follows RFC 9110 § 12.5.4 and RFC 4647;
  - catalogs are checked at compile time: a missing key or placeholder fails the build;
  - plural rules and formatting come from ICU4X;
  - the message syntax is Unicode MessageFormat 2 if a maintained Rust implementation exists. `fluent-bundle` (last
    release May 2025) is past the freshness bar.

### 8. Authentication flows — `nest-rs-authn` and new crates where a port is new

- **NestJS**: `@nestjs/authentication` 0.1.6 ([docs](https://docs.nestjs.com/security/authentication)). It offers
  password sign-in with server-side sessions in a cookie, email verification, password reset, magic links, rotating
  refresh tokens, TOTP and recovery codes, API keys, and lockout.
- **Laravel Rust**: a session guard with remember-me, email verification, password reset and social sign-in; bcrypt
  alone; no API tokens, no second factor; a request forgery check on `Sec-Fetch-Site`, then a token.
- **Today**:
  - JWT verification (HMAC, RSA, ECDSA, EdDSA) with JWKS, Argon2id at OWASP's parameters, an OAuth 2.0 authorization
    server (token endpoint), and OAuth client and social sign-in with PKCE;
  - an app still writes its own sign-in, session, reset and 2FA flows.
- **What it serves**: an app owning its users, with no external identity provider, and sign-in that is secure by default.
  Each sub-item is a yes of its own:
  - sessions in a `__Host-` cookie, with the CSRF defence `csrf-by-bearer.md` already chose for that day (Fetch Metadata);
  - password sign-in and lockout;
  - email verification, reset and magic links (on item 4);
  - TOTP (RFC 6238) and recovery codes;
  - API keys;
  - rotating refresh tokens.
- **Constraints**:
  - every credential check is a strategy or a guard;
  - tokens are stored hashed, and second-factor secrets encrypted, by `nest-rs-encryption`;
  - OWASP ASVS and its Authentication, Session Management and Forgot Password cheat sheets apply;
  - the user table stays the app's.
- **History**: an identity server was declined on 2026-10-08 as "not NestJS-native". `@nestjs/authentication` is now
  first-party.

### 9. Language models — `nest-rs-ai`

- **NestJS**: `@nestjs/ai` 0.0.2 ([docs](https://docs.nestjs.com/ai/overview)). It offers named models, text and output
  validated against a schema, tools that run through guards as the signed-in user (the same method also served over MCP),
  streaming, embeddings, timeouts, retries, fallback models, and cost and budgets.
- **Laravel Rust**: none.
- **Today**: `nest-rs-mcp` exposes provider methods as MCP tools behind guards. Calling a model is left to the app.
- **What it serves**:
  - an assistant in the product whose tools are the app's own methods, authorized exactly as the app's routes;
  - one declaration serving both MCP clients and in-app agents;
  - spend bounded per call.
- **Constraints**:
  - the OpenAI-compatible protocol (see § 4); tests run against an in-process server double;
  - spans follow OpenTelemetry's GenAI conventions, which are still experimental, so their names are documented as such
    before they become API;
  - no prompt or completion content in telemetry;
  - durable agent runs wait for item 10.

### 10. Durable workflows — `nest-rs-workflows`

- **NestJS**: `@nestjs/workflows` 0.0.5 ([docs](https://docs.nestjs.com/reliability/workflows)). It offers a journal in
  the app's own database, steps run once and replayed from the journal, durable sleeps and signals, child workflows,
  compensation, versions running side by side, and a start that joins the app's transaction.
- **Laravel Rust**: workflows replayed from recorded steps, each advance a queue job, leases with fencing tokens, a
  lost lease cancelling its step, and an await outside the run's own operations failing the run.
- **Today**: the queue (at least once, with the outbox) and schedules. A multi-day process (an order, an onboarding) is
  hand-written as jobs that pass their state along.
- **What it serves**: processes that wait for days, survive deploys and compensate on failure, written as one async
  function, with no workflow server to run.
- **Constraints**:
  - resumption rides the existing `queue` edge, since the edge vocabulary is closed;
  - determinism comes through the context (`now`, `random`, `uuid`);
  - each guarantee is proved by killing the worker between steps.
- **The largest item, and the most speculative**: it is built in parts that each ship green.

### 11. An ORM of our own — `nest-rs-orm`

- **References**, each read for what it does best and what it costs, before the design takes or refuses it:
  - SeaORM 2.0, which NestRS runs on today: its entities, relations and loaders, `ActiveModel`, sea-query's dialects, its
    migrations, and the surface NestRS had to fence (`repo-hands-out-no-connection.md`);
  - Laravel Rust's ORM (`laravel-rust-database` 0.1, MIT, on SQLx, in beta since 2026-12-01): a `#[model]` whose columns
    are typed constants the compiler checks, conditions combined with `&`, `|` and `!` into parenthesized, parameterized
    SQL, relations loaded eagerly with `with` and never lazily, input structs that fill a model, migrations compiled into
    the binary; and what it leaves open, migrations without a lock and raw SQL through `db::query!`;
  - Drizzle, what users of NestJS 12's `@nestjs/drizzle` write: a schema in code, a builder shaped like SQL, relational
    queries, migrations generated from the schema's difference, and dialects kept apart from drivers;
  - Diesel, Rust's query builder checked by types: what its guarantees give, and what they cost in compile time.
- **Today**:
  - `nest-rs-seaorm` and its macros put about 19k lines of ours on SeaORM (`Repo`, the row-level filter, masking, the
    outbox, typed errors, bounded waits), behind `nest-rs-database`, the ORM-agnostic port whose extension contract
    already admits another implementation; about 720 tests pin them;
  - an app writes SeaORM's vocabulary beside ours: `DeriveEntityModel`, `ActiveModel`, `DeriveActiveEnum`, `DeriveIden`,
    then `#[expose]`;
  - `crates/nest-rs-authz/src/contained.rs` checks at run time that a predicate stays inside its parentheses;
  - SeaORM builds every statement per request.
- **What it serves**:
  - an entity written in one grammar, ours: `#[entity]`, the role's word, beside `#[expose]`;
  - security held by types: no raw statement left to fence, and a predicate that cannot leave its parentheses;
  - a statement whose shape is static, built at compile time, so a request pays nothing to build it;
  - a new engine added in one place, whose every obligation the compiler lists, so none can skip a guarantee (item 12
    is the first);
  - majors on NestRS's own clock, since sea-orm is a public dependency (§ 2), and jiff no longer waiting on it (§ 2,
    point 3).
- **Builds on**: sqlx, already in the tree and the market's driver, its backend picked by the URL's scheme as
  `nest-rs-storage` does (`architecture.md`). `nest-rs-orm` holds entities, queries, relations, `Repo` and migrations,
  and `nest-rs-orm-macros` its decorators. `nest-rs-database`, the port, gains the connection and the engines, so its
  variable is read off its stem, `<PREFIX>_DATABASE__URL`, in place of today's `<PREFIX>_SEAORM__URL`.
- **Settled on 2026-12-22**, on a design whose grammar was compiled and run against Postgres. The pool, the entities
  with every column type, the conditions, the reads, the writes of one row and the boot's comparison of the entities
  with their tables are built, and no app reaches them yet (`the-orm-types-its-entities.md`,
  `the-orm-types-its-writes.md`, `the-boot-holds-entities-to-the-schema.md`):
  - an entity is one struct under the name the app writes, `Post`; what goes out is `ExposedPost`, so a stored row never
    reaches an edge, and `#[expose]` stays on each field;
  - a column is `Post::title`, in the field's own case;
  - `.with(Post::author)` loads a relation in one statement, under the related entity's own row filter, and
    `#[expose(embed)]` puts it in the answer; a relation nobody loaded is a compile error, never a panic;
  - a policy says its tenant once, and every rule inherits it: `ab.tenant(org).can(Read, Post)`;
  - a migration is one `.sql` file compiled into the binary, its `up` then its `-- down`; one with no way back says why
    in its place, `-- cannot be undone: <why>`;
  - the ORM ships whole, at the level of Laravel's: migrations drafted from the entities, seeders and factories come
    with it, and `migrate` runs in a container of its own, its exit code and its answer to a signal telling the truth;
  - an instant is a type of ours over jiff, spelled on the wire as today;
  - a job, a tick and a hook read across tenants through `unscoped` alone, never by naming nothing;
  - a unit keeps its one transaction, committed on success and rolled back whole on a failure;
  - no other ORM can be plugged in once ours replaces SeaORM (the owner, 2026-12-24): `nest-rs-database`'s extension
    contract leaves the public API in that same change, with the page and the rules that describe it.
- **Constraints**:
  - a major: `nest-rs-seaorm` and sea-orm leave whole in one change, with no alias, an upgrading entry that rewrites an
    entity and a migration, and the demo, `nestrs g` and the docs' `Data` pages moved in the same change;
  - a rewrite that keeps the work: every guarantee of today keeps its test, carried over first, and the rewrite is done
    when they pass;
  - `Repo` stays the one door to the database (`AGENTS.md`), and no way to read or write a row is public before the row
    filter is around it, each path held by a test under two tenants;
  - migrations take a lock, so two instances never apply the same one;
  - Postgres alone first.
- **History**: the owner said yes on 2026-12-02, and named the crates the same day. They approved the design on
  2026-12-22, and on 2026-12-23 asked for migrations that go down and for the whole of it in one go. The build has
  run since that day, beside what remains of item 4.

### 12. A second engine: MariaDB — `nest-rs-database`

- **Today**: Postgres alone. The build compiles `sqlx-postgres` only, and each guarantee reads Postgres: SQLSTATE `40001`,
  `40P01` and `57014` (`crates/nest-rs-seaorm/src/error.rs`), `statement_timeout`, `INSERT … ON CONFLICT … RETURNING` in
  `Repo`, the outbox's `FOR UPDATE SKIP LOCKED`, a unique key read from `pg_class`, and the predicate check run on
  Postgres's writer.
- **Laravel Rust**: Postgres, MySQL, MariaDB and SQLite on sqlx, MariaDB a dialect of its own on MySQL's driver.
- **What it serves**: the apps whose data is on MariaDB, and those that can move there from MySQL.
- **Builds on**: item 11's engine seam, in `nest-rs-database`; `mariadb://` picks the engine, on sqlx's MySQL driver.
- **Constraints**:
  - supported whole (`AGENTS.md`): standalone, replicated and in Galera, each over verified TLS; one server in CI, and
    every other shape a dev container environment of its own (`one-server-per-backend.md`);
  - MySQL's server is refused at boot, by a sentence naming it: what is proved on MariaDB says nothing of it;
  - each guarantee gets its twin and its test: the error the server raises for a statement past its bound
    (`max_statement_time`) or a lock wait, `SKIP LOCKED`, the unique key read from `information_schema`, and the
    predicate check on its quoting (backticks, backslash escapes);
  - a write gives its row back by `RETURNING` where the version taken has it, and by a read in its transaction where it
    does not;
  - a key is a UUID v7 minted by the ORM before the row is sent, as on Postgres;
  - DDL commits implicitly, so a migration that fails halfway stays half applied: the migration runner and the docs say
    so;
  - the benchmark's two database tiers then read MariaDB too, on every provider (`bench/contract/CONTRACT.md`).
- **History**: the owner said yes on 2026-12-02 to MySQL and MariaDB, and kept MariaDB alone on 2026-12-24 (§ 4).

### 16. Notifications — `nest-rs-notifications`

- **NestJS**: none. Its guide for Laravel developers says an app's own service picks the channel.
- **Laravel Rust**: a notification declared once with a method per channel, a recipient whose channels are checked at
  compile time, one queued delivery per recipient and channel; mail, SMS through one provider and Slack; no in-app
  channel.
- **Today**: the demo hand-writes it: an entity, a command, a processor, a gateway
  (`demo/crates/features/src/notifications/`).
- **What it serves**: telling a person that something happened, where they are, from one declaration, and never for a
  transaction that rolled back.
- **Builds on**: mail (item 4), the queue's transactional push, `WsServer`'s push and event streams.
- **Constraints**:
  - channels read off standards: mail, rows read in the app and pushed live, Web Push (RFC 8030, 8291, 8292), a signed
    webhook; any other is a trait an app implements (§ 4);
  - the in-app channel keeps rows, so it ships after item 11;
  - a stored destination URL is checked as item 6 checks a webhook's;
  - no content in a log line, a span or an error.
- **Open**: the crate's name; whether Web Push, whose push service is the browser maker's, is admitted by "open source
  only".
- **History**: the owner named notifications on 2026-12-03.

### 17. Cache — `nest-rs-cache`

- **NestJS**: `@nestjs/cache-manager`: `get`, `set`, `del` and an interceptor caching a response.
- **Laravel Rust**: memory, database, Redis and failover stores; `remember`, a stale-while-revalidate read and a
  per-request memo.
- **Today**: none. An exposed row already refuses to be served to another caller (`.claude/rules/data-layer.md`, *The
  row carries who judged it*), so a cache is built with that rule.
- **What it serves**: a computed value kept for a time, computed once however many requests miss it, and never read
  across tenants.
- **Builds on**: the port-and-binding shape of the throttler; `RedisCacheModule` on the three Valkey shapes.
- **Constraints**:
  - a key carries its caller's scope unless the value is declared shared, in one visible word;
  - the memory store is bounded;
  - a cache that does not answer is a miss, logged, never a wait;
  - no lock inside it (item 2), no table, and no response cache beside RFC 9111's, which the HTTP edge serves.
- **Open**: the capability and its crate's name are new, and the owner's.

### 18. Front ends in the workspace — `nest-rs-static-files`, `nest-rs-cli`

- **NestJS**: `@nestjs/serve-static`.
- **Laravel Rust**: Inertia with React set up by its installer, a development command running the server and Vite,
  views, and server-side rendering through a Node process.
- **Today**: `StaticFilesModule` serves a built front end from a directory or embedded in the binary, and the OpenAPI
  document generates typed TypeScript clients.
- **What it serves**: any front end — React, Vue, Svelte, or another — developed and shipped with the API, on one
  origin, behind one command.
- **Constraints**:
  - no front-end framework is named in the code: in development the module forwards what no route claims to the front
    end's own dev server, and that source is refused outside development;
  - the scaffold writes the wiring and reserves the folder; the front end's own tool scaffolds it;
  - signing in from a browser app is item 8's.
- **Open**: setting Inertia and views aside (§ 4); the reserved folder's name.
- **History**: the owner asked for it on 2026-12-03.

### 19. Encrypted columns — `nest-rs-encryption`, `nest-rs-orm`

- **NestJS**: each package encrypts its own records.
- **Laravel Rust**: one application key for encryption, signing and every derived secret, rotation through previous
  keys, and an `Encrypted<T>` column.
- **Today**: `nest-rs-encryption` holds the keys and their rotation, and its `Encrypter` encrypts and hashes an app's
  values, a queue's payloads and every queued mail (`one-ring-encrypts-what-is-stored.md`). An app stores the text in a
  column itself, and calls `encrypt` and `decrypt` in its service.
- **What it serves**: a phone number or a second factor's seed encrypted by the entity's declaration, bound to its table,
  its column and its row, with no call to forget.
- **Constraints**:
  - an encrypted column cannot be serialized, logged or filtered on; a lookup goes through a keyed hash beside it.

### 20. Speed, tier by tier — `bench/`

- **References**: NestJS and Laravel Rust, each a provider of the benchmark.
- **Today**: three providers serve one contract (`bench/contract/CONTRACT.md`), and nothing says where a request's time
  goes in NestRS, tier by tier.
- **What it serves**: the third value of `AGENTS.md`, performance, held by a measurement on each tier.
- **Builds on**: item 11, which rewrites what a database tier spends.
- **Constraints**:
  - a gain is judged by the same provider built from two commits, in one session (`bench/RUNBOOK.md`, *Two commits, one
    session*);
  - no guarantee is dropped for a figure: the row filter, the access line, verified TLS and every bound stay;
  - the benchmark runs on a developer's machine, never in CI, and only the owner publishes a figure.
- **Open**: its size, known once the tiers are measured with the ORM in.
- **History**: the owner asked for it on 2026-12-22, to start once item 11 is in.

### 21. Less to write, simpler to look at

- **References**: Laravel Rust, which writes `.with(…)` for a relation, and NestJS, whose decorators say what the framework
  does. The benchmark holds the same small app written with each.
- **What it serves**: the fourth value of `AGENTS.md`, elegance. A developer who has never seen NestRS reads the code
  once and says what it does, and writes only what they decide.
- **To build, before item 11**:
  - guards written the same way on every edge, and the modules every app copies kept by the framework;
  - `#[throttle]` in place of `#[meta(Throttle::…)]`, `replicas = one` without quotes, a one-call `main`;
  - an error nobody described answered opaquely through `?` alone, and a log line that names no target;
  - an interceptor or an exception filter bound on an edge it does not serve refused at compile time.
- **To build with item 11**: an entity under the name the app writes, a relation loaded by one call, an authorized row
  and its answer each said once, a tenant said once in a policy, one spelling for an action.
- **Constraints**: exposure stays explicit, rows stay filtered, an authorization stays declared in sight, and no compile
  error that protects a developer today is lost. A decorator stays the way an app declares, and `#[inject]` stays
  (`.claude/decisions/a-dependency-is-declared-by-inject.md`).
- **History**: the owner asked for it on 2026-12-22, and agreed to `#[capability]` by name.

### 22. A database of the developer's own — `nest-rs-database`, `nest-rs-testing`

- **The rule** (the owner, 2026-12-24): what is a service on the market can be plugged in, as a queue backend or a mail
  transport is today, and what is a Rust library is ours alone. So a developer brings their database, relational or not,
  and never another ORM. NestRS ships and maintains open-source databases only; any other is its community's.
- **Today**: none. The engine seam is private to `nest-rs-database`, and that crate's public contract plugs in an ORM,
  which item 11 removes.
- **What it serves**: an app whose database is imposed on it, a company's SQL Server for one, keeps the whole framework.
- **A relational one** goes under our ORM: its engine alone is written, the URL's scheme picks it, and `Repo`, the row
  filter, the transactions and the migrations stay as they are.
- **Any other** is a module of its own, beside the ORM: relations, transactions and `condition!` are SQL, and one ORM over
  both worlds would offer only what they share.
- **Builds on**: item 12. Two engines show what a contract holds in common, where Postgres alone would publish its own
  shape. MySQL is the first a community is likely to write.
- **Constraints**:
  - no obligation has a default, so the compiler lists what an engine leaves out;
  - a contract kit in `nest-rs-testing` runs the guarantees against it: the row filter, every wait bounded, TLS verified,
    the migration lock;
  - the contract names no type of sqlx;
  - it is an addition, so it needs no major.
- **Open**: how a grant reaches a database that is not relational. A condition is a tree, which its module could write as
  a filter of its own, and one holding SQL would have to be refused, never skipped. Until it is proved, the page says
  first that the row filter stops at the ORM.

### Candidates

Read in one of the two references on 2026-12-03, or named by the owner since, written down and not sized. None is
proposed yet.

- **A command an app defines and runs by hand**: both have it (`#[command]`, a Commander recipe). In NestRS it is either
  a new edge or a queue command run in place; `Command` already names a queue payload, which is the first fact to settle.
- **An open-source document database, kept by NestRS**: DocumentDB (Linux Foundation, MIT), an extension of Postgres
  compatible with MongoDB, last released on 2026-12-21. FerretDB (Apache 2.0) was last released on
  2025-11-10, past the freshness bar on 2026-12-24. Item 22 opens the way to either.
- **Feature flags** (Laravel Rust): typed flags stored per scope.
- **Search** (Laravel Rust): a searchable entity on the database's full-text index, or on Meilisearch or Typesense.
- **Read replicas with sticky reads** (Laravel Rust): item 11's engine seam leaves room for them.
- **A `degraded` health state** (NestJS's terminus 12.2): a dependency an app survives without.
- **A `nestrs upgrade` codemod** (NestJS's `nest upgrade`): a break is never held back, so a major could rewrite what it
  moved.
- **A test planting marker values and asserting no telemetry exports one** (Laravel Rust): the hard "no" on payload
  values, held by behaviour.
- **NestJS 12.2 to 12.6's bounds, read one by one** against the SSE, multipart and WebSocket limits NestRS holds.

---

## 6. How an item becomes a release

1. The owner says yes to it by name, and this file says `Accepted`. Both references are read again as they stand that
   day: a capability neither had at the last review may exist.
2. Whoever builds it, the owner included, is assigned its GitHub issue before writing any code, and this file says
   `In progress` with the branch. An assigned item is taken, so two people never build the same one in parallel
   (`CONTRIBUTING.md`, *Before you start*).
3. It is built on its own branch, through `.claude/rules/manifests-ci.md`'s *Shipping a capability* checklist: umbrella
   feature, docs page with `## Install`, expansion and composition witnesses, and both test suites over TLS.
4. It ships in the next release, with its line in `changelog/unreleased.md` until that release is cut. The change that
   finishes it, in its documentation commit, removes its row and its section from § 5, takes its number out of *The
   order* and of any other item's `Needs`, and leaves one line in § 3; the comparison pages gain its mapping. A number
   is never given to another item.
5. A refusal met along the way, or a limit, goes into `.claude/decisions/`. What it leaves to build stays here, as an
   item or a candidate of its own.
