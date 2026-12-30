<p align="center">
  <img src="assets/wordmark.svg" alt="NestRS" width="220">
</p>

<p align="center">
  <strong>The Rust framework for modular, scalable backends.</strong><br>
  You write the business logic; the framework carries the rest — modules, decorators and dependency injection over a native core.<br>
  <sub>~17× less memory · ~20× faster cold starts · ×2 the throughput of NestJS 12 on node:http, its fastest adapter, on a guarded route, core for core — byte-identical contract, <a href="bench/">harness in the repo</a>.</sub>
</p>

<p align="center">
  <strong>7.0 is the foundation the next versions build on</strong>: one way to declare each concern, one contract on every edge, a boot that refuses what would fail later — and no minor or patch breaks what you build on it. <a href="https://nestrs.dev/whats-new/">What's new in 7.0 →</a>
</p>

<p align="center">
  <a href="https://crates.io/crates/nest-rs"><img src="https://img.shields.io/crates/v/nest-rs?logo=rust&color=CE412B" alt="crates.io"></a>
  <a href="https://docs.rs/nest-rs"><img src="https://img.shields.io/docsrs/nest-rs?logo=docsdotrs&logoColor=white" alt="docs.rs"></a>
  <a href="https://github.com/YV17labs/NestRS/stargazers"><img src="https://img.shields.io/github/stars/YV17labs/NestRS?style=flat&logo=github&color=555" alt="GitHub stars"></a>
  <img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT License">
  <img src="https://img.shields.io/badge/PRs-welcome-brightgreen" alt="PRs welcome">
</p>

## What it is

You write business logic; the framework carries the rest — authn, authz,
row-level tenant filtering, per-field masking, transactions, discovery, and
lifecycle. Those concerns are transparent to your code and verified at boot,
not left to review discipline.

A full authenticated, tenant-scoped, transactional, field-masked CRUD resource
is an empty `impl` block:

```rust
#[controller(path = "/orgs")]
#[use_guards(AuthnGuard, AuthzGuard)]
pub struct OrgsController {
    #[inject]
    svc: Arc<OrgsService>,
}

#[crud(service = OrgsService)]
impl OrgsController {}
```

The differentiator is **structural multi-tenant isolation you cannot forget**:
row-level filtering, response masking, and transactions become non-optional the
moment the security modules are imported. A feature opts *out* by not importing
them. In NestJS, Spring, Rails, axum, or Loco, tenant filtering is discipline —
a scope you remember, a middleware you apply, a review comment. In NestRS it is
structural: the data layer applies it from the caller's ability, and an
operation with no declared access posture is refused — at compile time on
GraphQL, at boot on HTTP. MCP gets the same guarantee across the *whole*
protocol, not `tools/call` alone: scope, ability and transaction reach
`prompts/get`, `resources/read`, completion and the `tasks/*` trio, so a
`Repo`-backed prompt is row-filtered exactly like a controller.

**The architecture is a modular monolith, deployed per workload** — the goal
Google's Service Weaver set: the development velocity of a monolith, with the
scalability of microservices. Your domain lives once, in a shared crate, cut
into modules whose boundaries are checked at boot; each binary — the API, the
worker, the WebSocket server — is a thin composition root importing only the
edges it serves, and one binary importing them all is a plain monolith. The
binaries share the code and the database, hand work over through the queue,
and each scales on its own signal, with no generated RPC between them.
[The architecture, drawn →](https://nestrs.dev/why/#a-modular-monolith-deployed-per-workload)

The numbers behind the tagline, measured 2026-11-11 on NestRS 7.0 against the
same service in **NestJS 12.4 on `node:http`** — its `NodeAdapter`, which NestJS
recommends and measures ahead of Express and Fastify, so the slower adapters are
not raced — idiomatic on both sides, byte-identical HTTP contract,
conformance-gated, each server pinned to one core:

| One core each | NestRS 7.0 | NestJS 12.4 · node:http | |
|---|---|---|---|
| Hello world, JSON through DI | ~201k req/s · p99 0.43 ms | ~154k req/s · p99 0.81 ms | ×1.3 |
| Guarded route (guard + interceptor) | ~183k req/s · p99 0.46 ms | ~93k req/s · p99 1.32 ms | ×2.0 |
| JSON request body | ~196k req/s · p99 0.46 ms | ~94k req/s · p99 1.31 ms | ×2.1 |
| Streamed body | ~173k req/s · p99 0.53 ms | ~44k req/s · p99 6.75 ms | ×4.0 |
| Memory idle | 6 MB | 103 MB | ×17 |
| Cold start → first 200 | ~10 ms | ~220 ms | ×22 |

On a bare hello world the gap is a third; as soon as the framework does a
framework's work — a guard, an interceptor, a request body, a stream — it is ×2
to ×4, with a tail two to thirteen times shorter. Given four cores, one NestRS
process takes them all (×1.8 to ×3.5), where Node runs one ~100 MB process per
core. Measured on a 14-core Apple-silicon host in a Linux VM, so a floor, not a
ceiling; the [benchmarks page](https://nestrs.dev/benchmarks/) has every tier and
the protocol, the harness lives in [`bench/`](bench/), and its
[runbook](bench/RUNBOOK.md) runs it on your own hardware.

Try it on your machine:

```bash
cargo install --locked nest-rs-cli
nestrs new hello && cd hello
nestrs run dev   # → Hello World on :3000
```

Adding NestRS to a crate you already have is **one dependency**. Every
capability — `http`, `graphql`, `seaorm`, `ws`, `mcp`, `queue`, `schedule`, … —
is a feature of the umbrella, and a feature you leave off is code you never
compile. No decorator ever asks you to declare a second crate:

```bash
cargo add nest-rs --features http,seaorm
```

→ [Why NestRS](https://nestrs.dev/why/) ·
[Coming from NestJS](https://nestrs.dev/coming-from-nestjs/)

## What ships

Every concern below is a module you import behind a Cargo feature, and a feature
you leave off is code you never compile. Each has a reference section on
[nestrs.dev](https://nestrs.dev).

| Concern | What ships |
|---|---|
| **Transports** | HTTP controllers with versioning, extractors, uploads, streaming, static files · OpenAPI 3 + Swagger UI from the route table · GraphQL with dataloaders, subscriptions and federation · WebSocket gateways · MCP tools, prompts and resources · guards, pipes, interceptors and exception filters, one pipeline on every edge · every answer, its errors included, in its reader's language, each sentence checked as it compiles · the country a client is in, from a file of your own |
| **Data** | SeaORM entities, `Repo`, ambient transactions, pagination, migrations, seeding · S3-compatible object storage |
| **Security** | JWT on a shared secret, EdDSA keys or a JWK Set, OAuth 2.0 client with PKCE, token endpoint and protected resource metadata, Argon2id passwords, social login · jobs, mails, sign-in cookies and values kept encrypted, under a key that rotates · abilities, row-level filtering, per-field masking, one policy across every transport |
| **Background work** | Valkey-backed queues with retries, cron schedules that run on one replica when asked, a typed in-process event bus · mail written in HTML, its template compiled with the app, sent with its files by SMTP over verified TLS, from the transaction that decided it, signed, and by a second server when the first is down |
| **Platform** | Typed config with an `.env` cascade · liveness/readiness/startup probes · rate limiting · `#[resilient]` running a method calling a dependency under a named policy — timeouts, retries, circuit breakers, bulkheads, an outbound token bucket, a fallback, the answer classified, events and state readable in code · OpenTelemetry logs, traces, metrics, your own `reqwest` client's calls included · `Server-Timing` |
| **Tooling** | The `nestrs` CLI — scaffold, generate a feature or an adapter, run, migrate · an in-process test harness booting the real DI graph |

## What holds it up

Claims a clone of this repository lets you check:

- **79 decorators**, one per integration contract, each expanding to plain Rust
  you can print with `cargo expand` — the index is on
  [nestrs.dev/decorators](https://nestrs.dev/decorators/).
- **7,000+ tests** across the framework workspace, with the end-to-end suites
  running against live Postgres, Valkey and S3 rather than mocks — the dev
  container brings all three up before you get a shell.
- **Rules held by the toolchain** — types that make the wrong code
  unwritable, `clippy.toml`'s resolved-path lints, and behaviour tests; what
  none of them can hold is review's.

## Stability

**NestRS is stable and ready for production.** No minor or patch breaks what you
build on — your code, your configuration, the names your log filters and
alerts match — and the [semver policy](https://nestrs.dev/semver/) says
exactly what that covers. Every `nest-rs-*` crate publishes at the same version
in lockstep, so one NestRS version names exactly one compatible resolution —
down to the third-party libraries you write in your own code (`sea-orm`,
`async-graphql`, `rmcp`, `validator`, `schemars`), whose majors move only with
a NestRS major.

Coming from 6.x? [Upgrading from 6.x](https://nestrs.dev/upgrading/) is the
order that moves a 6.1 project to 7.0, and [`changelog/7.0.md`](changelog/7.0.md)
lists every change with its reason.

## Documentation

**Using NestRS?** Head to **[nestrs.dev](https://nestrs.dev)** — getting started,
tutorial, [why NestRS](https://nestrs.dev/why/), and one section per capability
crate.

**Contributing to the framework?** This README is your entry point. For the
layout and conventions, read [`AGENTS.md`](AGENTS.md) and
[`CONTRIBUTING.md`](CONTRIBUTING.md).

## Contributing

Anyone who can clone the repo can iterate on the framework — the dev container
brings up Rust, Postgres and Valkey in one step.

### Get the dev container running

1. Install [Docker](https://docs.docker.com/get-docker/) and the VS Code
   [Dev Containers](https://marketplace.visualstudio.com/items?itemName=ms-vscode-remote.remote-containers)
   extension.
2. Open the repo in VS Code and accept **Reopen in Container**.
3. `cd demo && nestrs run dev api` — the main Publish API on `http://localhost:3002` (run `nestrs run db up` first).

The container provisions the Rust toolchain and dev tooling (`just`, `bacon`,
`cargo-nextest`, …), and brings up **Postgres** and **Valkey** beside it with
`<PREFIX>_SEAORM__URL` / `<PREFIX>_REDIS__URL` already pointed at them. `nestrs run dev`
runs under `bacon` — every save triggers an incremental rebuild and a restart.
The runnable apps live in their own workspace under [`demo/`](demo/) — `cd demo`
first; that directory is where `nestrs run`, the `.env` cascade, and the
database/test recipes resolve.

> Prefer a local toolchain? See [Getting started → Scaffold and start](https://nestrs.dev/getting-started/#scaffold-and-start).

### Project layout

**Two Cargo workspaces**, split along the framework/product line.

```
nestrs/
├─ crates/              the framework — nest-rs (the umbrella apps install)
│  │                     over one nest-rs-* compilation unit per capability
│  ├─ nest-rs-core/      IoC container, modules, DI, bootstrap
│  ├─ nest-rs-http/      REST controllers & routing
│  └─ …                 (members = ["crates/*"])
├─ docs/                the nestrs.dev site (Astro Starlight)
└─ demo/                the product — its own workspace, consumes the framework
   ├─ apps/              one runnable binary each (the Publish workspace)
   │  ├─ auth/   OAuth2 / JWT token issuer
   │  ├─ api/    REST + GraphQL + OpenAPI, persisted & authorized
   │  ├─ assistant/  Model Context Protocol server
   │  ├─ live/   real-time WebSocket gateway
   │  └─ worker/ background jobs & scheduling (headless)
   ├─ crates/
   │  ├─ features/       product features — port + adapters (users, posts, authn, …)
   │  ├─ migrations/     shared-database SeaORM migrations (CLI)
   │  └─ seed/           shared-database demo data (CLI)
   ├─ Justfile, db.just, test.just, .env*, Dockerfile
   └─ (members = ["apps/*", "crates/*"])
```

The **`demo/`** workspace references the framework by relative path — one
workspace dependency, `nest-rs = { path = "../crates/nest-rs", features = [
…] }`, exactly the shape a real app has — so it builds against the live
framework source. You `cd demo` and drive it as if it were the app's own
repository — see [`demo/README.md`](demo/README.md) for running the apps, the
command table, the Publish map, and Docker.

- **`crates/nest-rs-*/`** — the framework: generic, product-agnostic building
  blocks, reached through the `nest-rs` umbrella rather than named one by one.
- **`demo/apps/<name>/`** — `main.rs` + `module.rs` listing the edge modules the binary serves.
- **`demo/crates/features/`** — the product's vertical slices; apps import the edges they serve.

Adding an app means a directory under `demo/apps/`; a new feature means a folder
under `demo/crates/features/src/`; a new framework capability means a `nest-rs-*`
crate under `crates/`. The **hello** and **blog** layouts are generated on
demand by `nestrs new` rather than checked in, so they never drift from the
framework — see [Getting started](https://nestrs.dev/getting-started/) and the
[tutorial](https://nestrs.dev/tutorial/).

### Running the apps

Everything runnable lives in [`demo/`](demo/) — `cd demo` first, then
`nestrs run` (no args lists every recipe). The full command table, the Publish
app map, and the Docker build are documented in
[`demo/README.md`](demo/README.md).

## Community & contributing

NestRS is stable and actively developed — contributors shape where it goes
next, and you don't have to write Rust to help.

- 💬 **Ask a question, propose an idea, or just say hi** in [Discussions](https://github.com/YV17labs/NestRS/discussions).
- 🚀 **Running NestRS in production?** [Tell us about it](https://github.com/YV17labs/NestRS/discussions/168) — with your permission, your project is listed here, with a link.
- 🐛 **Report a bug or request a feature** through [issues](https://github.com/YV17labs/NestRS/issues/new/choose).
- 🌱 **Pick up a** [`good first issue`](https://github.com/YV17labs/NestRS/labels/good%20first%20issue) — [CONTRIBUTING.md](CONTRIBUTING.md) is the short path from idea to merged PR.
- 🗺️ **See what just shipped** in the [changelog](CHANGELOG.md).
- 🔒 **Found a vulnerability?** Follow [SECURITY.md](SECURITY.md) — please don't open a public issue for it.

If NestRS is useful to you, a ⭐ helps other Rust teams find it.

## License

MIT — see [LICENSE](LICENSE).
