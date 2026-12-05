# A line's docs are its branch

On 2026-12-03 the owner accepted docs that say their version (the roadmap's
item 13): a developer on a release reads that release's docs at the bare URL,
the unreleased line is readable under its own path behind a banner, and the
site's build stays the docs' one check.

**A line's docs are its branch**: `main`, the unreleased line, and
`release/<major>.x`, created at the major's first tag. The latest release is
the highest major, served at the bare URL; every other line is served under its
name, read off the branch (`/main/`, `/7.x/` once `release/8.x` exists). Each
line is built from its own tree with its own lockfile, and the builds are joined
into the one artifact GitHub Pages takes. The lines are read off the remote's
branches when a run starts (`docs/src/run.mjs`), never committed: `main`, and
each `release/<major>.x` whose head holds the site's shell. A release branch
cut from a release older than the shell is patched and never built, until the
shell reaches it; the branch a run is for is a line whatever the remote holds,
the run itself being the shell. So `release/7.x`, on the remote at `v7.0.0`
since 2026-12-04, became a line by a pull request like any change, and a branch
for a major the site never documented stops no deploy. Toward an
older line, whether a page exists is read from that line's build; toward a newer
one it is taken as served, and the Docs job holds it: it fails when a page a
line serves is neither served nor redirected by the next. The banner is
Starlight's `Banner`, fed by route data (`docs/src/routeData.ts`).

## URLs follow the base

A page writes a URL as served at `/` and never writes a line's name. Adding the
base is what Astro asks of an author, and `docs/src/base.mjs` does it once,
through the extension points Astro and Starlight document (a rehype plugin, the
route middleware, an integration's `astro:build:done`): no workaround under
`docs-vendor-first.md`. Two holders read one closed list, `URL_ATTRIBUTES`:
`rehypeBase` rewrites it and `straysOf` checks it. What a URL is (`rooted`) and
what neither holder reads, with how an author writes each, are in their doc
comments, `rehypeBase`'s for the second.

The list is closed because "every URL" has no end. Nine review rounds each held
it to one more form no page writes — a `.md` page's raw HTML, CSS `url()`, a
refresh pragma, `srcset` candidates, character references, raw text elements —
on a tree of 226 `.mdx` pages and one `.md` page with no body. Each form came
with its own grammar, and each grammar was wrong somewhere in the next round.

The check asks whether a URL names a file the build serves, never whether it
starts with the base: a URL left outside the base names the latest release's
file, one written with the base twice names nothing. Whoever writes a URL puts
it under the base once. The one opening is an element saying its URLs lead to
the latest release, `rel="latest-version"` (RFC 5829), read as one word of
`rel`; the banner writes it. A redirect page is held by the `<a href>` Astro
writes beside its refresh pragma.

**Refused:**

- **A grammar per attribute** (`srcset`, `ping`, CSS, the refresh steps):
  written here, and wrong in each round.
- **Rewriting the HTML of a `.md` page**: right only where the page rehype-raw
  builds holds it as a URL. A build off `/` stops on it and names it instead.
- **A URL reading of our own** in place of one string test: a leading space, a
  `\` and `https:/x/` each read differently in it and in a browser.
- **An idempotent `withBase`**: it would take `/main/x/` as already under
  `/main/`, which is also how page `main/x` is written.
- **A prefix test** in the check, and **a scan of every attribute value**:
  `data-code` holds code.
- **A scan of start tags** in place of the HTML parser.
- **rehype-raw**, as a dependency of `docs/` or ahead of the site's plugins.

**Taken:** `docs/` reads a built page with parse5, the HTML Standard's parser,
already resolved in its lockfile.

## Canonical

A page of another line names the latest release's same page canonical when the
latest serves it, and `og:url` follows the canonical link, because Starlight
writes both from one URL. The JSON-LD ships on the site's one home alone, and
each build's home names its own social image and its own URL in its JSON-LD
(`homeFaultsOf`, `docs/src/brand.mjs`).

## The select

Starlight's `Select`, beside the wordmark: the slot Starlight shows at every
width and on every page.

**Refused:** the `SocialIcons` slot, hidden below 50rem, where a splash page has
no mobile menu; a second copy in the footer; a `Header` override; a client-side
probe of which lines serve a page.

## 2026-12-05 — the shell reaches every line

The owner accepted that a change to the site's shell, made on `main`, reaches
each `release/<major>.x` holding a shell, by `git cherry-pick -x` in the same
round, though a line takes no feature. A deploy is joined by the shell of the
branch it runs from: a shell one line lacks undoes, at that line's next push,
what another deployed — `/7.x/<page>` would appear and vanish by turns.

**Refused:** the shell kept on `main` alone, which leaves the join to whichever
branch pushed last.

## Every page

What a component renders is read on every page by the line's own build
(`faultsOf`, `docs/src/faults.mjs`). What the route middleware or the config
writes from a page's id is proved by unit tests over ids, and on one home by the
job. `faults.mjs` exists apart from `lines.mjs` because `run.mjs` loads
`lines.mjs` before `npm ci`: `lines.mjs` imports Node alone.

## The job's lines

One grammar, `lineOf` (`docs/src/lines.mjs`), reads a line off a branch; a
branch it does not hold is skipped. `docs/src/run.mjs` is what the job runs.

## Queueing and triggers

A run enters `docs-site` only when it deploys, because GitHub keeps one waiting
run per group and cancels the one it replaces. `deploys` is read off the group
through a YAML alias, so no second predicate exists. A deploying run from a
branch that is no line's builds every line from its head. `create` and `delete`
are triggers, gated to `release/*.x`, since a release branch created or deleted
changes which lines the site holds.

**Refused:** a clock (`ci-on-change.md`); a push without `paths`; a second
workflow; a hand-run step after cutting a major.

## Rehearsal

The tree under test is built once more under the path its line takes once a
newer major is the latest (`runOf`), on a site no page names, while that line is
served at `/`: a URL that does not follow the base, or the site, shows there
first.

**Refused:** every line built twice; an invented newer major.

## Refused, for the line model

- Snapshot folders on `main`, what `starlight-versions` does.
- One shell rendering every line's pages.
- A tag as the source: a corrected sentence reaches a line's readers with a
  push, no release.
- A branch per minor, and `release/<x.y>` named ahead of a release
  (`semver.md`, 2026-11-26).
- An alias segment (`latest`, `next`, `v7`).
- A committed list of versions.
- Redirects from the bare URLs of unreleased pages: they answer 404 until a
  release holds them.
- `noindex` on a line that is not the latest.

## Limits

Each with what closes it.

- **No `astro build` ran while this was built.** The owner runs, in `docs/` on
  `main`'s head: `npm ci`, then `npm run build`,
  `ASTRO_BASE=/main/ npm run build` and
  `ASTRO_BASE=/main/ DOCS_LINE=main DOCS_LINES='7.x main' npm run build`; on
  `release/7.x`: `npm ci`, `npm run build`, `ASTRO_BASE=/7.x/ npm run build`
  and `DOCS_LINE=7.x DOCS_LINES='7.x main' npm run build`. A URL or a page the
  first build names is a fault to fix.
- **A form the list leaves out is neither moved nor checked**: written
  root-absolute on a line off `/`, it reads the latest release's file. No page
  writes one. Closing a form takes its row and its grammar back, from the
  branch's history.
- **The HTML of a `.md` page is not rewritten**: a build off `/` stops on it.
  The one `.md` page, `404.md`, has no body.
- **The header was not looked at in a browser** at 320px and 390px.
- **Nothing local runs GitHub's concurrency or its `create` and `delete`
  events.** The group's first proof is the first deploy from a release branch,
  once the `github-pages` environment allows `release/*.x`; `create`'s is the
  next release branch created, `release/7.x` having reached the remote under
  the workflow before this one.
- **Until a `release/<major>.x` holding the shell is on the remote, `main` is
  served alone at `/`**, and every `/main/` URL answers 404, each link
  `changelog/unreleased.md` writes among them. A release branch that takes the
  shell before `main` holds this model is built with `main`'s older head, which
  names no latest release canonical: the join fails and nothing deploys until
  `main`'s own push. Closing: `main` first, then the shell onto `release/7.x`
  at once.
- **Whether a release branch holds the shell is read by the workflow's step,
  which no test runs**; `runOf`'s part, the run's own line, is tested.
- **A line's sitemap lists that line's URLs**, which name the latest release
  canonical. Closing: no sitemap on any line but the latest.
- **A correction made to a released page on `main` before its line's branch
  existed is not on that branch.** Closing, for 7.0:
  `git diff v7.0.0..main -- docs/src/content/docs`, hunk by hunk.
- **A fix to the stylesheet made on `main` is not on a released line**: each
  line paints with its own branch's `custom.css`, no part of the shell that
  reaches every line (`manifests-ci.md`, *Release*). `release/7.x` keeps the
  title against an older major's banner, shown from the day `release/8.x`
  exists. Closing, before that branch is cut: an issue on the line, then
  `git diff origin/release/7.x origin/main -- docs/src/styles`, each fix
  carried by `git cherry-pick -x` on a branch off `origin/release/7.x`.
- **The tree under test is built twice** until a release branch is a
  documented line, then only on runs from the latest release's branch.
- **`/7.x/<page>` does not exist while 7.x is the latest.** Closing: redirect
  entries generated for the latest line.
- **A crate's README and rustdoc link nestrs.dev's bare URL**: until their
  release they name pages only `/main/` serves (the resilience pages, on the
  day this was written), and once a newer major is the latest, that major's
  page. Closing: a link per crate version, written when the crate is published.
- **"Last updated" shows the head commit's date on every page**, on every line:
  the job clones at depth 1. Closing: full-depth fetches.
- **A page's own `banner` frontmatter is replaced** on a line that is not the
  latest; no page declares one.
- **No request was run against GitHub Pages** for a `%2F`, `%5C` or `%25` URL;
  the check's reading rests on RFC 3986 and on `RequestPath`. A file of
  `docs/public/` whose name holds `\` cannot be linked through `%5C`; an escaped
  control character other than NUL is asked of the file system; `writtenIn`
  given a `\`-separated climbing path on Windows is not refused, and no caller
  passes one.
- **`astro dev` runs no check**: the checks are a build's.
