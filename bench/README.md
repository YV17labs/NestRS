# bench — several frameworks, under one contract

A framework-agnostic harness that measures NestRS, NestJS and Laravel Rust,
each **idiomatic**, on identical HTTP scenarios. The harness knows no
framework — it knows a **contract** and a set of **providers**.

```
bench/
├── contract/        # the spec: CONTRACT.md + golden bytes + dataset.sql + conformance.sh
├── sut/<provider>/  # one self-described SUT per framework×variant
├── harness/         # run.sh (measure) · lock.sh · fingerprint.sh · report.sh
├── results/         # local, fingerprinted runs + generated REPORT.md (git-ignored)
└── Justfile         # front door: just build | conformance | bench | report
```

## Principles

1. **Same bytes, same depth.** Every SUT serves the exact routes in
   [contract/CONTRACT.md](contract/CONTRACT.md) — bodies compared byte
   for byte, and each tier prescribes how deep the request must travel
   (router → DI container → injected service → framework JSON). A SUT
   that shortcuts the stack is disqualified by review; a SUT that fails
   `conformance.sh` is never measured.
2. **Each SUT is idiomatic for *its* framework** — written the way its
   own docs and CLI scaffold teach, defaults untouched. The comparison
   is "framework as taught vs framework as taught", not "tuned vs naive".
3. **Compare against the opponent's best case.** NestJS runs on its
   `NodeAdapter` (`@nestjs/platform-node`, straight on `node:http`), the
   adapter its own docs recommend since 12.3 and measure ahead of Express
   and Fastify. Laravel Rust enters on its starter and its Deployment page,
   nothing added. A future provider enters on its own fastest documented
   option.
4. **A number without its environment is not a result.** Every result
   embeds the machine fingerprint (CPU, kernel, toolchains, resolved
   dependency versions) and the exact protocol parameters.

## Running

```bash
cd bench
just build          # release/production build of every SUT
just conformance    # boot each SUT, gate it on the contract, stop it
just bench          # full run → results/<date>-<host>/ + REPORT.md
just bench-one nestrs
```

A developer runs these, on their own machine: no CI workflow builds, boots or
measures a SUT. `just conformance` and `just bench` need Postgres and
`psql`, which the dev container has once rebuilt from its Dockerfile, and `just bench`
the other tools of [RUNBOOK.md](RUNBOOK.md#1-prerequisites). Each run makes the
database `bench` on that server and drops it. One run at a time: a second on the same
machine is refused before its build, and one from elsewhere on the same server where it
finds `bench` there.

Protocol per tier: **warmup (thrown away) → N timed runs → medians**.
SUT and load generator are pinned to disjoint CPU sets (`taskset`), so
per-core efficiency is what's measured. Defaults are the quick local
protocol (10 s warmup, 3×15 s, 64 connections); published runs follow
[RUNBOOK.md](RUNBOOK.md) — long protocol, both regimes, dedicated host.

Reported per provider and tier: RPS, p50/p90/p99/p99.9 latency, RSS idle and
loaded after each tier, cold start (spawn → first 200). The tiers are the
contract's T0–T7 and the variants a provider declares (`t1-h2c`, `t1-quiet`,
`t5-compressed`, `t1-exported`). Raw oha JSON is kept beside the report.

## Adding a provider

1. `mkdir sut/<framework>-<variant>` with a `provider.toml`:
   ```toml
   name = "laravel"
   variant = "octane"
   runtime = "php"
   port = 3130            # next free 31xx
   build = "composer install --no-dev && ..."
   start = "php artisan octane:start --port=3130"
   ```
   For T6 and T7 it also names all three of `migrate`, the command making its
   tables, and `database_url_var` and `database_pool_var`, the variables its
   framework reads. They are names, never values, which the harness sets
   ([The database](contract/CONTRACT.md#the-database)). `start` is the server
   itself, or a wrapper that `exec`s it.
2. Start from the framework's own CLI scaffold, kept whole but for the files
   that instruct agents or run CI, and implement the contract idiomatically
   (routes, DI, service — with the CLI's generators where it has them, as its
   own docs teach). Pass `just conformance`.
3. Add a `Dockerfile` for containerized runs.

That is the whole interface — the harness globs `sut/*/provider.toml`.

## Modes and limits — read before quoting numbers

- **Process mode** (the scripts above) is what runs in the devcontainer.
  Numbers from a shared/virtualized host (a Docker Desktop VM)
  are for harness development and relative sanity checks — **not for
  publication**. Published runs happen on a dedicated Linux host.
- **Docker mode**: each SUT ships a `Dockerfile` (the deployable
  artifact — also what makes image size and cold start comparable).
  The Dockerfiles are authored but not yet exercised in the
  devcontainer (no Docker daemon inside); the docker-mode runner comes
  with the first published run. An image takes its database from its run,
  through the variables its `provider.toml` names. Laravel Rust's also takes a key
  and the host it is reached at, as its Dockerfile says.
- Load generator is **oha** (Rust). For published numbers, cross-check
  with **k6** (Go, neutral) so the tool choice isn't an attack surface.
- The database runs on the SUT's host, and no tier writes to it. Every tier runs
  in an app that binds it, so memory and cold start hold that pool.
- One known asymmetry accepted for now: under `taskset -c 0`, tokio
  still spawns its default worker pool confined to one core, and Node
  runs its usual single event loop — both are "the scaffold under a
  1-core budget", which is the honest reading.
