# The docs ship in the CLI, at the release the project builds

nestrs.dev documented the newest release alone, and an agent working in an app
on an older one read it as its own; it now serves one line per major, at its
latest minor, where an app pins `<major>.<minor>`
(`docs-line-per-branch.md`). On 2026-12-03 `nestrs docs` was built: the site's
pages are compiled into the CLI, through the link `crates/nest-rs-cli/docs` to
`docs/src/content/docs`, and printed only where the project builds the release
line, `<major>.<minor>`, the CLI was cut from. The scaffold's `AGENTS.md` names
the command, and no version or URL. A page prints as its MDX source, offline,
named by its path on nestrs.dev; the binary grows by the corpus, about 2.5 MB
over 227 pages, which no request path pays for.

The line is the one the workspace's `Cargo.lock` resolves the `nest-rs`
requirement to, while the requirement admits it, and the requirement's own
otherwise: a caret requirement is a floor that admits every later minor, and
the lock is what the next build compiles. A line refused names the CLI to
install; a line published before the command, 7.0 and below, names none.

**Refused:**

- **A versioned `llms.txt` URL in the scaffold's `AGENTS.md`.** A file written
  once at `nestrs new` cannot follow the pin when it moves, the bare URL moves
  under an app at each release, the site versions by major where a pin is
  `<major>.<minor>`, and it puts text fetched at read time in an agent's
  context. The pages reach the agent through the package the binary was built
  from.
- **A copy of the pages committed in the crate**: a second home for every page,
  drifting at the next edit.
- **The pages inside the `nest-rs` package, read from Cargo's registry**: every
  app's build downloads the prose, and a `path` or `git` dependency has none.
- **Matching the major alone**: the minor is the floor a manifest builds
  against, and a later minor's pages describe what an earlier one lacks.
- **The requirement's floor alone**, as first built: a project pinning `7.1`
  whose lock resolved 7.3 would read pages silent on what 7.2 and 7.3 added.
- **Printing with a warning on another line**: an agent reads past a warning;
  the refusal names the one command that prints the right pages.
- **Compression**: a dependency and a decode step for a size a developer's
  machine does not feel.
- **Rendering MDX to Markdown in the crate's build**: it needs the site's Node
  toolchain, which `cargo install` does not have, and any conversion by hand is
  a second, lossy copy of the page.
- **rust-embed without a build script**: the derive registers the files it read
  and never the folder, so a page joining it would not rebuild the CLI;
  `build.rs` watches `docs`.

## The project is read as Cargo lays it out

The project is read off two manifests, the package's own (the nearest
`Cargo.toml` from where the command runs, or `-p`) and its workspace root's,
the root found by the one function that places the lockfile, mirroring Cargo's
search: its own `[workspace]`, the root `package.workspace` names, else the
nearest `[workspace]` above that does not exclude it. Under a root naming no
`nest-rs`, its lockfile alone says what its members build: one line prints,
several are refused.

**Refused:**

- **A climb reading every manifest on the way** up to the first naming
  `nest-rs`: an excluded package was judged by the workspace excluding it, and a
  manifest Cargo never reads for that package decided its line.
- **Spawning `cargo locate-project --workspace`**: through rustup's proxy it can
  install the toolchain a `rust-toolchain.toml` names, a socket and writes the
  command promises not to make, and it loads every member manifest. The
  integration suite asks it instead, as the oracle the hand-written search is
  held to.
- **Reading the members' requirements at a root naming none**: Cargo's member
  expansion, globs and path dependencies, written again for a layout no scaffold
  writes.

## An upgrade guide prints on a line below the CLI's

`docs/src/content/docs/upgrading.mdx`'s first step installs the new CLI before
the manifest moves, so the gate refused the guide in the one state it is read
in. A page whose slug is `upgrading` or starts `upgrading-` now prints in a
project on a line below the CLI's, decided on the page the argument resolves to,
a redirect followed; there, every other page is refused, and the refusal names
the guides that print. A guide at another path, `queue/upgrading` which
`upgrading` links to, is refused there like any page. On a line above the CLI's
a guide is refused like any page.

**Refused:**

- **A flag bypassing the gate**: every agent would learn to pass it, and the gate
  would hold nothing.
- **A frontmatter marker**: a second key and a schema change only `npm run build`
  proves, where the path already says it.
- **Exempting `whats-new` or `semver`**: they show the CLI's line alone, with
  nothing saying so to a project on another.
- **An exemption on a line above the CLI's**: a CLI older than the project holds
  guides to lines the project has passed, and the install advice there is right.
- **The guides named by a literal in the scaffold's `AGENTS.md`**: a slug in a
  file the developer keeps drifts at the next cut.
