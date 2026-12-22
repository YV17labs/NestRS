# A docs page shows an example per idea

The owner said yes on 2026-12-03 to rewriting nestrs.dev so a reader meets code
before prose: every idea a page states comes with the example that shows it, and
a capability is one page a reader reads top to bottom (`docs/STYLE.md`, goal
rule 2 and § D.1).

**The measure that decided it**, taken on 2026-12-14: 227 pages held 315,000
words of prose in 1,067 code blocks, 295 words between two blocks, where the
documentation we hold as the readability bar spends 81. A reader crossed three
screens of prose for each example, and the queue alone was sixteen pages a
reader had to join back together. The queue is rewritten first, as the
example the other sections follow: one page per capability feature —
`/queue/`, `/redis-queue/`, `/redis/` — and `/queue/writing-a-driver/` for the
seam.

## What it sets

- **Page types**, each a skeleton in `docs/templates/`: a capability page
  (T-CAPABILITY), a driver's (T-DRIVER), a concept (T-CONCEPT), a section index
  (T-INDEX), a tutorial step and a recipe. A capability page is named for the
  feature a developer types after `--features`, so the slug is read off the
  manifest, never chosen (`docs-page-is-its-path.md`).
- **At most twelve menu groups, each of two pages or more**, read off what the
  reader is doing (Start here, Tutorial, Fundamentals, Serving clients, Data,
  Security, Background work, Operations, Reference); a new page joins one, never
  a group of its own. `menuIn` and `menuOn` hold the shape
  (`docs-menu-is-read-as-rendered.md`).

## What it retired

- **The page budget** (STYLE § D.1: about 250–300 lines, one question, three
  Asides): it measured length, not density, so a page kept under it by moving
  its examples to a sibling page, and the queue split into sixteen. The
  example budget replaces it; the Aside cap stays.
- **The two tiers** (STYLE § G, *Basics* above *All options* in a section's
  index): each index drew a boundary a reader had to learn, and a capability
  on one page has no boundary to draw. § G now orders the inside of a page.
- **Histories moved here from STYLE**, so the style guide states rules only:
  - *Section order*: `Run it` sat above `Wire it in` and no page followed it —
    you cannot run what is not mounted — so the order moved to what the pages
    did.
  - *Provenance*: a fence title's prefix once was the claim that it came from
    the demo, so one string meant the reader's layout and our provenance;
    promoting every illustration to the long prefix reported 135 violations on
    47 pages, and the `(from the demo)` marker was kept for the claim alone.
  - *Cautions*: a caution stays beside the snippet it warns about (fifty-one
    of them, nearly all anchored so); `Limits` holds only what has no single
    anchor.

## Refused

- **A "Digging deeper" group**: a label that refuses nothing fills forever
  (`naming.md`, *Say what it refuses*).
- **A "Communication" group** before any page exists to fill it.
- **A "Testing" group** of one page: testing joins Fundamentals.
- **A page of its own for federation, for the subscription socket or for the query
  limits**: each is read by the resolver's author, on the one feature `graphql`,
  and a page is split by reader, never by size (STYLE § B).
- **A committed counting script, or a build check on density**: words per block
  is a reading of a page, not a fact the code owes. STYLE is held by review
  (`AGENTS.md`, *How a rule is held*).

## Left out

- Each section is rewritten by a change of its own; one whose change has not
  landed still reads at the old density, and its index may draw a *Basics* and
  an *All options* list until then.
- No test reads a page against STYLE: the example budget, the heading shapes
  and the page types are held by review alone.

## 2026-12-15 — the database section

Twenty-two pages became four, split by feature and by reader: `/seaorm/` the
vendor a developer writes entities, services and CRUD on, `/database/` the port
whose unit of work every edge shares, `/database/writing-a-driver/` for whoever
writes a driver, as the queue's, and `/database/migrations/` a recipe, since
migrating and seeding cross the CLI, the queue's outbox and the schedule's
claims.

**The gates it was written to**, in prose words per fenced block: 110 on
`/seaorm/`, 120 on `/database/` and on the driver's page, 100 on the recipe, 110
over the four. The two at 120 state a contract, where a table of rules stands
for an example more often.

**Refused:**

- **One page for both features**: they are two features and two readers, since a
  driver's author types `database` and an app's developer `seaorm`, and
  `/database/` would then name its vendor on every line.
- **Topic pages kept under `database/`** (errors, pagination, health): that
  splits a capability by size, which STYLE § B refuses.
- **`#[dataloader]` moved to `graphql/`**: its loaders run through `Repo`, under
  the ability the entity's page explains.
- **A JSON answer block for the partial GraphQL mutation**: the suite pins
  `data` and the error's path, not a whole answer, and STYLE § D.2 refuses
  invented evidence.
- **`/database/` installing `database`**: the port ships no binding, so the
  page's `Wire it in` would not compile on its own install line. It installs
  `seaorm`, as `/queue/` installs `redis-queue`, and STYLE § B states the
  case; the crate's README and `/database/writing-a-driver/` install `database`
  without `seaorm`.

**What comes after it**: the examples are still SeaORM's grammar. The ORM of our
own (`ROADMAP.md`, item 11) rewrites them once and renames `/seaorm/`; it then
edits the destinations of `docs/src/redirects/database.json` in place, so an old
route still arrives in one hop.

## 2026-12-15 — the fundamentals section

Thirty-one pages became fourteen: ten under `/fundamentals/`, the kernel's
concepts, and four capability pages.

- **`/guards/`, `/pipes/`, `/reqwest/` and `/resilience/` left `/fundamentals/`**:
  each is a feature a developer types after `--features`, and a capability's page
  is named for it (`rules/docs.md`). Interceptors and exception filters stayed,
  since no feature names them.
- **Shutdown stays apart from the lifecycle** for its other reader, the operator
  sizing a grace period.
- **Guards and pipes sit under Fundamentals**, beside the other layers;
  `/reqwest/` and `/resilience/` under Operations, where a service is run against
  the ones it calls.

**The gates it was written to**: at most 100 words of prose per fenced block on
each page, tables apart, and under 110 over the section, tables counted. The
section went from 283 words per block to 104, over 140 blocks and then 189; the
densest page is `/fundamentals/execution-context/`, at 99.8.

**Refused:**

- **Six resilience pages kept**: one capability read by one developer, which
  STYLE § B splits by reader, never by size.
- **A `/fundamentals/guards/` slug for a feature**: a section's word before a
  feature's name is a second place to look for it.
- **Guards under Security**: authn and authz are that group's, a guard is the
  kernel's layer and gates anything.
- **A `Run it` section on a capability the demo does not run**: its output would
  be invented evidence.
- **A fence with no test behind its calls, to reach the density**: a page over
  the gate is cut, never padded.

## 2026-12-15 — the testing page holds the harness, and indexes each page's Testing

Nine pages became one. `/testing/` is the capability page of the `testing`
feature: it documents the harness once, an item's one home being the rule of
`docs/STYLE.md` § A, and a capability page's `Testing` shows the test of that
capability and links it. `/testing/` closes its own sections on `Testing a capability`, one
row per capability page, the fragment `#testing` on a row once the page holds the
section. Every removed `/testing/` route redirects to `/testing/`.

**Refused:**

- **The index under the controlled heading `Testing`**: on the page titled
  Testing the heading says nothing (`/testing/#testing`).
- **A harness method documented on the capability that uses it**
  (`ephemeral_database` on the database's page, `bearer` on authentication's):
  several capabilities use each, so the method would have several homes.
- **A redirect from a removed testing route to another section's page**:
  `redirectsIn` refuses a chain the day that section moves the page.
- **A fragment in a link into a section still being rewritten**: the links
  validator follows a redirect for a page, never for a heading.
- **A T-INDEX page of cards**: the `testing` feature is a capability a developer
  installs, with tasks of its own.
- **The policy tests moved into security's pages by this change**: that section
  is rewritten whole by a change of its own.

**Left out, each with what closes it:**

- The policy tests and the four refusals stay on `/testing/` until
  authorization's page holds its `Testing`.
- A row without `#testing` gains it in the change giving its page the section.
- No page shows a test using `LogCapture`, `printed`, `wait_until`, `wait_for`,
  `url_on`, `url_as`, `url_at`, `TestForm`, `nest_rs::testing::mcp` or `WsSocket`:
  docs.rs holds them until a capability page's test needs one.

## 2026-12-15 — the security section

Thirty pages became fourteen: one page per feature a developer types after
`--features` — `/authn/`, `/authz/`, `/oauth-client/`, `/oauth-server/`,
`/oauth-resource/`, `/social/` — with `/authn/writing-a-strategy/` and
`/social/writing-a-provider/` for the seams, and `/security/` for what no
feature names: the overview (T-INDEX), three recipes (T-RECIPE: add-login,
split-deployment, external-identity-provider) and two concept pages
(T-CONCEPT: multi-tenant-saas, threat-model).

- **A group whose capabilities each take a folder keeps one folder for what no
  feature names**, autogenerated like the others: `security/` holds no
  sub-folder, so its pages need no slug in the config.
- **A heading another section links by fragment is kept verbatim** on the page
  its redirect lands on, so a link rewritten to the new page keeps its
  fragment.
- **Of the links pages outside the section held on main, five open another
  page than their redirect's** (STYLE § F): the landing's Authentication card
  opens `/security/`, whose list opens every capability its words name;
  /extending/'s `Strategy` and `SocialProvider` rows open the `Writing a ...`
  pages, where the redirects land on `/authn/` and `/social/`; and
  /packages/'s `nest-rs-oauth-server` and `nest-rs-oauth-resource` rows open
  `/oauth-server/` and `/oauth-resource/`, the pages of the crates they name,
  where the redirect lands on `/security/split-deployment/`.

**Refused:**

- **`authentication/` and `authorization/` kept under `security/`**: neither is
  a feature, and a folder of folders is the menu's third level.
- **One `/oauth/` page for the three roles**: `oauth` is a family's word, which
  no crate carries alone, and each role is a feature of its own.
- **The Authentication card opening `/authn/`, its redirect's target**, with
  main's words: the page holds neither OAuth 2.0 nor social login, which the
  words promise.
- **The same door with the words cut to what `/authn/` holds**: the landing
  then names OAuth 2.0 and social login nowhere, which the root README sells.
- **The policy tests copied from `/testing/` into `/authz/#testing`**: an item
  has one home, so the authorization page tests other cases and links them.

**Left out, each with what closes it:**

- `/testing/#testing-a-policy` still holds the policy tests and the four
  refusals: moving them under `/authz/#testing`, and linking them from
  `/testing/`, closes the item the testing entry left.
- The crate READMEs link the 7.x line's routes, which that line still serves:
  the cut numbering the next line points them at the new ones.

## 2026-12-20 — no menu group holds a single page

The owner decided on 2026-12-20 that no menu group holds a single page. It
replaces the twelve groups this decision first set, HTTP, GraphQL, WebSockets
and MCP among them, and its refusal of those three edges under one label, both
since rewritten above. Each edge, compressed to one page by its section's
rewrite, left three groups of one page, a heading over a lone sub-item. A
reader still opens one edge, and now finds it in a group holding its siblings.

**Serving clients** is the group. The set is the menu's group labels, each read
off what the reader is doing; this one is read off the word every standard
behind its pages uses for whoever calls the app, *client* (RFC 9110, RFC 6455,
the GraphQL and MCP specifications), and off the glossary: GraphQL, WebSockets,
MCP and OpenAPI mount on the HTTP transport, as static files do. Its members, in
the menu's order: HTTP, OpenAPI, Typed TypeScript clients, Static files,
GraphQL, WebSockets, MCP; coming: idempotency keys (`ROADMAP.md`, item 5) and
front ends in the workspace (item 18). **The rule placing the next member**: a
capability a client reaches on the HTTP port joins Serving clients, one whose
work no client waits for joins Background work. It refuses the queue, the
schedule and events, which no client waits for, and `/reqwest/`, where the app
is the client.

The `http`, `graphql`, `ws` and `mcp` indexes read by their title in the menu,
the pagination and the breadcrumb, their group no longer being named after them.
`menuOn` holds the count (`docs/src/menu.mjs`).

**Refused:**

- **A group per edge once each is one page**: a heading over a lone item, which
  this entry refuses.
- **Edges, or Client edges**: the closed edge vocabulary holds the queue, the
  schedule and events, and neither `openapi` nor `static-files`.
- **Transports**: the glossary's transports are the HTTP server, the queue
  worker and the scheduler.
- **APIs**: static files are none, and the word already means the Rust surface
  on `/semver/`.
- **HTTP kept as the group's label**: a reader looking for GraphQL does not open
  it, and its index could be neither `HTTP` nor an overview of the group.
- **The refusal written in `menuIn`**: only the rendered menu shows how many
  pages a folder holds (`docs-menu-is-read-as-rendered.md`).

**Left out:**

- Fundamentals and Security stay named after their section, their index labelled
  `Overview`.

## 2026-12-21 — the schedule, events, storage, extending and CLI sections

Seventeen pages became nine: `/schedule/`, `/schedule/writing-a-lock/`,
`/redis-schedule/`, `/seaorm-schedule/`, `/events/`, `/storage/`, `/extending/`,
`/cli/` and `/cli/existing-crate/`.

- **A lock binding's page is named for its feature**, as the queue's is
  (`/redis-schedule/`, `/seaorm-schedule/`), and holds the ACL or grants a test
  reads off it.
- **Extending is one page**, because one reader, the package author, opens it.

## 2026-12-21 — start here, short

Fifteen root and guide pages became fourteen, and the site holds 91 pages.
`/packages/` became `/batteries-included/`, which lists each umbrella feature
once with its page; `/why-not-axum/` joined `/why/`, which says when a bare
router is enough; the NestJS guide is one page; and Laravel has its own, in the
same shape: one controller on both sides, an equivalence table, a section per
habit that changes, what fails.

- **An upgrade guide is numbered H2 steps, one H3 a break**, each a before and
  after with what to search for (`docs/STYLE.md` § B, T-UPGRADE). They replace
  `<Steps>` and its tables: the released changelogs cite a step by its number,
  and a table's row hides the name a reader searches for.
- **Each side of a guide is read at its own release.** Checked against v6.1.0,
  thirteen entries and some seventy rows of the 6.x guide named what only an
  unreleased 7.0 had held: they left.
- **A promise outranks a page's word budget.** The first cut of `/semver/` and
  `/architecture/` met its budget by dropping promises and placing rules. They
  came back, a sentence each. `/architecture/` holds what a reader placing a file
  needs, and says a project's `AGENTS.md` holds the full list.
- **What a coming-from page says of the other framework is read in its docs, at
  its latest release.** NestJS 12.7 and Laravel 13 were, on 2026-12-22.

**The measure**, taken on 2026-12-22: 187,000 words in 1,784 blocks, 105 words
between two blocks, where the first measure read 295.

**What it closes of the entries above**: the testing entry's policy tests and
page-level rows, and the security entry's `#testing-a-policy`. The policy's tests
stand on `/authz/#testing`, and each of the 45 pages holding a `Testing` has its
row.

**Refused:**

- **A page set against axum**: it made `/why/`'s argument twice, and STYLE § D.3
  sets no page against another project.
- **`/packages/` kept beside the batteries**: two lists of one set drift.
- **Naming Laravel Rust, or saying what Laravel lacks**: neither was run.
- **`del=` and `ins=` marks in place of a `diff`**: `nestrs docs` prints the
  source, where they tell a reader nothing.
- **A fence written for the figure, or a script measuring prose**: padding, and
  review holds the rhythm.
- **The four refusals moved to `/authz/`**: a refusal crosses several
  capabilities, so its home is the harness's page.

**Left out, each with what closes it:**

- About fifty untouched pages stay over 110 words a block alone, the threat model
  and the security index first: a change of its own on each.
- An entry's old side is held by the names it searches for, not compiled: a 6.1
  project built entry by entry closes it.

## 2026-12-22 — the decorators and Publish pages

`/decorators/` opens each family on one of its members in use, then keeps a row
for 75 of the 78; `#[resilient]`, `#[config]` and `#[api]`, each alone in its
family, have a paragraph. `/publish/` runs the demo, then installs it with one
command. Every page of nestrs.dev now has the shape.

- **A decorator's refusals stand on the page its row links.** `/decorators/`
  states the rules every decorator shares, and each capability's `What fails if
  you get it wrong` what its own refuse: one list of them all would restate
  fifteen pages, and drift.
- **`/publish/`'s chart commands are rendered, never installed**: each `--set`
  key is one `values.yaml` holds, and `helm template` accepts the command as the
  page prints it, the one `demo/charts/demo/ci/render.sh` renders and both
  READMEs show.
- **The install is one command, and its words are not cut to a budget**: an
  Ingress with no certificate, or no trusted proxy behind it, is a deployment
  that fails after the page called it done.
