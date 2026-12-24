# A name holds what it takes to find its file, and nothing more

Agreed with the owner on 2026-12-22. Most names led to their file and some did not, each
an exception to learn: `AuditInterceptor` in `http/interceptor.rs` said no edge,
`login_dto.rs` said its folder twice, `AuthnGuard` stood in `strategy.rs`.

Adopted:

- **A name holds what it takes to find its file and to tell it from its siblings, and
  nothing more**, read from its end (`rules/architecture.md`, *Naming tables*). A role one
  edge alone has leaves the edge unsaid, and every plural folder holds bare-named files,
  transfer objects' included: one law, with no exception to learn.
- **`nestrs lint` holds it**, printing the name or the path to take, and nothing at compile
  time does: a macro never sees its file's path, so it would hold half the law.
- **`dev_token/` is a module of its own.** Inside `authn/` its controller would be
  `AuthnController`, and the boot log would stop saying the opening is for development.
- **A health indicator is a role at the port**, `upstream/indicator.rs`: the closed list of
  edges has no `health`, and `adapter-imports-its-transport.md` places it there already.
- **`bin`, `lib` and `main` join the reserved words**: each is a file name of Cargo's or
  Rust's. A module `lib` collides with the features crate's root, a module `main` with an
  app's. Modules and instances share one list, so an `#[instance] struct Main` is refused:
  the main instance is the default one, which takes no name.

Refused:

- **`UsersHttpController` everywhere**: it says what `controller.rs` says already.
- **`TrimPipe` for an argument's pipe**: `Piped<Trim, …>` says the role where it is used. An
  app-wide pipe, which a list holds, says its own.
- **`SocialHttpGuard` in `sign_in/http/guard.rs`**: the first word is the module's, and the
  product has no `social` module.
- **`AbilityGuard`, kept in `guards/ability.rs`**: `AuthzGuard` is `AuthnGuard`'s twin, and
  the alias `g auth` writes already had that name.
- **Files named for the whole type**, `users_controller.rs` or `login_dto.rs`: the folder
  said it.
- **A `health/` folder in a feature**: a third kind of folder.
- **An alias of an old name**: one way to do a thing, and the release is a major.
- **A remedy of the lint's making where the law's name is taken** (a number, a `Parse…`, a
  module per sibling, a move to the port): three reviews in a row corrected one of them.
  The refusal says who holds the name.
- **Telling an app by a folder named `apps`**, which any checkout under one meets: the root
  manifest says it.
- **Judging `src/bin/`**, whose layout is Cargo's.
- **Reading a struct nested in a config as an edge's config by its word**: it is
  vocabulary, `AudioQueueOptions`, since `AudioQueue` is the queue's marker.
- **Exempting an edge's own word in that edge's folder**: one word, one meaning.

Limits: the lint judges one file at a time, following a `mod` only to tell a test's file and
the module a file is; it reads no decorator under a `cfg_attr`, no layer trait implemented
in another file than its type, no name a glob import brings in, and no irregular plural
(`people`, `Person`). Each lets a name pass. One refuses a right name:
a layer at the port whose own word ends in an edge's (a guard about a print queue) reads as
naming that edge, and passes in the role's plural folder.

Held by the unit tests of `crates/nest-rs-cli/src/lint/`, by the scaffold suite, which
lints every tree the generators write, and by `nestrs lint` over the demo and, in `just lint`,
over the framework.

2026-12-23: the lint reads a mail, a struct under `#[mail]`, whose last word is `Mail`: it
stands in `mail.rs`, or in `mails/` under a word of its own, `mails/password_reset.rs`. It
stands at the port, never under an edge, since any edge may decide one and none sends it.

2026-12-24: the lint runs over the framework's own crates, and three readings follow.

- **A `proc-macro` crate and a fixture answer for their paths alone**, told by their manifest:
  a decorator's file is named for the decorator (`rules/macros.md`), a witness's for what it
  witnesses. A fixture is `publish = false` beside a crate its workspace publishes, and never in
  an app's workspace: `publish = false` alone would leave a hand-laid project of private crates
  unread. Refused: a list of crates, a key in the manifest, a comment.
- **A workspace inside another answers for itself**, from its own root.
- **What a file declares is read whole**: an alias its stem names (`Outcome`), an item handed to a
  macro (`pin_project!`), and in a host's file the trait a host implements (`ControllerHost`).

An error type stays `…Error` where it is crate-private too, so five were renamed and `error.rs`
gained no exception. A crate-private one beside another that ends in `Error` still passes unread.
