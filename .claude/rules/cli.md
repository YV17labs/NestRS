---
paths:
  - "crates/nest-rs-cli/**"
---

# nestrs CLI — scaffolds mirror the exemplar

The command surface is in `nestrs --help`. Two boundaries are decisions:

- **`generate` has one adapter generator per edge** of the closed vocabulary
  (`architecture.md`), and a new edge is not shipped until its generator is.
- **`about` is the framework; `info` is the project.** `about` prints static
  lines identical on every machine; `info` reads the tree it stands in and says
  plainly when there is no project. A line that would read the same everywhere
  belongs to `about`, and the converse to `info` — which keeps the two from
  becoming one command with a flag.

## `docs` — the pages of its own release

`docs` prints the pages its release shipped, only where the project builds the
CLI's `<major>.<minor>`: the line the workspace's `Cargo.lock` resolves
the `nest-rs` requirement to when the requirement admits it, the requirement's
own otherwise, an upgrade guide printing on a line below it too
(`decisions/docs-ship-in-the-cli.md`). `crates/nest-rs-cli/docs` and
`docs-redirects` are links into `docs/src/`, never copies, held by review, and
the CLI reads as tables the files the site does (`section`, `src/docs.rs`):
`just lint`'s package listing holds only that the pages and a redirect table
ship in the package, and the integration suite reads a copy as it reads a
link. The workspace root is found
as Cargo finds it, mirrored by hand because the command opens no socket, and
held against `cargo locate-project --workspace` by
`the_lock_read_is_the_one_at_the_root_cargo_finds`. A test of the CLI names the
pages it reads and never reads them all (`manifests-ci.md`, *CI*).

## One starter — locked, do not reopen

**`nestrs new` has no template flag.** Every layout writes the same `hello`
module: a service with a greeting and one `#[public] GET /`. A new project must
prove it started, and a `404` proves nothing to the developer at a browser, so
there is no routeless variant; adding one back is a regression.

It is written as a **feature named after the app**
(`crates/features/src/<app>/`), because an app crate holds no `service.rs` or
`controller.rs` (`apps.md`). `nestrs new <name>` refuses when a feature already
owns that name.

## Templates

Templates are `const` strings with `{{placeholder}}`s in `src/templates/`,
rendered and wired by `src/scaffold/`, which rolls back a partial scaffold.

**A template becomes a file only when a second consumer must read the same
bytes.** There is one: `src/templates/architecture.md`, embedded with
`include_str!` into every scaffold's `AGENTS.md` and into `naming.rs`;
`.claude/rules/architecture.md` is this repository's copy, edited with it.
**Two readers parse it**: `naming.rs` derives the reserved words from the fence
under `## Reserved vocabulary`, and the scaffold test asserts its headings; the
`/architecture/` page restates its tables and that fence, kept in step by
review. Change a table, a heading or the fence with them.

**A template is the developer's own repository, so it may teach in a comment**
— the note above the GraphQL adapter's generated query, naming the grant it
waits for, is the case. A generated route or gateway is guarded, and a
generated GraphQL operation or MCP tool is gated on its port's entity or the
`#[capability]` the generator writes beside a port with none (`capability.rs`, placed
by `architecture.md`), so an opening is always the developer's line, never the
generator's. **What a port holds is read off its source, as the compiler reads it**: its
`CrudService` in any file the port's module tree declares, the
file of the port its `type Entity` leads to (`entity.rs`, `entities/<stem>.rs`), a
flat `Entity` from `mod.rs`; what the source leads nowhere, or to no attribute to
flag, is the run's next step, and a source or a manifest that does not parse, one a
line is added to included, refuses the run by its line, never a skip in silence.
**One reader, `Port`, answers what a port holds**, for every adapter and for
`g entity`: a contract the port declares is taken, never written twice, and a run
leaves each module one file, joining none no `mod` declares
(`decisions/generator-wires-its-app.md`). A grant a next step prints names what it grants
by the path `authz/ability.rs` resolves. `g entity` retires a capability holding the
entity's name, which its re-export would shadow, while it is what the generator wrote —
the operations gated on it re-gated on the entity, which fails closed, and
their grant printed, never written — and refuses, naming the file, one edited
beyond that, a comment or an attribute right above one of its two lines in `mod.rs`
included. An entity's names are asked for where rustc is silent, that is where the
port's `mod.rs` already names, from anywhere else, a type the entity brings (`TYPES`, in
`src/templates/entity.rs`), which refuses the run, and nowhere else (same decision,
2026-12-23). Prose the framework compiles into behaviour is still an argument
there, as in `demo/` (`demo.md`).

## Scaffolds emit exactly what the rules mandate

**A scaffold writes the `clippy.toml` holding what no type can**: raw SQL, as the
repository's does (`data-layer.md`), so a developer's `nestrs run lint` refuses it
as `just lint` does here. Only what a developer's own code can write goes in it, so
a framework-internal entry stays the repository's. `crates/migrations` holds an empty
one replacing it there, so a generated migration's `Expr::cust("uuidv7()")`, and a
developer's DDL, take no `#[expect]`.

Templates stay in lockstep with the `users/` exemplar and the layout rules
(`features.md`, `apps.md`, `architecture.md`). Changing the exemplar or a
naming rule updates the matching template in the same change, and the
converse. A generator emitting a layout the rules forbid is a defect on a par
with breaking the exemplar.

**What generators write about one thing agrees, unedited.** One column list
writes the entity's fields, its table's migration and the round trip that
posts and reads back each column, and `g migration` reads an entity's
columns off its `Model` rather than asking for them twice: a scaffold whose
own files contradict each other fails the developer before a line is theirs.
Held by the integration suite's resource and migration tests, the scaffold
suite's every-type compile and the e2e replay.

**Every generator is compiled, not only read.** The scaffold suite runs every
adapter generator — every edge `Transport` carries — over both port shapes,
from the root of a one-app workspace, which wires that app, so the edits it
makes to that app's `module.rs` and manifest compile too, plus `nestrs new`'s
second app, `g migration` and `g entity`'s retirement of a capability, and holds
the result to the scaffold's own `clippy -D warnings`; `g auth`, `g graphql` and
`g mcp` also compile with `seaorm` off the root, the features crate alone, since
`migrations` and `seed` read it there. Its e2e half replays
every tutorial page that edits `blog` from the workspace root — `--app` naming
the app, as a reader with two apps types it — and runs the suite they leave
against the live Postgres and Valkey, beside what booting alone proves: a call
through a generated gateway and tool, a job a generated processor runs beside the
generated tasks and listener, a key in the store the environment names, and each
shape of key a generated migration writes, applied and written to. A page's block
either marks the lines the reader writes or reads a file a generator wrote, so a
generator that stops writing one fails its page. The integration suite's text
assertions are not that proof: they read a wrong import as readily as a right one.

**`nestrs lint` reads what a path and a source show, under `src/` alone, and
every generator's output passes it**: the scaffold suite lints each tree it
compiles, before a developer's line is added, so a template naming a type its
file does not lead to fails there. It makes up no name: a remedy is the
law's, and taken leaves that type nothing to refuse, but where the refusal says
which other type of the file holds the name (`lint/role.rs`,
`decisions/a-name-finds-its-file.md`). It refuses a path climbing two levels or more in
every source but a test's, and `g entity` writes a moved file's paths from the crate's
root (`decisions/a-path-climbs-one-level.md`). `just lint` runs it over the framework's own
crates, built from the tree under test.

**A generator wires what it wrote into the app that serves it**, from
anywhere in the workspace, writing in one edit every import its code needs
that the root does not name — the backends the root chooses included, and the
table's migration: a next step the generator could have taken is a defect
(`decisions/generator-wires-its-app.md`). The integration suite holds each
generator to it.

**`g migration` drafts in the app's own process where the migrations are files of SQL**, a
`migrations![…]` in `crates/migrations/src/lib.rs`: rustc alone reads an entity, so the command
runs `crates/seed/src/bin/draft.rs`, then dates, lists and writes what it answered, and
nothing where it exits otherwise than 0
(`decisions/a-migration-is-drafted-from-the-entities.md`). The integration suite holds the
command to a `cargo` of its own, the e2e suite to a workspace drafted, migrated and drafted
again. `--squash` asks the same binary for a dump, cuts it with the reader `migrations!` has, and
writes one file in place of the list
(`decisions/migrations-go-up-and-down.md`, 2026-12-30). `--check` ends with that binary's code and
writes nothing; `--remove` asks the app's `migrate` where each stands before it touches a source, an
unfinished file listed for that answer alone, and never takes back a file that stands for others.
A list of SeaORM's takes the templates' path, unchanged.

**A command the developer waits for runs through `process`**, never `Command::status`: `replaced_by`
where nothing follows it, `run` or `read` where something does, which end with 128 and the signal once
one came. What writes calls `process::hold` first, as each `Scaffold` does, and is then done whole.
`print!`, `println!` and `eprintln!` are `print.rs`'s: a reader who leaves, `| head`, ends no command,
and a full disk has it end with 1, its work done. A probe
that prints nothing (`doctor`'s, rustfmt) needs none.

**Scaffolded span targets are app-style** (`features::<snake>`), never
`nest_rs::*`: generated code is the developer's, not the framework's.
