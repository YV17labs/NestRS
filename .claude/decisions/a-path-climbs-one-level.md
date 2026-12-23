# A path climbs one level at most, and the rest is written from the crate's root

Agreed with the owner on 2026-12-22. The published `nestrs g entity` wrote
`service = super::super::service::PostsService` in `entities/post.rs`: a reader counts
folders to learn where it leads, where `crate::posts::PostsService` says it.

Adopted:

- **`super::` names a sibling of the same folder, and anything further is written from the
  crate's root** (`rules/architecture.md`, *Modules*), by the module's re-export where it has
  one.
- **`nestrs lint` holds it**, in every source but a test's, printing the file, the line and
  the `crate::` path to write.
- **`g entity` follows it** in the file it moves. A `pub(super)` there becomes
  `pub(in crate::<feature>)`, never `pub(crate)`: a move widens nothing. It refuses what it
  cannot carry over with certainty, a file found from where `entity.rs` stands and a table no
  module can be named for among them.
- **The lint reads tokens.** `generator-wires-its-app.md` refused reading an attribute by hand
  where syn parses the same file. Here a path stands where syn parses nothing, in a macro's
  and an attribute's arguments and in SeaORM's strings, and one shape is looked for, a run of
  `super`. syn still parses the file, each attribute and what a `#[cfg(test)]` stands over.
- **A file is a test's by the `mod`s that lead to it**, never by a list of names, and only
  `#[cfg(test)]` or `#[cfg(all(test, …))]` makes one: `any(test, …)` also builds. The same
  `mod`s say which module a file is, so a `#[path]` is counted right.

Refused:

- **Forbidding `super::` altogether**: one level names a sibling, and reads at a glance.
- **Printing the module's re-export in the remedy**: a run cannot know it exists, while the
  path through the file compiles from inside the feature.
- **A syntax visitor beside a second reader for strings and macros**: two readers of one shape.
- **A command rewriting the paths**: the refusal prints what to write, and rustc checks it.
- **Code for a rare spelling** (owner, 2026-12-23): a reader per kind of gated element, and the
  folder below a test's file that does not parse standing for its `mod`s, were built, then
  removed. The code holding a rule on simple code is simple.
- **Moving the files under `entity/` with the entity**, and **naming a module the table cannot
  name** on a guess: the run refuses instead.

Limits of the lint, each a path that passes or a refusal that is wrong:

- a field, an argument, a variant or a match arm under `#[cfg(test)]` ends at its first comma
  or brace, so a path climbing after a comma in its own type (`Map<u8, super::super::B>`) is
  refused, and what follows a last generic parameter gated alone passes up to the next `;`,
  comma or brace;
- a file below a test's file that does not parse is judged until that one parses;
- a file only a `mod` in a macro's arguments, or one under `#[cfg_attr(test, path = …)]`, leads
  to is judged by its folder;
- a `macro_rules!` body is counted from where it is written, not from where it expands;
- a sentence in an attribute's string that spells `super::super` is refused;
- a string outside an attribute, `src/bin/` and a `migrations` folder are not read, and a path
  climbing above its crate's root is left to rustc;
- a folder that cannot be listed fails the command, even one a test alone leads to.

Limits of the move: it sees no path another macro builds (`include_str!(concat!(…))`), nor a
`#[path]` of another file naming `entity.rs`, and a table in capitals names its file in
capitals.

Held by the unit tests of `crates/nest-rs-cli/src/lint/`, by the scaffold suite, which lints
every tree the generators write, and by `nestrs lint` over the demo. Over the framework's own
crates review holds it, until `ROADMAP.md` item 21 runs the lint there.
