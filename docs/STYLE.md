# NestRS docs — style & structure norm

This file is the **single source of truth** for how docs pages are written. It exists because the
corpus was authored across many LLM/human sessions and drifted into dialects. Review holds all
of it — the author, developer or agent, applies these rules; no script does. When in doubt on any
page, apply them.

On conflict about docs prose, this file wins; on conflict about code or naming, `AGENTS.md` wins.
Where a page and the code disagree, the code wins (§F).

## The goal

The docs must be the best on the market for **developers and software architects** evaluating or
implementing the framework. Four operating rules:

1. **Make them want it (SELL).** Reinforce the thesis — *you write business logic; the framework
   carries the rest* — with working code and verifiable evidence, not adjectives.
2. **Simple first (PATH).** The common case comes first on the same page, the options after it,
   never on a second list.
3. **Never repeat — link (DRY).** Every concept has exactly ONE canonical page. Other pages get
   one sentence plus a link.
4. **Intuitive structure.** Categories and ordering follow the reader's journey, not the crate
   layout.

**The unit of every page is a short text, then an example, every time** (§ D.1).

## A. Controlled H2 vocabulary

Structural section headings use **only** these names, in this order where present:

`Install` → `Wire it in` → `Run it` → *(the page's own sections)* → `Testing` →
`Configuration` → `Limits` → `What fails if you get it wrong` → `Going further`

`Testing` closes the own sections of every capability and driver page: it shows a test of that
capability, and links `/testing/` for what the test boots and drives. A `nest_rs::testing` item
has one home: `/testing/` for what a test boots, drives or replaces the app with, whatever
capability it serves (`graphql_socket` as much as `bearer`); a port's driver page for what holds
a driver to that port's contract (`queue_kit!` on `/queue/writing-a-driver/`); docs.rs alone
until a page shows a test using it. `/testing/`, the harness's own page, closes its own
sections on `Testing a capability` instead, the index of every page's `Testing`: a page gaining
the section gains its row there, in the same commit, the row's link naming `#testing`. No build
checks the table against the pages: each template's `Testing` says it, and review holds it.
Structural blocks use only the controlled names; the page's own headings are free, within two
shapes:

- **An H2 names a family of tasks** — `Pushing jobs`, `Retries and failure`.
- **An H3 names one task**, verb first in `-ing` — `Holding a job back` — or a noun only where the
  noun is what the reader looks up (`Sentinel`). Never `Advanced`, never a question.

**Banned heading variants** (normalize on sight):

| Banned | Use instead |
|---|---|
| Wiring it up, Wire it into the app, Mount it | Wire it in |
| Where to go next, Next steps, See also, Going deeper | Going further |
| Reference, API reference | a docs.rs link where the type is first named, a `/decorators/` link for a key, a repository link in the sentence that needs it |
| Introduction | none: the opening paragraph takes no heading |
| Basics, All options | the order inside the page (§ G) |

Every page states a `description` of at most 160 characters: the one question the page answers.

The normative closing block is **`## Going further`**. Utility and terminal pages close without
one: `404`, `glossary`, `decorators`, the env-var reference, and the landing, whose doors stand
in its hero and its bands (§ F).

**It is 2–4 doors wide**: a closing block is where a reader leaves the page, not a second copy of
what the page contained. A section index's list of its own pages is `## In this section`
(§ B, T-INDEX). A bullet naming three sibling transports is one door; a step in `tutorial/`
points at the next step only, so one door is right there.

## B. One template per page type

- **T-CAPABILITY** (the main type): one page per capability, a capability being a feature a
  developer types after `--features`, and the page's slug that feature (`/queue/`,
  `/redis-queue/`, `/redis/`), so the path and the page say one word. The install line says it
  too, except on the page of a port that ships no implementation of its own, which installs the
  first-party driver whose feature implies the port's (`/queue/` installs `redis-queue`,
  `/database/` `seaorm`): its snippets run on a binding, and the sentence under the line names
  the port's feature as implied. Opening (one to three sentences ending on a colon) → first
  working snippet → what the framework did unasked → `Install` → `Wire it in` → `Run it` → the
  task families → `Testing` → `Configuration` → `Limits` → `What fails if you get it wrong` →
  `Going further`.
- **A second page exists only when another reader opens it for another reason**, never for
  size: **T-DRIVER** for whoever writes a driver of a port (the trait skeleton first, then
  `Install`, `The contract` with one H3 per call the port makes, `The binding`, `Testing` with
  the port's `<subject>_kit!`, `What fails if you get it wrong`, `Going further`); **T-UPGRADE**
  for whoever moves a major; **T-RECIPE** for a task across capabilities.
- **T-UPGRADE** (an upgrade guide): an opener saying which release each side of a block is, then
  one numbered H2 per step, in the order to take them; a changelog cites a step by its number, so a
  released guide's numbers never move. **Each break is one H3**: one or two sentences, one `diff`
  before and after, the consequence, then a `**What to search for:**` line naming what stands on
  the old side. Where the old release said nothing, the fence is what the new one prints. The old
  side is read at the old release and the new side at the new one, and what no published release
  held gets no entry. It closes on `What fails if you get it wrong`, one table, and its table of
  contents stops at the steps.
- **T-CONCEPT**: a kernel concept no feature names (`/fundamentals/modules/`), in the same
  rhythm, `Testing` where the concept has its own.
- **T-INDEX**: the landing of a group of concept pages — opening paragraph → minimal end-to-end
  example → one `## In this section` list, in sidebar order → `Going further`.
- **T-TUTORIAL** (tutorial step): goal sentence → numbered `<Steps>` each ending with expected
  output → one "what just happened" paragraph → link to the owning reference page → `Going
  further` pointing to the next step only.
- **T-RECIPE** (how-to, add-login shape): problem statement → prerequisites (one line) → numbered
  steps with checkpoints → `What fails if you get it wrong` → `Going further`.

A one-page section is a capability page. One the kernel ships, with no feature to type, takes
its module's name for its slug (`/logging/`, for `nest_rs::core::logging`) and has no `Install`,
`Wire it in` or `Run it`. Skeletons live in `docs/templates/`.

## C. Component conventions

- `<Aside type="tip">` = optional shortcut; `note` = context the reader may skip; `caution` =
  footgun with consequences. **≤ 3 Asides total per page**, and **every one declares its `type`**
  — an untyped `<Aside>` renders as a note while asserting nothing.
- `<Steps>` for any numbered procedure.
- `<Tabs syncKey=…>` only for genuine alternatives (workspace/standalone).
- **Every fence of file content carries a `title=`** — `rust`, `toml`, `sql`, `graphql`, `ts`,
  `php`, `yaml`. Code with no file name is code the reader cannot place. A `bash`
  block is a command, written bare so its copy runs; a `console` block is a session — `$ `
  before each command, `> ` before each line continuing one, then what it printed. A
  `json`/`http`/`text` block is a payload or an output, `mermaid` is a picture: none is a file,
  so none takes one. A before and after is a `diff` block naming its language with `lang=`, titled
  when it is file content and bare when it is a command, a wire body or a log line; it is never
  `del=` and `ins=` marks, which `nestrs docs` prints as plain text.

  The title is **one of three shapes, and there is no fourth**:

  | Shape | When | Example |
  |---|---|---|
  | a **file path** | the reader writes this into a file | `src/posts/http/controller.rs` |
  | a **framework path** | the fence shows the framework's own surface, or its use | `nest_rs::pipes::Pipe` |
  | a short **lowercase label** | the fence spans several files, or is not code you write | `from the macro expansion` |

  A path title obeys the architecture rules like any other path, and the types of its block lead to
  it — `src/users/graphql/resolver.rs`, never `src/users/resolver.rs` — because a title is the one
  place a page states the layout it is teaching.

  **Every path is workspace-shaped. There is no standalone path in the docs.** `nestrs new`
  produces a workspace by default — `crates/features/` plus thin `apps/*` — and that is the
  layout the docs teach, so every title sits under it: feature code at
  `crates/features/src/<module>/<role>.rs`, composition and bootstrap at `apps/<app>/src/…`,
  end-to-end suites at `apps/<app>/tests/e2e/…`, a driver the reader writes at
  `crates/<vendor>/src/…`: one shape, the one `nestrs new` writes.

  It binds the code as well as the caption. An `apps/…` fence reaches a feature through the
  `features` crate — `use features::blog::BlogService;` — and never `use crate::`, which is what
  the same file would say in the standalone layout and what three pages were still showing.

  **Provenance is a word, not a prefix: `(from the demo)`.** A title carrying it claims the block
  is an excerpt of the Publish workspace, and the author keeps that claim true — the file
  exists, and every non-elided line is in it, in order. Add `, abridged` when the excerpt is
  trimmed, and mark each cut with `// …`: `src/posts/entity.rs (from the demo, abridged)`.
  Without the marker a title is an illustration the reader adapts, and it asserts nothing about
  `demo/` — the right title for a simplified variant, a tutorial step, or a shape the demo does
  not use.

  GitHub URLs still use the real repo paths (`demo/crates/features/…`) — a URL has to resolve —
  written at `HEAD`: `tree/HEAD/<path>` for a folder, `blob/HEAD/<path>` for a file. The site
  opens each at its line's branch, and refuses another ref (`rehypeRepository`'s doc comment,
  `docs/src/repository.mjs`).
- Terminal transcripts: `$`-prefixed input lines, trimmed output (≤ ~8 meaningful lines), no
  fabricated sequencing (a log line never appears before the command that causes it).
- One `Piped` destructuring style, one boot-log format across pages.

## D. The anti-drowning charter (simplicity is a budget)

1. **The example budget.** A page is written in one rhythm: one to three sentences, a sentence
   ending in a colon, a fenced block, then one to three sentences on the consequence.
   - **No H3 without a fenced block** before the next heading; any fence counts — code, a
     command, a session, a payload, an output.
   - **At most about 100 prose words per block**, over a page. Prose is every word outside a
     fence, the frontmatter and the imports left out, tables and Asides counted.
   - **A paragraph of more than three sentences** is cut, or becomes an example.
   - **A lookup page takes no block budget**: the glossary, the env-var reference and the landing
     are read by the entry.
   - **No length budget**: a page is as long as its capability, and is split by reader (§ B),
     never by size.
   - **The first screen is one working snippet** of about 15 lines, with no Aside above it.
   - **Three Asides a page.**
   - **A tutorial page ends on a runnable checkpoint.**

   **A caution is placed by what it warns about, not by where the page ends.** One anchored to
   the snippet above it stays there — that is the moment the reader can act on it, and moving it
   to a list at the bottom is how a footgun becomes a footnote. `Limits` collects the
   constraints that have **no single anchor**: what the feature will not do, when to leave it
   off, what a proxy in front of it changes.

   Held by review.
2. **Evidence placement.** Proof follows the promise it proves. Never a failure demo before the
   reader's first success. Boot/compile errors live under `What fails if you get it wrong` *after*
   the 80% case. Verbatim outputs are real (run it once, paste it), trimmed to ≤ ~8 lines. **Each
   evidence artifact appears once site-wide** — every other page links to it.
3. **Competitor mentions.** Named competitors (NestJS, Laravel, BullMQ, Socket.IO, Sidekiq,
   Hasura…) appear **only** on the landing, `why.mdx`, `whats-new.mdx`, `benchmarks.mdx`,
   `coming-from-nestjs.mdx` and `coming-from-laravel.mdx`. Reference pages sell by demonstration.
   Where one is named, nestrs is described on its own terms: no page is set against a competitor
   or one of its products, and a coming-from page maps vocabulary and reflexes with no dig at the
   framework it names, whose community is the audience we court. What it says of that framework is
   read in its own docs, at its latest release.
4. **Prose style charter.** Second person, present tense, active voice. Average sentence ≤ ~22
   words. **Banned words**: *blazing(ly), powerful, seamless(ly), simply, effortless(ly), easy,
   magic(al)*, and the fillers *you may, feel free to, check out, out of the box, note that*.
   **No exclamation marks in prose.** The voice is a calm senior engineer showing you something
   that works — never a brochure. **No theory section on a capability page**: a reason is the
   sentence after the example, and the long form lives on `/why/` and the concept pages.
5. **Table-vs-prose.** Variables, drivers, capabilities, assertions and refusals are tables;
   any other table holds parallel lookup facts (≥ 3 rows, comparable columns). Decisions and
   narratives stay prose. No single-row tables. A `## Configuration` table is
   `Variable | Default | What it sets`, one line each, every variable of the capability's
   namespace, linking the env-var reference for bounds — never a struct's field-by-field
   reference, which is docs.rs.
6. **Link discipline.** Glossary link on first use per page only, never in headings or code
   captions; ≤ ~2 inline links per paragraph outside `Going further` blocks. A framework type
   links its docs.rs page where the page first names it, written
   `https://docs.rs/nest-rs-<crate>/latest/nest_rs_<crate>/<kind>.<Name>.html`.

## E. The example canon — one universe

One product universe — **Publish** — with one canonical feature per concern. Never invent a
feature. A docs example is either (a) a quote/abridgement of a real demo file (fence title = real
path, "(abridged)" when trimmed), or (b) a minimal fictional snippet **inside the canon domain**
with a workspace-shaped title (§C: `crates/features/src/<module>/<role>.rs`, `apps/<app>/src/…`)
and no `(from the demo)` marker, which is what tells it from a quote.

**The one escape — a concept with no canon home.** Some pages teach a shape the Publish universe
has no feature for: the app's own claims module, an external service you depend on. Those name a
**neutral placeholder** rather than a second product (`authn`, which is also what `nestrs g
auth` scaffolds; `upstream` for a third-party dependency). The test is whether the canon *could*
have carried it: a pure calculation, a CRUD slice or a migration walkthrough always can, so it
takes `posts` / `users` / `orgs` and inventing a name there is the violation this rule names. It
is a review call: an `ItemsService`, an `OrdersController` or a route under `/products` is the
shape an off-canon feature leaks in as.

| Docs area | Canonical example |
|---|---|
| Landing, Getting started | `hello` (greeting) |
| Tutorial + Fundamentals | `blog` app, `posts` feature |
| HTTP, Validation, Database, Pagination | `posts` |
| Relations, row-level, masking, by-id | `users` + `orgs` |
| Security (authn/authz) | `users`/`orgs` + the `auth` app |
| GraphQL | `users` (+ `org` relation) |
| WebSockets | `chat` / the `notifications` ws edge (`demo/crates/features`, served by `demo/apps/live`) |
| Queue + Schedule | `audio` / `TranscodeCommand` (`demo/apps/worker`) |
| Valkey, the queue on Valkey | the `worker` app's connection, `Cache` for a second instance |
| Mail | `PostPublishedMail` (`posts` pushes it, `demo/apps/worker` sends it) |
| Events | `PostPublishedEvent` (the `posts` feed listener) |
| MCP | `posts` (`PostsTool`, its own `/mcp/posts`), beside `users` and `audio` on `/mcp` (`demo/apps/assistant`); `hello` for the first tool |
| OpenAPI, Health, Rate limiting, OTel, Testing | the `api` app over `users`/`posts` |
| Storage | the `audio` slice's uploads (`demo/crates/features/src/audio`) |

## F. Facts — the page against the code

A page that reads well and does not run is a defect, and review is what catches it: the author
checks what a page states against the code before it ships. These are the classes that shipped
wrong, each filed by a reader following a page verbatim — check them on sight:

- **A snippet that would not compile.** Every decorator it applies is imported, unless the block
  uses `prelude::*`; a type implementing a Layer sub-trait carries `#[derive(Layer)]` or an
  `impl Layer for T`; a `type Exception = E` a route returns implements `ToProblem` (or
  `ResponseError`, for an answer that is no problem document); a trait is abridged, never given a
  method it lacks; `#[authorize(Action, bind = Service)]` takes the action first; a queue is named
  by its `Queue` type on both sides; a handler never `?`s a `CrudService` read, whose `RepoError`
  converts into no edge's error; a `?` on an `anyhow` error or a bare `StatusCode` never sits in
  a body answering `HttpError` (`.opaque()?`, `HttpError::from_status`). An upgrade guide's `diff`
  holds its changed lines alone, and an import only where the import is what moved.
- **An excerpt that drifted.** A `(from the demo)` title names a file that exists, and every line
  not elided with `// …` is in it, in order.
- **An install line that installs the wrong thing.** A pin is the workspace's `major.minor`; a
  `cargo add` line and the `[dependencies]` block beside it say the same thing; a capability's
  crate README installs the umbrella with the feature, and its page with the one § B gives its
  install line.
- **A table claiming to be complete.** A `## Configuration` table lists every variable of its
  namespace, and names the profile when a field is a `Surface`.
- **A command's table whose rows group.** A table saying what each command of a family writes
  has one row per command, never one for several or for `any`: what every member shares is the
  sentence above it, and what an input changes is a column of its own.
- **A figure.** A count the landing or `/why/` states is one the repo still holds.
- **A door of the landing.** A door is a link to a page of this site in the landing's hero or
  bands, written in `index.mdx`, body or frontmatter, or in a component drawing either
  (`Hero.astro`, `Capabilities.astro`). Its words are its own text and, where it ends a
  paragraph, that paragraph, and its `href` is read first. Ending on a heading, the words name
  only what stands under that heading (`TLS everywhere`, `The architecture`). Ending on none,
  they name only what that route holds, the page and those under it (`HTTP`, `Batteries
  included`), but
  a card (an `rs-cap` link) whose name is no page's title names several pages and opens the
  first (`Queue & Schedule`). The build reads no words: a change moving text to another route or
  heading rereads each door naming it.
- **A variable named for one deployment.** `NESTRS_ENV_PREFIX` renames every variable, so prose
  and a code comment write `<PREFIX>_SEAORM__URL`, inside backticks (bare, MDX reads a tag); a
  shell or `.env` block a reader copies, and output a binary prints, keep the default `NESTRS_`;
  Rust builds a name (`var_name("seaorm", "URL")`). `NESTRS_ENV_PREFIX` and
  `NESTRS_NO_BOOTSTRAP` keep their names everywhere, and so do `RUST_LOG` and the
  OpenTelemetry specification's `OTEL_*`, which belong to the ecosystem.
- **A pin said to be overlaid by its variables.** A `for_root` pin is a base the process's
  variables overlay, never a `.env` file's: a page says so in those words and links
  `/configuration/#the-dual-path-rule`, and a pin naming part of a config says where every other
  row of its table comes from, never some of them. A table's cell says it as prose does, whatever
  verb it used (`reads its own variables over its own base`). Where that table holds a row the boot
  refuses unset, `required` or `required beside one` (a row another import requires), the paragraph
  at the snippet says it, whatever the page says elsewhere: the boot fails on such a row a `.env`
  file alone names. A row is refused unset when a composition the page shows fails the boot without
  it, whatever its `Default` cell reads; an optional row with no default is not.
- **A `.env` fence under the page's own pin.** What a reader wires is the page's opener and its
  `## Wire it in`. Where the first fence there setting a module's config is a `for_root` pinning
  it, the page is read under that pin, and no fence titled for a `.env` file sets a variable of
  that namespace: the app the reader wired no longer reads it there. The variable is shown as the
  pin's field, or set on the process, written as a command
  (`<PREFIX>_STATIC_FILES__PATH=/app nestrs run dev api`, the fence keeping `NESTRS_`). Where a
  `.env` line or a bare import comes first, the module's own or that of what brings it, a pin
  further down is an alternative, and the class above holds it. A `for_root` taking a
  declaration alone pins no config (`Embedded::of::<T>()`, `McpAccess::Public`, a scope list).

Internal links and their anchors are the build's: `starlight-links-validator` fails it on one that
does not resolve. A route that moved gets an entry in `src/redirects/<section>.json`, the table
named for its old route's first segment; a table is a file of that folder itself so named, and
`nestrs docs` reads the same files (`tablesIn`, `docs/src/redirects.mjs`). The Docs job fails
when a page a released line serves is neither served nor redirected by the next line. An entry
answers a bookmark and decides no link: a page linking a moved route is re-pointed to the page
holding all its text names, a card's name and description read together, and a table's cell to
what the column over it names, whatever the cell's old text said.

## G. The order inside a page

What a reader needs to ship the common case comes first — `Install`, `Wire it in`, `Run it`, the
first tasks — then the options, the operations and the extension seams, in that order, on the
same page. No page and no index draws a Basics list and an All options list: the order is the
tiering. A T-INDEX lists its pages once, in sidebar order.

## H. The menu — two levels, the reader's section open, no name said twice

**The sidebar is one row per section, with the reader's own open** (`src/components/Sidebar.astro`).
Four rules shape it:

- **Two levels**: a row of the menu is a group, never a page, and its items are pages. An item is
  one thing — a page named by `slug`, or a folder autogenerated — never both, never a `label`
  over a folder, and never a `link` either, since nothing holds a `link` to a page. A folder a
  group autogenerates holds pages and no folder of pages; a subject that outgrows its folder
  takes a folder of its own, named in a group (`redis-queue/` beside `queue/`).
- **At most twelve groups**: a new folder gets an `autogenerate` item in an existing group,
  never a group of its own.
- **Two pages a group at least**: a group of one page is a heading over a lone item, so a
  capability written on one page joins the group of what its reader does, beside its siblings.
- **Every page linked once**, the error page `404` aside: in a folder a group autogenerates, or
  named by `slug` in the group of what its reader does (the root pages). A page sets no
  `sidebar.hidden`.

`docs/src/menu.mjs` holds the four, `menuIn` on the config as written and `menuOn` on the menu
Starlight renders, on every page; their doc comments, and `pageIds`' (`docs/src/pages.mjs`), list
what each refuses.

The groups, and what each gathers:

| Group | Gathers |
|---|---|
| Start here | the orientation: the landing, what's new, why, the batteries, benchmarks, coming from NestJS and from Laravel, getting started, the Publish demo, semver, the upgrade guides |
| Tutorial | the path that builds a `posts` feature end to end |
| Fundamentals | the kernel's concepts, guards and pipes, architecture and naming, configuration, testing |
| Serving clients | what a client reaches on the HTTP port: the HTTP edge, its OpenAPI document and typed clients, static files, the GraphQL, WebSocket and MCP edges, the language each answer is in, and the country a client is in |
| Data | SeaORM, the database, the Valkey connection, file storage |
| Security | the overview, its recipes and threat model, authentication, authorization, the three OAuth 2.0 roles, social login, encryption |
| Background work | the queue, the queue on Valkey, mail, the schedule, the schedule on Valkey, the schedule on Postgres, events |
| Operations | logging, OpenTelemetry, Server-Timing, health, rate limiting and its Valkey store, calls to another service and their resilience |
| Reference | the CLI, the decorators, the glossary, extending |

**The next page joins the group of what its reader does with it**: a capability's folder is
autogenerated into that group, a thirteenth group is refused by `menuIn`, and a group of one page
by `menuOn`. Between the two neighbours, what a client reaches on the HTTP port joins Serving
clients, and work no client waits for joins Background work.

**A label is read away from its header** — alone in the pagination under every page, at the end
of the breadcrumb, in a search result. Two rules follow, and both are absolute.

- **No item repeats its group's label.** A section's index would otherwise say the section's
  name directly under the section's name — `Security › Security`. When the group is named
  after the section, its index is labelled **`Overview`**, which is what the design draws and
  what the reader is actually being offered. Where the group is *broader* than its index the
  index keeps its own name, because there it carries information the header does not:
  `Serving clients › GraphQL`, `Data › Database`, `Background work › Queue`,
  `Operations › OpenTelemetry`.
- **No two items share a label.** A short label is legible only under its header, and the
  pagination prints it without one. A `Configuration` page under Data, beside the
  `Configuration` page of Fundamentals, would be two pages wearing one word. The page's own
  qualified `title` is the fix: `Database configuration`. A short `sidebar.label` is for a
  name nothing else in the menu claims.

**A page has one navigation name, and the breadcrumb uses it too.** The trail is read out of the
hydrated sidebar, so its last segment is the page's menu label rather than its `title`. They
differ on the index of a group named after its section — the title is the section's name, the
label is `Overview` — and taking the title printed the section twice in a row:
`Security / Security`, which is the same defect the menu had, one component further along. The
`title` stays what the `<h1>` and the search index show.

The group labels live in `astro.config.mjs` and the item labels in frontmatter; review checks
the labels by reading the built menu and the built breadcrumbs — `dist/**` carries both.

## I. Versions — a page documents its branch

**A page documents the line of the branch it is committed on.** The latest release is served at
the bare URL (`/getting-started/`), an older major under its name (`/7.x/getting-started/` once
8.x is out), and `main`, the unreleased line, under `/main/`.

- A page states no version of its own, but in its title where the page is about a release
  (`whats-new`, `upgrading`).
- No "since" or "new in" note in prose: the line a reader picked already says it.
- A link is root-absolute and names no line (`/queue/`, never
  `/main/queue/`), and no page links another line: the banner, the select and the
  canonical link are the site's.

The mechanics are in `.claude/rules/docs.md`, *A page's version is its branch*.
