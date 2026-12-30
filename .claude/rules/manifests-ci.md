---
paths:
  - "Cargo.toml"
  - "crates/*/Cargo.toml"
  - "demo/**/Cargo.toml"
  - "bench/**/Cargo.toml"
  - "rust-toolchain.toml"
  - "clippy.toml"
  - ".cargo/**"
  - ".github/**"
  - "Justfile"
  - "CHANGELOG.md"
  - "changelog/**"
---

# Manifests, lints, CI and release

## Lints are workspace policy

- **`[workspace.lints]` is the one table of shared lints, and every crate opts in**
  with `[lints] workspace = true`; no crate restates or narrows it, and `missing_docs`,
  which a published crate's root turns on, is the one lint outside it. No lint there is
  `forbid`, so the site that must break one says so with
  `#[expect(lint, reason = "…")]`. `unreachable_pub` is the mechanical half of
  `architecture.md`'s *`pub` means exported*.
- **`clippy.toml` exists once, at the repository root.** clippy reads the
  nearest file upwards, so it covers `crates/`, `demo/` and `bench/`, and a
  closer one would *replace* it; a scaffold writes its own at its root
  (`cli.md`). A `disallowed-*` entry carries a `reason` naming what to use
  instead.
- **Tests are exempt by configuration**: the `allow-*-in-tests` keys, plus one
  attribute per suite root for the helpers those keys do not reach.

## Dependencies

- **Third-party versions live in `[workspace.dependencies]` only**; members
  write `dep = { workspace = true }`.
- **Freshness**: a new crate has a release in about twelve months. One that
  crosses the bar is flagged at its pin with the condition to move. No fork, no
  vendoring, no `[patch]` of a third-party crate: an upstream defect is
  reported upstream.
- **A dependency's events are read when it is added or its version moves**:
  the framework's subscribers write them, so one that quotes a client's
  payload or a secret is clamped (`observability.md`, *What a log line
  carries*). So is its file in `.claude/upstream/`, whose canary tests fail
  when a fix there retires a workaround here; a defect found in it is added
  there, never patched.
- **Every third-party requirement is `major.minor`** (`"1.53"`, `"=2.0"`), in
  every manifest the repo owns or the CLI generates: the minor is the floor we
  build against, the patch is the publisher's. Exact pins (`=`) say why at the
  pin; never bump one casually.
- **A dependency is public or private, as Cargo names them**
  (`decisions/public-dependencies.md` lists the public ones). A public
  dependency's major — a `0.x`'s minor — moves only with a nestrs major, and
  its pin says `public`; a private one is wrapped: its types appear in no
  tier-1 signature, field, error variant or re-export, and no tier-1 type
  implements its traits. Held by review. **A vulnerability fixed only in a
  public dependency's next major waits for nestrs's**: its `deny.toml` reason
  covers what an app can reach, not only what the framework builds, and the
  page an app reaches it from says what not to build.
- **The framework requires itself in lockstep**: every `nest-rs-*` entry of
  the root `[workspace.dependencies]` is `=` the release, and a published framework crate
  links a sibling only through `{ workspace = true }` — macro expansions and
  sibling crates call `__private`, which semver does not cover (*Semver*). Bump
  them with `[workspace.package] version`.
- **Intra-workspace dev-dependencies are path-only** (`{ path = "../nest-rs-x" }`),
  so publishing drags no test-only cycle; cargo strips them.
- **A manifest that consumes the framework names the umbrella and nothing
  else** — `nest-rs` with features — but a `proc-macro` crate, which adds
  `nest-rs-codegen` (*Semver*). `nest-rs-macro-hygiene` compiles every
  decorator behind that one line.

## Shipping a capability

Sub-crates are compilation units, not the install surface. A capability ships
with all of this, or it is not shipped:

1. An umbrella feature pulling everything its decorators emit, and
   `pub mod <x> { pub use nest_rs_<x>::*; }` — a module, never
   `pub use nest_rs_<x> as <x>;`, which rustc prints as `nest_rs::nest_rs_<x>`
   in every diagnostic. A feature an attribute pulls in rather than a
   decorator (`#[authorize]` → `authz`) is a row of codegen's crate table
   naming that attribute and a `__requires_<feature>` pair in the umbrella,
   one link of the chain that tells a build without it, in one error naming
   the attribute the developer wrote, every feature to add.
2. `cargo add nest-rs --features <x>` in the crate README, and in its docs
   page's `## Install` the line `docs/STYLE.md` § B gives that page.
3. Every derive its decorators emit routed through the surface crate with its
   `crate = ` override, so the use site declares neither the crate nor a
   version.
4. **The expansion witness**: a use site in `nest-rs-macro-hygiene`, gated on
   the capability's feature, and a snapshot per refusal in its suite.
   Decorators only.
5. **The composition witness**: a test in the capability's own crate booting
   the documented wiring through `nest_rs_testing::TestApp` (or
   `App::builder`), one per `for_root` seam.
6. **Every guard edge armed**: a crate implementing `GuardFor<V>` for an edge's
   view does so behind that edge's feature, which the umbrella's `<edge>`
   feature enables as `<crate>?/<edge>`; left out, a decorator binding the
   guard on that edge fails to compile. `GuardFor<HttpView>` goes behind every
   feature whose edge runs an HTTP request (`#[gateway]` binds it on the
   upgrade). A guard whose one `check` serves every
   edge declares `impl<V: UnitView> GuardFor<V>` once and owes no feature
   (`ThrottlerGuard`).
7. **A port's kit forwarded weakly**: the umbrella's `<subject>` feature
   enables `nest-rs-testing?/<subject>`, so a driver's suite reaches the kit
   beside `testing` alone and a build without `testing` compiles no harness.

`demo/` is our `sample/`: a docs snippet with no counterpart in `demo/` or the
owning crate's suite is undocumented.

## Workspaces and toolchain

- `demo/` is its own workspace (`publish = false` crates) and never joins the
  root `members`; nothing at the root builds or tests it, and `demo.yml` runs
  its own recipes. `.cargo/config.toml`
  (mold) is inherited by `demo/`, never duplicated.
- `rust-toolchain.toml` pins the channel as `major.minor`; each workspace's
  `rust-version`, the images, `nestrs doctor`, the docs and every scaffold move
  with it in one change, and each entry of `.claude/upstream/rustc.md` is
  checked again as its *Canary* says. The pin also keeps the trybuild snapshots
  still.
- `--workspace` builds one feature union, so a crate that compiles only
  because a sibling enabled a feature passes it. `just lint` builds the umbrella
  and `nest-rs-macro-hygiene` under each feature alone (`cargo hack`): the
  install contract is `cargo add nest-rs --features <x>`, not a sub-crate. It
  also checks every crate's targets, its suites included, without its default
  features, so a suite reading a default feature's items gates them on it.

## CI

**CI runs on a change, and only what keeps the product from regressing**; one
check also runs on a clock, the advisories', the one red no change brings
(`decisions/ci-on-change.md`). `framework.yml` runs `just ci`,
recipe for recipe: fmt, clippy, each capability alone, the dependency policy,
rustdoc, then every test against real Postgres, Valkey and S3 — never a mock —
each on one server, the dev container's: a backend's other shapes run by hand
(`decisions/one-server-per-backend.md`).
`demo.yml` runs the demo's own recipes — `just lint` with the tree's `nestrs
lint`, and every suite — on a change to
what its build or its services read: its tree, the framework it builds on by path,
the dev container files the services start from. `docs.yml` builds every
documented line on a change to `docs/`, and deploys on a push to a documented
branch, on a release branch created or deleted, and on a manual run from `main`
or a `release/*.x` branch (`decisions/docs-line-per-branch.md`). **A check earns a runner only
by keeping the product from regressing, and a new check is a step of an existing
job before it is a job**: the benchmarks, an image, the demo's Helm chart and a
platform the product does not claim are a developer's, on their host — no
workflow builds, renders, lints or runs them; `just audit` alone reads a bench SUT's
lockfile, since a tree no check reads rots (`decisions/ci-on-change.md`, 2026-12-21). **A check only a clock can
turn red is a workflow of its own, alone on its `schedule`, and a workflow
gating a change takes no schedule**: GitHub disables a workflow holding a
schedule whole, its other triggers with it (`decisions/ci-on-change.md`,
2026-12-05). **A workflow skips only what no build or test reads**: a file
under a crate's `src/` is compiled whatever its extension, and a docs page a
test reads is listed in `framework.yml`'s paths.
The CLI compiles every page in, yet no check but those a suite names reads one,
and no test iterates the docs folder to judge a page
(`decisions/ci-on-change.md`, 2026-12-03); a test needing a page absent asks at
a name no page takes, one holding `_`, which `pageIds` (`docs/src/pages.mjs`)
refuses in a page's path and `nestrs docs` reads as no page. One test breaks
both: `the_agents_intro_names_no_page_nestrs_docs_prints` asks at every plain
word of the scaffold's `AGENTS.md` paragraph on `nestrs docs`, so a page added
at one (`offline`, `project`) turns the next run red, whatever it changes.
The cargo cache is saved by `main` and `release/**` alone.

**A workflow is named for the tree a change to it triggers** (`Framework`,
`Demo`, `Docs`), **otherwise for what it does** (`Audit`, `Audit lines`,
`Publish`); a job for what it runs, with parentheses only for a closed set
(`test (unit, integration, doctests, e2e)`) — never a tool or a service, which
grow. Held by review.

`deny.toml` is the dependency policy: no known vulnerable, unsound or
unmaintained crate, no licence outside its list, nothing outside crates.io, no
crate it bans; an exception names its advisory or crate and its reason. **A
check belongs where only a change can turn it red**: the bans, licences and
sources are `just lint`'s, while the advisories, which the database moves
overnight, are `just audit`'s, over the framework's and the demo's lockfiles,
with three reaches. A change blocks only on what it introduces: a pull request
runs `just audit <base>` (`audit.yml`), refused for an advisory absent at its
base and warned of one already there. A release ships nothing undecided:
`publish.yml` runs the whole check. Between the two a clock reads them: each
week `audit-lines.yml`, started from the default branch because a schedule runs
that branch's workflows alone, judges the default branch and the published
line, the highest `release/<major>.x` the remote holds, each whole at its own
head through `.github/actions/audit-line`: by its own recipe, `deny.toml`,
lockfiles and toolchain pin, under the pins of its own `publish.yml`, as the
action's header says. Each attempt reads both heads off the remote, so a re-run
confirms a settled red. A tree's `publish.yml` is the one home of the `just` and
cargo-deny versions of a whole check: the weekly run reads them there for each
line and writes none of its own, so a bump that leaves `publish.yml` behind is
judged at the next weekly run as a tag cut would judge it. A weekly red blocks
no change and names the branch to settle; a run that did not pass opens the
issue `Audit lines did not pass`, or adds its attempt to the open one, work on a
published line for it answers that issue, and whoever settles it closes it.
GitHub stops the schedule after 60 days without repository activity
(`decisions/ci-on-change.md`, 2026-12-05). Dependabot — its alerts and security
updates, a repository setting — still watches the default branch for the
vulnerabilities GitHub's advisory database holds and opens their bump. Every
advisory's exit is the project's — the bump, or an `ignore` in `deny.toml` with
its reason when no fix exists or the code cannot reach it — never a wait on a
third party. The npm trees are third-party tooling taking their vendor's fixes
as they ship: `docs/` kept to what it uses, a bench SUT whole as its
framework's CLI scaffolds it (`decisions/npm-lockfile-advisories.md`). The
workflows stay hardened — actions pinned by SHA, a local action referenced `$/`
but an action of another repository, at a commit read from a tree, checked out
and run by its workspace path, `./` (`decisions/self-repository-actions.md`),
`persist-credentials: false`, least permissions, a write permission in a job
that runs no action and no tree's code — held by zizmor's offline audits and
actionlint in `just lint` (`decisions/workflow-lint.md`); an exception is a
`# zizmor: ignore[…]` beside its reason.

## Semver

A release that breaks what a program or an operator matches is a major
(`decisions/semver.md`); `docs/src/content/docs/semver.mdx` says it to
readers, and the two move in one change. The list decides a release's number,
never a design: a break worth making is made when it is found (`AGENTS.md`,
*How we work*), and the next release is the major holding it.

- **API**: every tier-1 item of a published crate — reachable through no
  `__private`, `__`-prefixed or `#[doc(hidden)]` item — but `nest-rs-cli`'s
  library, whose command line is API instead; every decorator key and its
  meaning; every variable, its spellings and its default, and every `#[config]`
  field name; the wire and storage formats (the queue envelope, the
  problem-details body, the WebSocket envelope, every `nestrs:` key, every
  header the framework reads or writes); an app's sentences (`locales/`, its
  sections and keys, `%{name}`, the plural forms); span targets, unit names, the
  operation line's fields and the words a field takes; the umbrella's features.
  A refusal that turns a compiling program into a compile error, or a booting
  app or configuration into a boot refusal, is a break. Prose is not API: a
  compile error, a refusal or a log message is reworded in a patch.
- **An OpenTelemetry name a span, a metric or the resource carries, from a
  stable semantic convention or the framework, is API; one from a convention
  in development follows its convention, and its rename is a minor named in
  the changelog**, as is the rename of one the framework gives under such a
  convention's namespace (`graphql.field.name`) or a library adds on its own.
  A log record, and a span event, keep what their line keeps on the console.
  A name's status is the pinned `opentelemetry-semantic-conventions`' (behind
  `semconv_experimental`: in development), a listed value's its member's in
  that release's model; each is marked on its `/opentelemetry/` page and read
  again when the pin moves.
- **A minor adds**: a tier-1 item; a variant or field where the type is
  `#[non_exhaustive]` or has a private field; a field to a configuration — a
  `#[config]` struct, a `Default` struct nested in one, `OpenTelemetryConfig`,
  `McpIdentity` — documented as built over its base (`..Default::default()`,
  `from_env`), a complete literal not covered; a key, a variable, a feature, a
  unit, a `nest_rs::prelude` name; a public dependency's minor; the MSRV, named in the
  changelog. It also takes the rename of a name, or a listed value, its
  convention in development makes (above). **A patch fixes** behaviour and tier
  2, and never raises the MSRV.
- **A minor may deprecate a spelling its own addition replaces**: the old one
  keeps compiling and warns through rustc's `deprecated` lint, naming what to
  write, under the changelog's `### Deprecated`, until a major refuses it.
- **A security fix refusing an insecure configuration that used to boot is a
  patch** (`decisions/semver.md`, 2026-10-12): it ships under the
  changelog's `### Security`, with an upgrading line naming the refused
  configuration and the secure one. Insecure by a standard (an RFC, OWASP),
  never merely unusual; every other break makes its release a major.
- **Tier 2 is outside semver**, safe only under the `=` pins: no third party
  names it, even through `::nest_rs::<concern>::__private`.
- **A package depends on `nest-rs = { version = "<major>.<minor>", default-features =
  false, features = [...] }`**, its tests on `nest-rs` with `testing`; a
  `proc-macro` crate uses `nest-rs-codegen`'s root items alone and emits no
  `__private` path.
- **A type leaves room to grow** (`decisions/room-to-grow.md`). A public enum
  is `#[non_exhaustive]` (`exhaustive_enums`), unless a standard or its own
  definition closes it and every caller gains from naming each arm — its
  rustdoc then says so — or it is tier 2 and another framework crate matches
  it; each exception is an `#[expect]` saying which. A public struct is
  `#[non_exhaustive]` or has a private field, unless it is tier 2, a
  configuration (above), a newtype over its one value (`Json<T>`) or a shape
  a standard closes (W3C's `traceparent`); one that a page, the demo, another
  crate or an expansion builds gets a constructor beside the attribute.

Held by the tiers, `#[non_exhaustive]`, and review of each change against this
list.

## Release

A release of `main` ships when the owner tags it: no cadence holds it, and no
dependency's release candidate (`decisions/public-dependencies.md`, 2026-11-18).
**A patch of a published line is an agent's to cut**: a `chore/release-<version>`
pull request onto the line numbers and dates it, and once it is merged with CI
green, `v<version>` is tagged on that merge commit and pushed, which publishes.
The GitHub release follows once `Publish` is green, its notes read off the
changelog. **A tag whose `Publish` uploaded nothing is deleted and set again on the fixed
commit, under the same number**, as 7.0.2's was; a run cut short by crates.io or the
network is re-run, and skips what it uploaded. Once one crate is up, a fix takes the next
patch: crates.io never takes a version twice. Deleting the tag is the owner's (`AGENTS.md`).

A release of
`main` ships on fresh lockfiles: the root's and `demo/`'s take every package's
latest compatible version (`cargo update`) in a commit of their own, `just ci`
green on it. A patch of a published line takes only the bumps `just audit` asks
for (`cargo update -p <crate>`), and `main`'s locks pass the same audit in the
same round: the line is kept safe, never kept current. Every
published crate carries `LICENSE`, a link to the root's that `cargo package`
copies into its archive, held by `just lint`; `nest-rs-openapi`, which serves
Swagger UI, also carries its Apache-2.0 `LICENSE`, `NOTICE` and each bundle's
`.LICENSE.txt` from the same `swagger-ui-dist` release, and declares
`MIT AND Apache-2.0`, held by review.
The tag equals the workspace `version`; `publish.yml` publishes after every crate
it uploads has built from its package alone (`cargo package`,
`decisions/ci-on-change.md`), so a published crate, on its default features,
reads no file outside its directory and compiles alone. A published crate
declaring a feature sets `all-features = true` under `[package.metadata.docs.rs]`,
held by review: docs.rs builds the default features alone, and its page shows
what `just doc` checks (`decisions/docs-rs-renders-every-feature.md`). The changelog
follows Keep a Changelog, one file per minor line — `changelog/<major>.<minor>.md`
holds that line's releases and patches — and `CHANGELOG.md` is their index, newest
first. What is not yet released lives in `changelog/unreleased.md`, its index row
`Unreleased`, and no file, page, decision or rustdoc names the number it will
carry: cutting the release numbers it and renames the file; a breaking change
carries its upgrading entry. A released entry is the record of what shipped
and is never rewritten to a later rule; `[Unreleased]` is prose like any other,
`<PREFIX>_` included. `changelog/unreleased.md` links nestrs.dev under `/main/`,
where the unreleased line's docs are served once a `release/<major>.x` is a
documented line, and cutting the release drops that segment as it renames the file.

A released major lives on `release/<major>.x`, created at its first tag and
pushed by the owner; `Docs` is run by hand after that push if the push did not
start it, since the branch changes which lines nestrs.dev serves. It is a
documented line once its head holds the site's shell
(`decisions/docs-line-per-branch.md`).

**A published line is patched on its own branch**, `release/<major>.x`, while
`main` carries the next release. A fix for a defect a published release holds
starts there, through the same circuit as any change (`/feature`, from that
branch), reaches it by a pull request and ships in its patch. Each commit then
reaches `main` as far as `main` still holds what it changes, judged against
`main`'s code: carried by `git cherry-pick -x`, adapted under the same `-x`
where that code has moved, dropped where `main` no longer holds it (a backend
or a library removed since) or where it is the line's own (its version, its
lockfile), every drop saying what on `main` decides it. `/feature` from a line
runs that step itself; `just ci` is green on `main` too, so the record names
where each came from and `main` never loses a fix it still needs. A security or
data-integrity fix made from `main` for a defect the line holds reaches the line
the same way; any other defect found from `main` is fixed there and named to the
owner, the line being patched for an issue only (a weekly audit's red opens
one, *CI*). A line takes a feature only when the owner asks for it there: its release is
then a minor, cut as a patch is once the owner has given its number. The docs site is
carried to every line — what builds,
joins, links and paints every line, never what tells a line's own release
(`decisions/docs-line-per-branch.md`, 2026-12-06, draws the line). Each line
builds from its own branch and the branch a deploy runs from joins them all,
so a change to the site reaches every documented line in the same round, as
`/feature`'s Port step carries it; a new major's branch, cut from `main`,
starts with it.
Merging the line into `main` is refused: it carries the line's own commits.
