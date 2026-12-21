# CI runs on a change, and one check on a clock: the advisories

On 2026-10-08 the owner audited what CI ran on `release/7.0` and kept only what
keeps the product from regressing, run when a change can turn it red:
`Framework` (lint, every test), `Demo` (its lint and suites), `Docs` (the build,
the deploy from `main`), `Audit` on a change to a Cargo tree, and `Publish` on a
tag.

**Refused:**

- **The benchmarks in CI.** `bench.yml` linted them on every framework change,
  recompiling the framework once more per push, and `just audit` read their
  lockfiles, so a bench lagging the framework's manifests turned both red with
  no defect in the product. The benchmarks are run, linted and kept up to date
  by a developer, on their host (`bench/RUNBOOK.md`); a bench that breaks waits
  for its next run.
- **A scheduled run.** `beta.yml` checked both workspaces on the beta toolchain
  weekly, and `audit.yml` ran daily on `main`. Neither had ever run: a schedule
  reads the default branch's workflows, and `main` did not carry them. A rustc
  release breaking a crate is now met when the pin moves, or by a user on the
  new stable; an advisory against a tree nobody changes is met at its next
  change or by `publish.yml`, which refuses to ship it. Dependabot alerts watch
  `main` without a run — a repository setting, the owner's.
- **A tool or a service in a job's name.** `test (Postgres, Redis, S3)` grew
  with every backend and still said Redis once the server was Valkey;
  `lint (fmt, clippy, rustdoc)` named three of the seven tools it ran. A job
  names what it runs, and parentheses carry a closed set: the test kinds.
- **`CI` as a workflow's name**: every workflow is CI. A workflow is named for
  the tree a change to it triggers, which its `paths` already state.
- **Two docs workflows.** `docs.yml` built the site on a change and
  `docs-pages.yml` built it again on `main` to deploy it; one workflow builds,
  and deploys from `main` alone.
- **The whole docs tree in `Framework`'s paths.** Every page edit ran the
  framework's lint and tests for the three pages nest-rs-redis's e2e reads;
  those three are listed, and a test that reads another page adds it.
- **A cache saved by `main` alone** while work lives on `release/**` for weeks:
  every release run rebuilt from a stale cache. rust-cache saves on every
  branch by default; the long-lived branches save, a pull request restores its
  base's.

## 2026-10-22 — the audit runs on a clock again, and a change answers only for what it brings

RUSTSEC-2026-0381, 0382 and 0383 were published against versions every
lockfile already held, and `Audit` turned pull request #4 red: it moved
`Cargo.lock` by one unrelated line, and `just audit` failed on every advisory
in the tree, wherever it came from. An alert is wanted; a pipeline that stops
every change until a third party ships a fix is not. The owner reversed the
refused scheduled run for the audit alone: an advisory is the one red that
comes from a clock, not a change.

- A pull request runs `just audit <base>`, which fails only on a diagnostic
  absent at the base — the same advisory on the same crate and version, per
  lockfile, the base judged by its own `deny.toml` — and warns of one already
  there.
- A daily run, and `workflow_dispatch`, check the default branch and every
  `release/**` head whole, one job per branch: red alerts and blocks nobody.
  Its fix is a Dependabot security update, with version updates off, or a bump
  by hand on a release branch, which Dependabot never targets.
- `publish.yml` keeps the whole check: a release ships no advisory nobody
  decided, its exit a bump or an `ignore` with its reason.
- The push trigger went: a protected branch receives its changes through a
  checked pull request.

**Refused:**

- **GitHub's dependency review** for the pull request: it reads
  vulnerabilities alone, while `deny.toml` also refuses unsound, unmaintained
  and yanked crates.
- **A diff of the lockfiles** in place of a run at each end: it misses a change
  to `deny.toml` — an ignore removed, a stale one added — which turns the check
  red as surely as a version does.
- **The pull request's check left non-blocking**: it would let through the one
  advisory a change can settle, its own.
- **A second recipe**: `just audit` takes the base as an optional argument.

## 2026-10-28 — the audit leaves the clock again: Dependabot watches the default branch

Asked what CI the 7.0 run had added and what it cost, the owner removed the
daily audit: GitHub's Dependabot already alerts on the lockfiles'
vulnerabilities, keeping a clock over them is GitHub's job, not the project's,
and dropping it saves two minutes of CI a day. The run had never started
either: a schedule reads the default branch's workflows, and `main` did not
carry `audit.yml` yet.

- `audit.yml` runs on a pull request touching a Cargo tree, and on nothing
  else: `just audit <base>` refuses an advisory the change brings, as the
  2026-10-22 entry decided.
- The schedule and `workflow_dispatch` are gone, with the two jobs only they
  ran: the listing of the default branch and every `release/**` head, and the
  whole check on each.
- `publish.yml` keeps the whole check before a release.
- Dependabot's alerts and security updates, a repository setting, watch the
  default branch's lockfiles for the vulnerabilities GitHub's advisory database
  holds; `dependabot.yml` still opens security updates alone, version updates
  off.

**No longer watched**, between a tree's changes and its publish:

- a `release/**` branch's lockfiles: Dependabot reads the default branch alone;
- on every branch, the default one included, what `deny.toml` refuses beyond
  that database: an unmaintained crate, a yanked version, and an unsound crate
  GitHub has not imported. Dependabot, like the dependency review the
  2026-10-22 entry refused, reads GitHub's advisory database alone: in the
  RustSec database of 2026-10-27, 6 of its 283 unmaintained advisories and 160
  of its 228 unsound ones carry a GitHub alias, and a yanked version is no
  advisory at all.

Either surfaces at the next pull request touching that tree, as a warning since
the base holds it, and at `publish.yml`'s whole check, which refuses the release
until a bump or an `ignore` with its reason settles it.

**Refused:** `workflow_dispatch` kept for a whole check by hand. `just audit`
runs it on any checkout, and the pull request's job reads a merge commit's
first parent, which a dispatched run does not have.

## 2026-11-11 — the vital minimum: no bench, image or Windows job

The second pass (B-230, 2026-11-08) added `bench.yml`, a `demo.yml` `image` job on
release branches and tags, and a `framework.yml` `windows` job, to close `TODO.md`
lines that asked for proof of the Dockerfiles and of Windows. The owner, on
2026-11-11: "on doit économiser la CI … c'est le minimum vital". All three are
removed, and so is the chart's render job: the owner, the same day, keeps the demo's
Helm chart out of every run but a developer's (`nestrs run chart`).

**Refused, again:** the benchmarks in CI, any image build (the demo's, a
contestant's) and a platform the product does not claim (Windows). Each costs
runner minutes on every push it runs on and turns nothing red that a product
defect would; a Dockerfile is built when its owner runs it (`bench/RUNBOOK.md`, the
release check), and Windows stays a limit named in `TODO.md`. A new check is a step
of an existing job before it is a job of its own.

## 2026-11-17 — a release builds every crate it uploads from its package

`publish.yml` checked the workspace and published with `--no-verify`, so no crate
was ever built from its archive: a file read outside a crate's directory or a
crate compiling only through the workspace's feature union would have shown
first on crates.io. Before 7.0, the owner added the check to the one workflow
that publishes: a step runs `cargo package` over the crates the publish uploads,
each built from its archive against its siblings', and the publish keeps
`--no-verify`. It runs on the tag, like the rest of the workflow; nothing new
runs on a change. On the 45 crates of 7.0 it took 112 s in the dev container,
minutes on a runner.

**Refused:**

- **`cargo package --workspace`**: it also packages the `publish = false`
  members — the macro witness and the probes the suites link by path — and
  refuses each, its path dependencies carrying no version. The step reads the
  set off each manifest's `publish` field, as cargo-workspaces does.
- **Those members named in `--exclude`**: the next probe a suite adds would stop
  the release at its tag.
- **The step in `framework.yml`**: what it finds harms only a release, and the
  vital minimum (2026-11-11) keeps such a check off every push.
- **The step in place of `cargo check --workspace --all-targets`**: packaging
  builds each library and binary on its default features, never a test or an
  example, which the check alone compiles.
- **`--no-verify` dropped from the publish**: every crate would build again, from
  the sources the step built.

## 2026-12-03 — the docs deploy from every documented line

nestrs.dev serves each documented line, `main` and every `release/<major>.x`,
built from its own branch (`docs-line-per-branch.md`), so `docs.yml` deploys
from each of those branches, no longer from `main` alone as the 2026-10-08
entry recorded; its header says what starts a deploy. The refusal of two docs
workflows holds: one workflow builds every line and deploys the joined site.

## 2026-12-03 — the CLI compiles every page in, and Framework still runs on the pages a check names

`nestrs docs` embeds `docs/src/content/docs` (`docs-ship-in-the-cli.md`). Its
first build put the whole folder in `Framework`'s paths, which the 2026-10-08
entry refused, and it was withdrawn: the pages the CLI's tests and `just lint`
name joined the list, with `docs/src/redirects.json`, which the CLI compiles in
too.

**Refused:**

- **The folder glob**: a whole `Framework` run — lint, clippy, every suite on
  three services — per page edit, for two invariants.
- **A `cargo test -p nest-rs-cli` step in `Docs`**: it compiles the CLI's
  dev-dependencies, sea-orm among them, on a Node job.
- **A test iterating the folder, kept without its paths**: its red would land on
  the next unrelated change. A test needing a page absent asks at a name no page
  can take, one holding `_` — but for
  `the_agents_intro_names_no_page_nestrs_docs_prints`, which asks at every plain
  word of the scaffold's `AGENTS.md` paragraph on `nestrs docs`, so a page added
  at one of them turns the next unrelated change red.

**No longer held by a Rust check at the page edit**: two files sharing one
route, which the site's build alone refuses (`docs-page-is-its-path.md`), and a
title the CLI's reader cannot follow, which `nestrs docs` lists by its slug
alone. Holding either there takes the glob, the owner's to reverse.

## 2026-12-05 — the audit runs each week, on main and on the published line

The 2026-10-28 entry's *No longer watched* list was the hole: a release
branch's lockfiles, read by nothing between a change and a publish while that
line is the one in production, and on every branch what `deny.toml` refuses
beyond GitHub's advisory database. The owner reversed the refused scheduled run
for the audit alone, weekly. The three review rounds that followed forced one
principle: **the weekly run holds nothing of its own about a line, and tells
its red in the repository.**

**What runs.** `audit-lines.yml` (`Audit lines`) holds a `schedule` and no
other trigger: Monday 05:43 UTC, from the default branch's copy, since a
schedule runs that branch's workflows alone.

- Its job `advisories` (`contents: read`) checks out the default branch at
  `github.ref` and judges it whole through `.github/actions/audit-line`; then,
  whatever that said, reads the published line off the remote, the highest
  `release/<major>.x` in the grammar of `docs/src/lines.mjs`, checks its head
  out as a detached worktree, and judges it through the same action. The line
  needs the clone alone, so a failure of the default branch's setup or audit
  never hides it; a remote holding no such branch fails the run.
- The action judges a tree as a tag cut there would: by its own recipe,
  `deny.toml`, lockfiles and toolchain pin, under the `just` and cargo-deny its
  own `publish.yml` pins, installed by the install-action commit that file pins
  (fetched by `actions/checkout` and run `./`, `self-repository-actions.md`,
  2026-12-05). It removes the tools an earlier call left on the `PATH` first,
  and its steps chain on that call alone, so `just audit is red at the head of
  <branch>` is printed only once that tree's own tools are installed.
- Its job `issue` runs when `advisories` did not pass (failed, timed out or
  cancelled), with `issues: write` alone, in a job that runs no action and no
  tree's code. It opens the issue `Audit lines did not pass`, or comments on the
  lowest open one `github-actions[bot]` opened under that title; the body and
  each comment link the attempt they tell, never the run, whose page shows its
  last attempt. It closes nothing: whoever settles the red closes the issue
  they answered, and work on a published line for it answers that issue.
- A red run blocks no change and names the branch to settle. An advisory waits
  at most a week for the run.

**An attempt** reads both heads off the remote and the advisory database, at
the first attempt and at each re-run: the checkout names `github.ref`, so a
re-run judges the branch as it then is. The workflow file and the `$/` action
stay those of the run's first commit (GitHub's), so a change to either first
runs on the next Monday. A red is confirmed before then by a re-run of the red
run, or by `just audit` on a checkout (2026-10-28).

**A workflow of its own.** GitHub disables a workflow holding a schedule after
60 days without repository activity, and the state is the workflow's
(`disabled_inactivity`): the schedule beside `audit.yml`'s `pull_request`
trigger would stop the pull request's gate with the clock, on `main` and on a
release branch, showing nothing. That the disable takes the other triggers is
read off the REST API's workflow states (`active`, `disabled_inactivity`,
`disabled_manually`, `disabled_fork`), not observed, since it takes sixty quiet
days; the split holds either way. A tree's `publish.yml` is the one home of a
whole check's tool versions: `audit-lines.yml` and the action write none, so a
bump that leaves `publish.yml` behind is judged the next Monday as a tag cut
would judge it.

**Holds from 2026-10-22**: the pull request's base form (`just audit <base>`),
`publish.yml`'s whole check, a red weekly run blocking nobody. Dependabot stays,
watching the default branch for what GitHub's database holds. **Differs**:
weekly, not daily; the one supported line (`SECURITY.md`), not every
`release/**` head; one job calling one action per tree, not a listing job and a
matrix; told by an issue.

**Reversed**, each refused by an earlier commit of this branch: "an issue opened
by the run" (39c814b4a), since GitHub mails a failed scheduled run to one
account, the last to change the cron line or to enable the workflow; "the clock
in a workflow of its own", refused as a second workflow (6767856d1), since that
refusal weighed a file against a stopped clock, never against a stopped gate.

**Refused**, the clock:

- **The schedule beside the `pull_request` trigger in `audit.yml`**: first built
  that way, withdrawn; the inactivity disable would take the gate with it.
- **`workflow_dispatch`**: the 2026-10-28 refusal stands, `just audit` running
  the whole check on any checkout. Its cost: a fix to the workflow's own wiring
  waits up to seven days for its first run.
- **A keepalive, or a step enabling the workflow under `actions: write`**:
  that permission on a job running a branch's recipe and downloaded binaries,
  and an effect on the sixty-day clock that cannot be proven sooner.
- **`advisories` as a required status check**: a path-filtered workflow that
  does not start leaves it pending on every other pull request. **A job
  starting on every pull request to make it requirable**: the vital minimum
  (2026-11-11).
- **The exposure accepted and stated in a comment**: a gate that stops silently
  is no visible opening.
- **The major written in the workflow**: it would audit a dead line the week the
  next major ships. **Every `release/**` head**: an unsupported line's red has no
  exit.

**Refused**, the line's tools:

- **The default branch's cargo-deny judging the line**: red every week with no
  advisory once the pins part, or a pass the line's release refuses.
- **The default branch's recipe run over the line's tree, or a second recipe**:
  the line is judged as its own publish would judge it, and the 2026-10-22 entry
  refused a second recipe.
- **A matrix, or a job per line**: a new check is a step before it is a job
  (2026-11-11). **A copy of the pin read per line**, **a tool version in
  `audit-lines.yml`**: a second home for what a tree's `publish.yml` holds, which
  no pull request runs, so its drift shows nowhere.
- **The pins read off the line's `audit.yml`**: the run forecasts `publish.yml`'s
  refusal, so it reads that file.
- **A hand-written download or `cargo install` of cargo-deny**: no checksum, or
  minutes of compile. **The second install skipped when the pins match**: two
  paths for one job.
- **The line gated on the default branch's tool install**: the default branch's
  setup would hide the line in production.
- **A static install-action commit in the action**: the default branch's commit
  resolved the published line's ranges (`just@1` is 1.57.0 at v2.85.0 and
  1.59.0 at v2.90.3).
- **Running install-action's `main.sh` by hand at the line's commit**: it
  rewrites the environment contract of that action's `action.yml`.
- **Resolving the range by reading the line's `manifests/*.json` with jq**: a
  third party's internal format.
- **Exact `x.y.z` pins in `publish.yml`**: the line would be changed with no
  issue, and the patch is the publisher's.
- **Refusing to audit a line whose install-action commit differs from the
  default branch's**: the advisory signal is lost each time the default branch
  moves first.
- **The commit read as a 40-hex match inside the reference**: a tag beside the
  commit would pass unseen; each reference is read whole.

**Refused**, the attempt and the telling:

- **The checkout's default `ref`**: it pins `github.sha`, so a re-run judged the
  old tree and named it the head. **`github.ref_name` for the `ref`**: a
  wildcard refspec, and a tag of that name.
- **The issue as a step of `advisories`**: its token would reach install-action
  and the checkout.
- **`failure()` as the `issue` job's condition**: a job that times out may end
  `cancelled`.
- **A search query or a label to find the open issue**: an index that lags, a
  label to create.
- **One issue per branch**: a second job cannot read which call failed without
  `actions: read`, and the run's annotations name it.
- **Closing the issue on a green week or a green re-run**: a weekly write on
  every run (62be1ff0e); whoever settles the red closes the issue they answered.
- **Pinning GitHub's recipient by a rule** on who may touch the cron line:
  GitHub's account state, which the repository cannot hold.

**Evidence**, each read on 2026-12-05 or earlier on this branch:

- install-action: `manifests/just.json` maps "1" to 1.57.0 at 7572810d7
  (v2.85.0) and to 1.59.0 at cfdb7ed4c (v2.90.3); `manifests/cargo-deny.json`
  holds no "0.20" key at 50b4a718b (v2.80.0) and maps it to 0.20.2 at
  cfdb7ed4c; `main.sh` 697 reads its manifests under `GITHUB_ACTION_PATH`, so
  the commit loaded decides the version; at cfdb7ed4c it exits 0 on an empty
  `tool` (498-509) and moves each binary into its bin directory unconditionally
  (212-237).
- actions/runner at 59540b3eb: `Expressions/SuccessFunction.cs` 28-39 and
  `Handlers/CompositeActionHandler.cs` 249-251, so a composite call's steps
  chain on that call alone; the workspace reference's lines are in
  `self-repository-actions.md`.
- actions/checkout at 3d3c42e5: `src/input-helper.ts` 79-82 (no `ref` input:
  `ref = context.ref`, `commit = context.sha`), 93-95 (a 40- or 64-hex `ref` is a
  commit); `src/ref-helper.ts` 97-102 (a commit beside `refs/heads/<b>` fetches
  that commit), 127-130 (`refs/heads/<b>` with no commit fetches the branch),
  119-125 (an unqualified ref fetches `refs/heads/<ref>*` and
  `refs/tags/<ref>*`), 33-38, 166-168; `src/unsafe-pr-checkout-helper.ts`
  returns for any event but `pull_request_target` and `workflow_run`.
- The REST API: an issue the Actions token opens carries `user.login`
  `github-actions[bot]`, and a pull request in an issue listing carries a
  `pull_request` key an issue lacks.

**Not held**, each with what closing it takes:

(a) Only a runner evaluates the wiring: the two calls through `$/` with an
`if:`, the outputs passed as `with:`, the action's own status chain (read in the
runner's source, not run) and the `issue` job's condition and token. It runs for
the first time on the first Monday after the merge, and the issue path on the
first week that does not pass. Closing it takes reading that run (`gh run list
--workflow audit-lines.yml --event schedule`), or `workflow_dispatch`, which the
owner refused on 2026-10-28 and which stays refused.

(b) The mail an issue sends depends on each account's watch settings, which no
repository holds; the issue itself stays open on the tracker. Nothing committed
can close this.

(c) When the `issue` job itself fails (the API down), the run is red and no
issue is written; GitHub's mail to the cron line's account is all that is left
that week. The next weekly run, still red, tries again. Kept as it is.

(d) An issue left open after the red was settled takes the next red as a
comment, not as a new issue. Closing it takes a weekly write that closes on
green, refused; whoever settles a red closes the issue they answered.

(e) `just lint` does not shellcheck the action's scripts (actionlint reads
workflows alone); under 3d888916f the pin read was a workflow script and was
checked. Closing it takes a `just lint` line running shellcheck over the scripts
yq extracts, a Justfile change that would add yq to CI. Not taken: the rehearsal
runs shellcheck when the scripts move.

(f) Three copies of `just@1,cargo-deny@0.20` remain on `main`, as before this
branch: `audit.yml:47`, `framework.yml:67`, `publish.yml:54`. Each is run by its
own trigger, and the weekly run reads `publish.yml`'s. Closing it takes one
action installing the audit's tools for the three, outside this change. Left as
it is.

(g) Standing, unchanged: the 60-day inactivity disable, which also silences the
issue since nothing runs; `advisories` is no required check; `just audit` has
one exit status for an advisory and for a database it could not read; the
`tool:` line must stay one plain line; zizmor's online audits are not run.

(h) The clock stops after sixty quiet days and nothing turns red;
`gh workflow enable audit-lines.yml` restarts it. Proposal kept: no keepalive
(refused above).

(i) The one spelling covers the install-action reference too: a `uses:` or
`tool:` written as a quoted scalar or a YAML list is not read, and the run goes
red with the "pins no single" sentence. Closing it takes a YAML parser on the
runner.

(j) A line's runner image is `audit-lines.yml`'s `runs-on`, which the line's
`publish.yml` writes a second time (both `ubuntu-24.04` today); jq, git and the
`actions/checkout` commit are the default branch's too. Closing it takes a job
per line whose `runs-on` is read from that file, refused above as a job before a
step; cargo-deny's release binary and `cargo metadata` read nothing of the
image.

(k) A line's install step reads `tool:` and the commit alone: a line setting
another input (`fallback`, `checksum`) would be installed under the defaults.
No line sets one. Closing it takes each line owning its install step as an
action its `publish.yml` and the weekly run both call, a change to the
published line, the owner's.

(l) A re-run judging the new head is read from actions/checkout's source and
rehearsed against git, not run on GitHub, and only a runner sets
`GITHUB_RUN_ATTEMPT` and serves the attempt's page. Closing it: after the first
scheduled run, push one commit onto the default branch, re-run it, and read in
the checkout step's log that the commit checked out is the new head.

(m) `docs.yml` has the same shape and is untouched: a deploying run builds its
own line from the workspace at `github.sha` and every other line from the
remote, so a re-run of an older deploying run would publish its own line at the
old commit beside the others' heads. Read, not run; `docs.yml` has
`workflow_dispatch` for a fresh run. Closing it takes a change of its own on
`main`, giving a deploying run's checkout the same `ref`.

(n) The removal of the tools an earlier call left was not rehearsed failing:
the dev container runs as root. `set -euo pipefail` in its script holds it.
`.audit-line/install-action` sits untracked in the default branch's checkout,
where `just audit` reads tracked lockfiles and `crates/*` alone: shown by
reading the recipe, not by a run.

## 2026-12-21 — the audit reads the bench SUT's lockfile

The owner reversed, for the audit alone, the 2026-10-08 refusal of `just audit`
reading the benchmarks' lockfiles. Read by no check, `bench/sut/nestrs/Cargo.lock`
had come to hold url 2.5.8, serde_json 1.0.154 and a yanked pin-project-lite,
which Dependabot counted against the default branch while the framework's and
the demo's trees passed. `just audit` now reads every `Cargo.lock` git tracks,
each but the root's allowed `advisory-not-detected`; `Audit` starts on a change
under `bench/`, and Dependabot watches `/bench/sut/nestrs`.

**Kept:** the benchmarks are still never built, linted or run in CI. The cost
taken: a change leaving the SUT's lockfile behind its manifests, or holding an
advisory, turns `Audit`, the weekly run and `publish.yml`'s whole check red.

**Refused:** hardening the recipe against a hostile lockfile path or an
annotation forged in cargo-deny's output. A path is a committer's, reviewed in
the pull request that adds it, and the hardening grew a shell parser the
recipe's reader must then hold.
