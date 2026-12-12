---
paths:
  - "docs/src/**"
  - "docs/templates/**"
  - "docs/*.md"
  - "docs/package.json"
  - "docs/astro.config.mjs"
  - "crates/*/README.md"
---

# Docs site — STYLE.md is the law

`docs/STYLE.md` is the source of truth for docs prose and structure — **read
it before writing or editing a page**, then start from the matching skeleton
in `docs/templates/` (T-CONCEPT, T-INDEX, T-TUTORIAL, T-RECIPE, T-SINGLE). On
prose, `STYLE.md` wins; on code or naming, `CLAUDE.md` does. This file holds
only the traps a session hits before it thinks to look.

## What a page owes the code

No script checks a page against the code: the author does, before it ships,
with `STYLE.md` § F as the list of what has shipped wrong. A few tests read a
fact off a page — the Redis ACL lines, and the tutorial, whose every page
editing `blog` is replayed by `nest-rs-cli`'s e2e suite: each
`nestrs new` or `nestrs g` line of a `bash` block runs, and each `rust` block
titled with a bare path is the whole file — written when the block marks the
lines the reader changes, otherwise held to what the generator wrote — so an
excerpt there takes a title with words in it.
`framework.yml` lists those pages and runs on a change to one, and a test
that starts reading a page adds it there.
The code wins a disagreement, and the page is fixed in the same commit as the
code it follows.

- **A capability's `## Install` and its crate README spell
  `cargo add nest-rs --features <x>`**; every unit of work, span target and
  capability is named on some page.
- **A `nest_rs::…` or `nest_rs_<crate>::…` path a page or a crate README names
  resolves to a public item**; a sentence about a private module names its
  file (`crates/<crate>/src/<module>.rs`) instead.
- **A datastore key a page spells is one the code declares.**
- **The `/architecture/` page agrees with the role tables and the reserved
  vocabulary of the shipped `architecture.md`.**
- **A capability is a feature a developer can type after `--features`**, not a
  crate.

## The stack follows its vendor

Astro, Starlight and their plugins are upgraded through the vendor's tool
(`npx @astrojs/upgrade`), what their release notes or deprecations ask is
changed in that upgrade, a release they say to hold is held, and nothing they
did not ask for is done — no `overrides`, forced fix, downgrade or workaround
(`decisions/docs-vendor-first.md`).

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
- **`npm test` and `npm run build` are the docs' checks**, `Docs / build` on
  every change touching `docs/**`: `npm test` runs the site's unit tests, and
  `npm run build` fails on a dead internal link or anchor
  (`starlight-links-validator`) and on a page it would not serve at its file's
  path (`pageIds`, `docs/src/pages.mjs`). `Docs / deploy` runs on a push to `main` or `release/<major>.x`,
  on a release branch created or deleted, and on a manual run from `main` or a
  `release/*.x` branch: a feature branch's docs never reach nestrs.dev.
