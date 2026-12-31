# AGENTS.md — nestrs

NestRS is a NestJS-style framework for Rust: modules, dependency injection and
decorators (proc macros) over hyper, sea-orm, async-graphql, rmcp and redis.
Public repo: no machine-local paths or private references.

This file is the map every coding agent reads; `CLAUDE.md` imports it for
Claude Code. The rules for a part of the tree live in `.claude/rules/`, each
for the paths its `paths:` header names (`architecture.md` and `naming.md` for
every path): Claude Code loads them with the files they cover, and any other
agent reads the ones covering a file before editing it.
`.claude/decisions/` holds why a design was chosen and what was refused — read
the entry a rule cites before re-proposing what it refused.
`.claude/upstream/` holds what a third-party library or the toolchain gets wrong
that we work around or document, with the ticket to file — read a library's file
when its version moves, `rustc.md` when `rust-toolchain.toml`'s pin does.

## Identity — read first, decide with it

nestrs is a backend framework by developers, for developers: the developer
writes only business logic, and everything else — authn, authz, row filtering,
transactions, validation at the edge, discovery, lifecycle, observability — is
already thought through and runs behind a decorator. Where others write
conditions, a nestrs developer declares `#[authorize]` and moves on; a
cross-cutting concern the developer must hand-manage is a framework defect.
Few lines, nothing to wire, elegant to read: that is how we beat the
competition.

We chose Rust for what it gives, and these values order every trade-off:

1. **Security** — safe by default; an opening is an explicit, visible line.
   Security standards (RFCs, OWASP) are followed, never improvised. The hard
   "no" lists below are this value made concrete.
2. **Correctness** — Rust's guarantees kept, macro output included:
   `thiserror` in libs, `anyhow` at app entry, `Result` up to the transport
   boundary, honest APIs (`Type::new(deps)`), enums over string states,
   newtypes for meaning, parsing at the edge, no `serde_json::Value`
   passthrough, every wait the framework owns bounded (`container.md`).
3. **Performance** — raw speed, close to the machine, measured against NestJS on
   Node (`bench/`): work moves to compile time (macros) rather than per request,
   and the hot path pays for nothing it does not use.
4. **Elegance** — what a human understands at a glance (*Simple to look at*).
   Standard names (`naming.md`, `architecture.md`); one responsibility per
   module, service and file, so each thing has exactly one place to be found; one
   way to do a thing. Standards over invention: an existing specification, even a
   recent one, beats a homemade scheme.
5. **Our own speed and convenience** — last, never at the expense of the above.

We stay lean, a startup outpacing heavy incumbents: we support the most-used
backends and drivers in their latest versions, not every one, and drop the old
fast — through semver: removing support is a major, and the previous major keeps
it. **A backend we support, we support whole**: every deployment shape its
latest version offers in production (Valkey: standalone, Sentinel, Cluster), TLS
on each — fewer drivers, each complete, never a subset passed off as support. CI
runs each backend on one server, the dev container's; every other shape keeps
its e2e suite, run by hand in a dev container environment of its own when its
driver changes (`.claude/decisions/one-server-per-backend.md`). Open source
only: a backend's server is free software, and a proprietary one is never ours
to ship: whoever needs it plugs it into its port's contract. We build what keeps
an app correct; operating it (dashboards, pausing, retuning) is its backend's
tooling. No feature for a hypothetical user. We aim for excellence, not for
done.

**Arbitrate with this before asking.** Most questions answer themselves here:
decide, and say which value decided. Ask the owner only for what *How we work*
lists.

## Layout and commands

- `crates/nest-rs-*` — the framework, one workspace. `nest-rs` is the umbrella
  users install; `*-macros` are proc-macro crates, `nest-rs-codegen` their
  shared code; `nest-rs-cli` is the `nestrs` binary.
- `demo/` — the "Publish" product, its own workspace on the framework by path,
  driven with `nestrs run`. Nothing at the root builds or tests it.
- `bench/` — the standalone HTTP benchmark, nestrs against other frameworks on
  one contract. `docs/` — nestrs.dev.
  `changelog/` — one file per minor line, indexed by `CHANGELOG.md`.
  `ROADMAP.md` — what may be added next and what forces a major; read it
  before proposing a capability, and start none it lists without the owner's yes.

```bash
just lint   # fmt, workflows, names and paths, clippy, each capability alone, dependency policy
just test   # every test (nextest) + doctests, against Postgres, Redis and S3
just doc    # rustdoc, private items included, warnings denied
just ci     # every check CI runs: lint, docs and tests
```

Cargo and `just` run in the dev container — built from `.devcontainer/` alone,
never a local override — whose services, Linux and toolchain are CI's; it
mounts the repository at `/workspaces/nestrs`. An agent on the host runs
`docker exec -w <checkout> nestrs-dev-1 sh -c '<command>'`: `<checkout>` is the
tree under test, `/workspaces/nestrs` or a worktree kept under
`.claude/worktrees/` so the mount reaches it, and `sh -c` keeps the `PATH` a
login shell resets. Each checkout builds into its own target directory
(`testing.md`); scratch goes to the container's `/tmp`, removed once read.

## How we work

- A bug starts with a failing test that reproduces it; the fix covers its
  cause and its family. A new capability, or a change to a decision here, is
  agreed with the owner first.
- A change runs one circuit, `/feature` (`.claude/workflows/feature.js`, the
  roles in `.claude/agents/`): the architect plans and writes nothing, the
  builder applies the plan in a worktree of its own, and a reviewer reads every
  diff. A blind spot — what the plan never designed — returns to the architect;
  the documentation is written once, after the code is clean, and reopens no
  round.
- A claim that nestrs works with, or beats, another tool is run against the
  real thing first — its docs prove nothing — and our side is then pinned by a
  test.
- **Compatibility never holds a design back.** What makes the framework
  considerably faster, safer or simpler is built whatever it breaks, and a rule
  or a decision refusing it for compatibility alone is changed with it. Such a
  break is never asked and always told: the commit, the changelog's upgrading
  entry, the report (`decisions/semver.md`, 2026-11-25).
- Branch `<type>/<slug>`, Conventional Commit subjects stating what is now
  true. Once `just ci` is green an agent pushes its own branch, opens its pull
  request and writes on it and on the issue it answers; once CI is green and the
  review clean it merges that pull request, by its branch, as a merge commit,
  and closes the issue. It cuts a published line's release the same way, tag and
  GitHub release included (`manifests-ci.md`, *Release*). A release of `main`, a
  push onto `main` or `release/*`, a force push, a deletion and any other pull
  request's merge are the owner's; `.claude/settings.json`, which only the owner
  edits, holds the pushes and the deletions.
- **Ask the owner only for** a hard "no", a decision recorded here, a migration
  dropping or rewriting data, or anything else leaving the machine. Decide other
  trade-offs on performance, security and the standards, with the evidence. **A
  dependency is decided, never asked**: the market's standard for the job in its
  year — stable, maintained, within the freshness bar (`manifests-ci.md`) — is
  taken, and the commit body says why it is that one. A report hands the owner
  no list to settle: what this file answers is decided and said with the value
  that decided it, and a security hole found anywhere is fixed, never asked.
  What only the owner decides comes as a proposal — the option taken, the rule
  or value choosing it, what the other would cost — and every gap a report
  names carries one.
- Work not yet released names no release number: the owner numbers a release
  when cutting it (`manifests-ci.md`, *Semver*).
- A red check belongs to the change that turned it red: fixed at once or
  reverted. Code and a rule that drift: the code wins and the rule is fixed in
  that commit, unless the rule is a security invariant or a hard "no".
- **The repository carries every rule.** A convention, a command or a setting
  a contributor needs is committed — in config wherever config can hold it
  (`.cargo/config.toml`, `.devcontainer/`, `clippy.toml`), here or in a zone
  rule otherwise — never kept in one person's or one agent's memory: whoever
  clones the repository, on any machine and with any agent, works under the
  same rules.

## How a rule is held

By the first rung that can: types (private constructors, `const` assertions,
exhaustive `match`); rustc and clippy (`[workspace.lints]`, the root
`clippy.toml`; an exception is `#[expect(lint, reason = "…")]`, never
`allow`); behaviour tests; review. No test proves a rule by reading Rust
source, manifests or `.claude/`, but the CLI's own templates, whose source strings
are what it writes.

## Naming is the pillar

A name holds what it takes to find its file and to tell it from its siblings,
and nothing more, and it is judged in its set. `.claude/rules/naming.md` holds
the principles for every name; `.claude/rules/architecture.md` applies them to
modules, files and types, each role with its name and its file.

## Simple to look at

A developer who has never seen NestRS reads the code once and says what it does:
the demo, a page's example, what `nestrs new` and `nestrs g` write, and the API
an app calls.

1. One thing has one name everywhere, never an alias to import it. SeaORM's
   `Entity as Posts` breaks it until `ROADMAP.md` item 11.
2. A path climbs one level at most (`architecture.md`, *Modules*).
3. A developer writes only what they decide: a line every app writes the same is
   the framework's.
4. A fact is said once.
5. A simple idea takes a simple line, never a chain of technical calls.
6. One need is written one way, on every edge.

What fails one is a defect of the framework, fixed there and never copied,
whatever the reason it compiles that way. Only security may cost a line, and that
line says what it protects. `nestrs lint` holds the second, review the rest.

## Hard "no" — security and data

- **No authn/authz decision outside a guard.** Only `#[use_guards]` plus a
  visible `#[authorize]`/`#[public]` declare posture — never a parameter type
  (`Authorized<A, E>`), a service method or a binding helper.
- **No data access outside a service, and no service reaching the database
  outside `Repo`**, but for the escapes `data-layer.md` names.
- **No swallowed error.** Propagate it, or handle it visibly: a typed variant,
  or a documented default logged at `warn` with its chain — never `[]`, `None`,
  `false` or a default in its place, nor a log while the caller hears success.
- **No exposure outside `#[expose]`**, and no serializer-shaped third place.
- **No payload value or secret in an error, log line, stored record or reply**:
  a decode failure says where, what kind and what was expected, never the value;
  a secret a field holds is a `nest_rs::core::Secret`, which prints and
  serializes `<redacted>` (`decisions/secret-redacted-by-type.md`).
- **No HTTP access line without its client's address and user agent**, nor a
  request's span: an attack is traced by them, and only the owner takes either
  off (`decisions/access-line-names-its-client.md`).
- **No discovery without module-gating**: what an `inventory` entry mounts or
  exposes serves only through an app importing its module
  (`decisions/forward-principal.md`).
- **No TLS without verification**, in any client the framework opens.
- **No queue promise stronger than at least once**; a handler is idempotent.

## Hard "no" — the project

- No external DI library; extend ours.
- No microservice transport split (an app is one binary serving the edges it
  imports, never RPC: `decisions/modular-monolith-per-workload.md`), no
  `ClassSerializerInterceptor`, no outbound `HttpModule`/`HttpService` (an app
  injects its own `reqwest`), no bundled `Logger` (`tracing` is the contract).
- No renaming the umbrella (`nest-rs`, `nest-rs-*`, `nest_rs::<concern>`); the
  `nestrs` brand (CLI, `NESTRS_*`, nestrs.dev) differs on purpose. On
  crates.io, `nestrs` and some `nestrs-*` names are another framework's
  (nestcrate.dev): check which project a cited crate or page belongs to, and
  the registry before naming a `nestrs-<word>` package.
- No env-var name as a literal: `NESTRS_ENV_PREFIX=ACME` on the process renames
  every variable, so a name is built (`nest_rs_config::var_name`,
  `EnvPrefix::var`) and prose writes `<PREFIX>_`. `RUST_LOG` and `OTEL_*`,
  the ecosystem's, `NESTRS_NO_BOOTSTRAP` and `NESTRS_ENV_PREFIX` are exempt;
  the prefix is set on the process, never in `.env`.
- No collapsing the workspaces; `demo/apps/`, `demo/crates/features/` are fixed.
- No decorator forcing a manifest line, none on two item shapes (a struct host
  plus an impl sibling, `#[controller]`/`#[routes]`, held by
  `nest_rs_codegen::__private::pair::ALL`), and no two for one concern.
- No second way to configure a module: `Module::for_root(x)`, one value, an
  opaque `*Setup` — no builder chain, other constructor or env-only `#[config]`.
- No API kept as an alias of the one replacing it: a break goes whole, in one
  change, and the release holding it is a major (what is API, and the one break
  a patch takes, a security fix refusing an insecure configuration:
  `manifests-ci.md`, *Semver*). A detector for persisted data is not a shim.
- No feature flag for a capability not built, no umbrella module re-exporting
  every edge of a feature, no mocked database in a test.
- No third-party crate without a release in about 12 months, no version
  requirement but `major.minor` (`manifests-ci.md`), and no `#[tokio::main]`
  (held by `clippy.toml`).

## Two workspaces, one front door

`crates/nest-rs-*` is generic over a `Claims`, an entity or a policy and never
names one. In `demo/`, code goes in `demo/crates/features/` when another app
could reuse it, in `demo/apps/<x>/` when only this app's exposure decides it.
Copy `demo/crates/features/src/users/` before inventing (fix the exemplar,
never add a pattern) and read `demo/apps/api/src/module.rs`, the canonical
composition. A developer installs one crate, `nest-rs` with a capability's
feature; a macro's paths are rooted at `::nest_rs::<concern>::`.

## Families — design for the family, build for the caller

An ask arrives at one member of a set (edges, backends, decorator pairs): decide
the name, default, grammar or error sentence every member could take (a key goes
through `nest_rs_codegen::Grammar` or a compile error naming what it accepts,
never ignored), build for the caller, list the other members in the commit body.
Security and data-integrity fixes ship at every member reaching the data, in the
same change. Abstract at the third occurrence.

## Observability

Events go on the target constant of the crate owning the concern
(`nest_rs::<concern>`, `features::<feature>`, `<app>::<concern>`): `info` for an
edge's success, `debug` in services, `trace` in `Repo`, `warn`+ for denials and
security, `error` when unexpected; a constant message and at least one field,
never a value in the message; an `error` field is the whole chain
(`nest_rs_core::error_message`). `trace_id`, `span_id` and `actor_id` come from
context, never as fields; `actor_id` is audit, never authorization. A line naming
a dispatched unit names it as its `mounted` line does (`host`, `method`, then the
edge's coordinates; `http.request`, `ws.message` and `mcp.operation` say the
coordinates alone), and `method` is the Rust method wherever a line says it; a
guard reads as an app writes it (`short_type_name`), and a value an operator sets
or a standard names in that word, never its `Debug` or a type path (`naming.md`).

## Comments

A comment is written only when you can name what it saves a future reader:
the trap the code cannot show (a dependency's constraint, a security or
concurrency invariant) or the reference that explains code which would
otherwise look wrong (an upstream issue, a `.claude/decisions/` entry). Can't
name it: don't write it. Then one or two lines. History and reasoning go in the
commit message, never beside the code; never paraphrase the code. A public item
gets a one-sentence `///` (a published crate's root warns on `missing_docs`, and
`just lint` denies warnings), plus an example when it helps. `demo/` Rust carries none.
A behaviour is stated once: in full in the rustdoc of the item holding it, and
on its one docs page (`docs/STYLE.md`, DRY). Every other doc comment, page,
changelog line or decision row says its own part and links there, since a
restated list drifts with the next change. A stale restatement is replaced by a
link, never updated. Held by review.

## Testing

Wiring bugs do not surface in unit tests. Postgres, Valkey and S3 run in the
devcontainer, one server each, and CI starts those three and nothing else: one
that does not answer is an environment defect to fix, never a reason to skip a
test. Any other backend shape is a dev container environment of its own —
`.devcontainer/<backend>-<shape>/devcontainer.json`, layering
`compose/<backend>-<shape>.yml` on `compose/base.yml` (Valkey's
`valkey-sentinel` and `valkey-cluster`, Postgres's `postgres-mutual-tls`) —
opened with *Reopen in Container* in place of the everyday one.

**We work encrypted**: every service, in the dev container and in CI, speaks
TLS alone, presenting the one certificate a self-signed authority issues at
setup (`.devcontainer/scripts/issue-certificates.sh`); that authority joins the
system's trust store, as a company installs its own, so every client verifies
it like any other. No certificate is committed: a test
double's is issued in process (`nest_rs_testing::TestAuthority`). Nothing is
tested in plaintext — what holds encrypted holds in plaintext, which the
framework still allows a deployment that writes it. **Prove each behaviour at the cheapest level that can
prove it** — unit, then in process, then against a live service — and treat a
slow test as a defect: make it cheaper, or cut what a cheaper test already
proves (`testing.md`).

1. A framework crate has at most two suites, never a flat `tests/<x>.rs`:
   `tests/integration/main.rs` runs in process, `tests/e2e/main.rs` against the
   live services, so `just test integration` needs none. Neither is
   `#[ignore]`d. What both use sits in `tests/harness/`, included by path. Two
   exceptions get their own `tests/<fixture>/main.rs`: a fixture that puts a
   deliberately invalid declaration in the link-time registry (`inventory`),
   since every app booted beside it would read it; and a fixture whose subject
   is what that registry holds, since one reference anywhere in a binary links
   a crate for every test in it.
2. Each suite mirrors `src/`; its `main.rs` holds the `mod`s, shared fixtures
   and a `//!`, never a `#[test]`.
3. Unit tests are `#[cfg(test)] mod tests` in the file under test. nextest runs
   everything; bare `cargo test` only for `--doc`.
4. `demo/` keeps the same layout, driven by `nestrs run test`: an app's one suite is
   `tests/e2e/main.rs`, and the features crate holds both.

## Definition of done

`just ci` green: formatting, clippy, rustdoc and every test. An app's `main.rs`
or wiring outside `TestApp` moved: run the binary, `curl` what changed, stop it.
Report each command run with its summary line.

**Done is said with what is not done.** Every gap — a deployment shape, a
version, an edge, a case a test does not reach — is named to the owner in the
report that calls the work done, with what closing it takes. A limit written
only in a docs page, a decision or a comment is a limit hidden from the
owner; finding one is a reason to raise it, never to stop at the easy part.
