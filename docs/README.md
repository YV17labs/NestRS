# NestRS documentation site

The public documentation — [nestrs.dev](https://nestrs.dev) — built with
[Astro](https://astro.build) 7 + [Starlight](https://starlight.astro.build).
Source lives next to the code so a PR that changes an API can update the doc in
the same commit.

## Run locally

Requires **Node.js 22.12 or newer** — Astro 7's own floor, and what
`package.json`'s `engines` declares. CI and the devcontainer both run **Node 24**
(the active LTS), pinned in `.github/workflows/docs.yml` and
`.devcontainer/Dockerfile`; that is the version a build is proven against.

```bash
cd docs
npm install
npm run dev        # → http://localhost:4321
npm test           # the site's unit tests, docs/src/build.test.mjs's builds included
npm run build      # the static site under docs/dist/, its links checked
```

`npm run build` produces a fully static tree (HTML, CSS, minimal JS, a static
search index, and the `llms.txt` family). `npm run preview` serves it.

## What lives where

| Path | What it is |
|---|---|
| `src/content/docs/` | every page — one directory per section |
| `STYLE.md` | **the law** for docs prose and structure; read it before editing a page |
| `templates/` | the five skeletons `STYLE.md` §B names — T-CONCEPT, T-INDEX, T-TUTORIAL, T-RECIPE, T-SINGLE |
| `src/components/Sidebar.astro` | the menu: two levels, one row per section, the reader's own section open |
| `src/redirects.json` | one entry per route a release served and that moved, old route to live route, each written `/like/this/`; `nestrs docs` follows it offline, and no page stands at a redirected route |
| `src/base.mjs` | a page's URLs under the build's base, and the build's check on them |
| `src/lines.mjs` | the documented lines one build sees |
| `src/faults.mjs` | the check that every page of a versioned build carries its line |
| `src/run.mjs` | what one Docs run builds |

## Editorial rules

`STYLE.md` is the single source of truth; these three are the ones a session gets
wrong first.

1. **Never repeat — link.** Every concept has exactly one canonical page. Other
   pages get one sentence and a link.
2. **Every code example must compile, and every one says which file it is.**
   Every path is workspace-shaped, because that is what `nestrs new` produces
   by default: `crates/features/src/<module>/<role>.rs` for feature code,
   `apps/<app>/src/…` for composition. No page mixes in the `--standalone`
   `src/…` shape. A block quoting the demo says so in words —
   `(from the demo)`, `(from the demo, abridged)` — and that marker, not the
   path, is what makes it an excerpt, which the author keeps line for line.
   §F lists what to check, each class filed against a shipped release by a
   reader following a page verbatim.
3. **A "Why this design" subsection on every non-trivial concept.** NestRS's
   value is in the *decisions* — make them legible.

## Sections

**The menu is two deep and never three**: a group is a section, its items are
that section's pages. Eighteen doors, read as a path — and the CLI and the
tutorial follow the orientation because the fastest way into the framework is
to build something.

```
Start here      index, whats-new, why, why-not-axum, benchmarks,
                coming-from-nestjs/, getting-started, publish, semver, upgrading
CLI             cli/
Tutorial        build a posts feature end to end
Fundamentals    architecture, fundamentals/
Configuration   configuration/
HTTP            http/, openapi
GraphQL         graphql/
WebSockets      websockets/
MCP             mcp/
Data            database/, storage
Security        overview, two guides, threat-model
Authentication  security/authentication/
Authorization   security/authorization/
Background work queue/, schedule, events
Testing         testing/
Operations      opentelemetry/, server-timing, health/, rate-limiting
Extending NestRS extending/
Reference       packages, decorators, glossary
```

A group whose pages are one directory is `autogenerate`d from each page's
frontmatter `sidebar.order`, so adding a page touches no config. A group
gathering several directories lists them in reading order, and `Security` names
its four pages by slug — autogenerating it would nest `authentication/` under it,
which is the third level again.

A section of **five or more non-index pages** presents two lists — **Basics**
then **All options** — in its index's "In this section" list. That split is
*not* a menu level: it is a reading of one section, offered where the reader of
that section already is. `tutorial/` is exempt at any size: its pages are steps
1..n, so a tier boundary mid-sequence would claim something false. `STYLE.md`
§G is the norm.

## Deploying

GitHub Pages, from [`.github/workflows/docs.yml`](../.github/workflows/docs.yml),
whose header says what starts a run and what deploys. Each documented line is
built from its own branch, `main` and each `release/<major>.x` holding the
site's shell (`docs/src/run.mjs`), and the builds
are joined into one site: the latest release at `/`, every other line under its
name (`/main/`, and `/7.x/` once 8.x is out). A pull request touching `docs/**`
builds every line the same way and deploys nothing.

| Variable | What it sets |
|---|---|
| `ASTRO_SITE` | the origin absolute URLs and the sitemap name; `https://nestrs.dev` by default |
| `ASTRO_BASE` | the path the build is served under; `/` by default |
| `DOCS_LINE` | the line this tree is built as (`main`, `7.x`); unset, the build is one tree's, with no select and no banner |
| `DOCS_LINES` | every documented line, space-separated: it names `DOCS_LINE` and a released line, and `ASTRO_BASE` is `DOCS_LINE`'s path |
| `DOCS_BUILT` | the folder holding the lines built so far, one folder each, off which the select, the banner and the canonical link read whether a line serves a page; unset, every line is taken to serve it |

To check a versioned build locally, from `docs/`:

```bash
npm run build                                                         # one tree, at /
ASTRO_BASE=/main/ npm run build                                       # the rehearsal: this tree under main's path
ASTRO_BASE=/main/ DOCS_LINE=main DOCS_LINES='7.x main' npm run build  # main as a line, select and banner included
```

A build stops on a URL that names no file it serves ([`src/base.mjs`](src/base.mjs)),
on a home whose social image or JSON-LD names another build
([`src/brand.mjs`](src/brand.mjs)) and, as a line, on a page without its select
or banner ([`src/faults.mjs`](src/faults.mjs)).

The output is a plain static tree, so publishing it anywhere else is
`npm ci && npm run build` from `docs/` and serving `docs/dist/` — set
`ASTRO_SITE`/`ASTRO_BASE` to match the host, or absolute URLs and the sitemap
will point at nestrs.dev.
