---
paths:
  - "docs/src/**"
  - "docs/templates/**"
  - "docs/*.md"
  - "docs/package.json"
  - "docs/package-lock.json"
  - "docs/astro.config.mjs"
  - "crates/*/README.md"
---

# Docs site — STYLE.md is the law

`docs/STYLE.md` is the source of truth for docs prose and structure — **read
it before writing or editing a page**, then start from the matching skeleton
in `docs/templates/` (T-CAPABILITY, T-DRIVER, T-CONCEPT, T-INDEX, T-TUTORIAL,
T-RECIPE). On
prose, `STYLE.md` wins; on code or naming, `AGENTS.md` does. This file holds
only the traps a session hits before it thinks to look.

## What a page owes the code

No script checks a page against the code: the author does, before it ships,
with `STYLE.md` § F as the list of what has shipped wrong. A few tests read a
fact off a page — the Redis ACL lines, the pages `nestrs docs`' tests print,
and the tutorial, whose every page
editing `blog` is replayed by `nest-rs-cli`'s e2e suite: each
`nestrs new` or `nestrs g` line of a `bash` block runs, and each `rust` block
titled with a bare path is the whole file — written when the block marks the
lines the reader changes, otherwise held to what the generator wrote — so an
excerpt there takes a title with words in it.
`framework.yml` lists those pages and runs on a change to one, and a test
that starts reading a page adds it there.
The code wins a disagreement, and the page is fixed in the same commit as the
code it follows.

Every file under `docs/src/content/docs` is compiled into the `nestrs` binary
and packed in its crate, through the `crates/nest-rs-cli/docs` link, so an
asset is kept outside that folder; a page of `nestrs docs` is an `.md` or
`.mdx` file whose path is lowercase ASCII letters, digits and `-`, named by that
path. A page whose slug is `upgrading` or starts `upgrading-` is an upgrade
guide, which `nestrs docs` prints in a project on an earlier line: it says
which line each thing it shows belongs to, before and after, no other page takes
that prefix, and the page a cut renames for its number keeps it. A guide at
another path (`queue/upgrading`) is refused there like any page, though
`upgrading` links to it.

- **A capability's crate README spells `cargo add nest-rs --features <x>`, and
  its page's `## Install` the line `STYLE.md` § B gives it**, which on a port's
  page may be its driver's (`/database/` installs `seaorm`); every unit of
  work, span target and capability is named on some page.
- **A `nest_rs::…` or `nest_rs_<crate>::…` path a page or a crate README names
  resolves to a public item**; a sentence about a private module names its
  file (`crates/<crate>/src/<module>.rs`) instead.
- **A datastore key a page spells is one the code declares.**
- **The `/architecture/` page agrees with the role tables and the reserved
  vocabulary of the shipped `architecture.md`.**
- **A capability is a feature a developer can type after `--features`**, not a
  crate, and its page is named for that feature (`/redis-queue/`).

## A page's version is its branch

A page documents the line of the branch it is committed on
(`decisions/docs-line-per-branch.md`): unreleased work is written on `main` and
reaches the bare URL when a release branch holds it, and a correction to a
released page is made on its `release/<major>.x` and reaches `main` by
`git cherry-pick -x` (`manifests-ci.md`, *Release*); a change to the site
itself, wherever it is made, reaches every documented line (same section). That push reaches
nestrs.dev at once, but where the line's `nest-rs-cli` ships `nestrs docs` it
compiles the page in (`decisions/docs-ship-in-the-cli.md`) and prints the old
text until a patch ships it: a page correction on such a `release/<major>.x`
is a fix of that line like any other, and the report proposes the patch to the
owner, who tags it. A page writes a link
root-absolute with no line's name in it, and never links another line; the
banner, the select and the canonical link are the site's (`docs/src/lines.mjs`),
never a page's.

## The stack follows its vendor

Astro, Starlight and their plugins are upgraded through the vendor's tool
(`npx @astrojs/upgrade`), what their release notes or deprecations ask is
changed in that upgrade, a release they say to hold is held, and nothing they
did not ask for is done — no `overrides`, forced fix, downgrade or workaround
(`decisions/docs-vendor-first.md`). `docs/package.json` names `parse5` because
`docs/src/base.mjs` reads a built page with it: its range moves with Astro's in
the same upgrade, and `npm ls parse5` shows the copies.

## Gotchas no page shows

- **Snippets are hand-written** — there is no extraction from `examples/`. A
  fence title carrying `(from the demo)`, `(from the demo, abridged)` or
  `(from the demo — …)` claims an excerpt: the named demo file exists and every
  line not elided with `// …` appears in it, in order.
  A title without the marker is an illustration and asserts nothing. Titles
  use the developer's workspace shape (`crates/features/…`); GitHub URLs use
  the real repo path (`demo/crates/features/…`), written at `HEAD` —
  `tree/HEAD/<path>` for a folder, `blob/HEAD/<path>` for a file — which the
  site opens at its line's branch (`rehypeRepository`'s doc comment,
  `docs/src/repository.mjs`).
- **A snippet with no counterpart in `demo/` or the owning crate's suite is
  undocumented** (`manifests-ci.md`, *Shipping a capability*).
- **A page writes a root-absolute URL as if the site were served at `/`**, as
  a Markdown link or image or as HTML in an `.mdx` page, and
  `docs/src/base.mjs` puts it under the line's base. A `.astro` component, the
  config or a new frontmatter field passes a URL of its own through `withBase`,
  once, and a prop it receives through untouched. The build stops on a URL
  naming no file it serves, a URL being read as the path a browser asks for
  (`pathUnder`); `rehypeBase`'s doc comment lists what is not read.
- **`npm test` and `npm run build` are the docs' checks**, `Docs / build` on
  every change touching `docs/**`: `npm test` runs the site's unit tests, which
  import parse5 and Astro's Markdown processor and so run after `npm ci`, and
  `npm run build` fails on a dead internal link or anchor
  (`starlight-links-validator`), on a page it would not serve at its file's
  path (`pageIds`, `docs/src/pages.mjs`), on a menu `menuIn` refuses, and on a
  page the rendered menu links nowhere or twice, or renders on a third level,
  or a group it renders with fewer than two pages (`menuOn`; both
  `docs/src/menu.mjs`). A page added outside an autogenerated folder is named
  by `slug` in `docs/astro.config.mjs` in the same commit.
  `Docs / build` runs the tree under test's tests once, builds every
  documented line, builds the tree under test once more under its line's path
  while that line is served at `/`, and checks the joined site. `Docs / deploy` runs on a push to `main` or `release/<major>.x`,
  on a release branch created or deleted, and on a manual run from `main` or a
  `release/*.x` branch: a feature branch's docs never reach nestrs.dev.
- **`docs/package.json` and `docs/package-lock.json` move in one commit**, the
  lockfile's root entry listing exactly the dependencies the manifest declares,
  as `npm install` writes it. `npm ci` refuses a version the two disagree on,
  not a root line the manifest dropped: that line is held by review.
- **`docs/src/lines.mjs` imports Node alone**: the Docs job loads it before
  `npm ci`. A check reading a built page goes in a module importing
  `base.mjs`'s parser (`faults.mjs`, `brand.mjs`).
- A route that moved gets an entry in `docs/src/redirects/<section>.json`, the
  table named for its old route's first segment, never a refresh written in a
  page. A table is a file of that folder itself so named, and `nestrs docs`
  reads the same files (`tablesIn`, `docs/src/redirects.mjs`); `nest-rs-cli`
  compiles them in (`Framework` runs on them): the build refuses two files at one route, a page at a redirected route,
  and an entry that is not route to route (`decisions/docs-page-is-its-path.md`).
