## Names — five levels, and none overflows into the next

| Level | Named for | Appears as |
|---|---|---|
| **Project** | the product | the repository and the workspace — **nowhere else** |
| **Family** | the **standard** that names its members | a shared crate-name prefix, and the first level of every path, span target and config namespace its members own — `nest_rs::oauth::client`, `<PREFIX>_OAUTH__CLIENT__*` |
| **Crate** | what it holds | its directory, and the root of every span target it emits |
| **App** | what it **serves** (`api`, `worker`, `auth`) | the binary, and `<App>Module` |
| **Module** | its **domain** (`users`, `billing`) | `<module>/`, `<Module>Module` |

```
<App>Module              the app's own module.rs     composition root
<Module>Module           <module>/module.rs           the port
<Module><Edge>Module     <module>/<edge>/module.rs    one adapter
<WhatItBinds>Module      <name>/module.rs             a substrate
```

**A name holds what it takes to find its file and to tell it from its
siblings, and nothing more**: from a path you know the type, from a type the
file, and a name in a stack trace identifies itself (*Naming tables* reads one
from its end). **The stem of a module and of its config is the crate's subject
plus every folder below `src/`, joined.**

| path | type |
|---|---|
| `features/src/audio/http/module.rs` | `AudioHttpModule` |
| `nest-rs-http/src/module.rs` | `HttpModule` |
| `nest-rs-throttler/src/module.rs` | `ThrottlerModule` |
| `nest-rs-redis/src/queue/module.rs` | `RedisQueueModule` |
| `nest-rs-redis/src/throttler/module.rs` | `RedisThrottlerModule` |
| `nest-rs-seaorm/src/database/module.rs` | `SeaOrmDatabaseModule` |

**A port keeps the bare name; a driver carries its own**: `ThrottlerModule` is
the port's, `nest_rs::redis::RedisThrottlerModule` Redis's binding — unambiguous
in a log beats short in an import. An adapter crate is named for the vendor the
developer touches, the storage when the library is hidden (`nest-rs-redis`) or
the library when it is the surface (`nest-rs-seaorm`); never for a capability.

## Ports & Adapters — three module shapes, and no fourth

A **port** defines a contract *and the semantics that travel with it*; an
**adapter**, named for a vendor, carries only the transport and depends on the
port, which names no vendor. A library already multi-backend (sea-orm,
object_store) is wrapped, never abstracted (the framework's own ORM is no such library:
its engine is a crate-private trait, `decisions/the-orm-opens-its-own-pool.md`); when it is a port's default
implementation, the port keeps the capability's name and its URL's scheme picks
the library's backend (`nest-rs-storage`: `s3://`, `memory:///`) — no driver
trait, no `<Vendor><Port>Module`.

| Shape | Example | Role | Variables |
|---|---|---|---|
| `<Vendor>Module` | `SeaOrmModule`, `RedisModule` | opens the **resource** — the pool, the connection — once, for every binding in the crate | `<PREFIX>_<VENDOR>__*` |
| `<Port>Module` | `ThrottlerModule`, `HttpModule`, `HealthModule` | the **capability**: its policy, its guard, its default implementation — when the port has any | `<PREFIX>_<PORT>__*` |
| `<Vendor><Port>Module` | `SeaOrmDatabaseModule`, `RedisQueueModule`, `RedisThrottlerModule` | **binds** the vendor to the port | `<PREFIX>_<VENDOR>__<PORT>__*` |

**Every module is imported bare, and a bare import reads its variables**; a
module owning a `#[config]` also offers a `for_root(cfg)`, which only pins a
base the process's variables overlay, field by field, never a `.env` file's. An
adapter crate's root holds the resource and **one folder per port it binds**
(`queue/`, `throttler/`); a binding never names a sibling's type, and
a port crate with nothing to register holds no module. **A binding imports the
resource it runs on**, bare and by its instance, so a root names that resource
only to pin it; the resource alone is the shape of one reached by injection.
**Swapping a backend edits the composition root alone**: a vendor binding
supersedes the port's default anywhere in `imports`, and two bindings of one
port fail the boot.

**The crate counts only when it is a subject** (`features` is a container:
`audio/http/module.rs` is `AudioHttpModule`). **Every type in a `module.rs`
shares the stem** (`OAuthResourceModule`, `OAuthResourceSetup`,
`OAuthResourceWiring`); a `#[module]` lives only in a `module.rs`, and another
provider gets a file named for it. An edge folder right under a framework
crate's `src/` adapts the crate, and under a product crate's is refused. Nothing
below the root carries the project's or the app's name. A module is plural for
enumerable things (`users`), singular for a capability (`auth`) — the generator
singularizes it into the entity.

## Families — a shared prefix names a standard, never a theme

A prefix is a claim compiled into every path, target and variable the family
owns, so **a family exists only when one external standard names each member**,
and the next word is read off its vocabulary — RFC 6749 §1.1:

| Crate | Path a caller types | Read off |
|---|---|---|
| `nest-rs-oauth-client` | `nest_rs::oauth::client` | §1.1 *client* |
| `nest-rs-oauth-server` | `nest_rs::oauth::server` | §1.1 *authorization server* |
| `nest-rs-oauth-resource` | `nest_rs::oauth::resource` | §1.1 *resource server* |

Membership is a test an outsider can answer (*does the standard name this?*,
never *is this about auth?*); no crate carries the prefix alone, and a theme is
not a family — `authn` and `authz` are two crates, not two families. The
`nestrs-` prefix marks a community package, not a family: every surface a
package owns — path, span target, unit, namespace, key — is rooted at its own
crate name.

## The product's own — what the product decides, and nothing else

A product module is named from its path like any other, with **no marker** to
tell it from a framework name. Where the two collide, the framework's is written
in full at the point of use, never aliased — `#[module]` names a module in boot
errors by its own ident: `#[module(imports = [nest_rs::authn::AuthnModule])]
pub struct AuthnModule;`. **What
every consumer would write identically belongs to the framework** — a wire shape
a specification fixes, a type with no members declared only for a macro to gate
on. The product keeps what it decides: claims, policy, scopes, validation.

## Modules — two files, two jobs, never merged

| File | Job | Answers to | Holds |
|---|---|---|---|
| `mod.rs` | which **files** exist, and **what leaves the module** | the compiler, and readers | `mod`, `pub use` |
| `module.rs` | which **providers** exist, what is imported | the framework | exactly one `#[module]` |

`pub` means exported: what `mod.rs` re-exports is what the workspace may reach,
everything else is `pub(crate)` or private, and a `mod.rs` re-exporting
everything cancels the encapsulation. **No `*_module.rs`, ever**: one
`#[module]` per file, one `module.rs` per folder, two modules in two folders.

**A path climbs one level at most**: `super::` names a sibling of the same folder,
and anything further is written from the crate's root, `crate::<module>::`, by the
module's re-export where it has one (`crate::posts::PostsService`).

## Configuration — one seam per config, decided by ownership

| Whose config | Seam | In-code path |
|---|---|---|
| a **library** module's, in its own namespace | `Module::for_root(cfg)` | `for_root` — a base the process's variables overlay, per field, never a `.env` file's |
| **yours**, declared by your own module | none — a provider injecting it loads it | `impl Default` — you own the struct, so you edit it |
| nobody's (a discovered plugin) | its registry entry reads its own namespace | none — credentials are deployment data |

Who can edit the struct decides: `HttpModule::for_root(cfg)` sets a config you
cannot touch, your own config's `impl Default` is its in-code path, and it gets
a `for_root` only once an app must pin it from outside. The `.env` cascade
needs no import: the loader reads it for every namespace no `for_root` pins, and
the first config a boot loads registers the active environment. **The bare import
reads; `for_root` only pins; nothing registers**: a reached provider's
`#[inject] Arc<C>` loads `C`,
a library module's bare import queues its config (`ConfigModule::provide_feature`
in a hand-written `collect`, or its own imports when it reads it in
`register`), and its `for_root(c: C)` returns `ConfigModule::setup(c)` as a
`ConfigSetup<M, C>` alias (a hand-rolled `*Setup` only for a declaration the
environment has no twin for). `None` is never a `for_root` value: nothing
pinned is the bare import. **A module owning no config gets no `for_root`**
(`SocialModule` discovers providers that carry their own).

**A `#[config]`'s keys are its fields' names**, the overlay derived from the
struct (`from_env = "manual"` only where fields depend on each other, or on a
generic config, whose bounds the derive does not write); a
vocabulary of several variables extends its field's key with `_` and each
member's name (`CORS_EXPOSED_HEADERS` for `cors.exposed_headers`,
`TLS_RELOAD_SECS` for `HttpTls`'s `reload` under `tls`), never `__`, the
namespace's separator; `ClientTls` alone keeps the material's names every TLS
client shares, `TLS_CA_CERT`, `TLS_CERT` and `TLS_KEY`.
**Its namespace is its stem, read and never chosen**, minus plural
role folders and a product's container: `redis/src/queue/config.rs` →
`<PREFIX>_REDIS__QUEUE__*`, `social/src/providers/github/config.rs` →
`<PREFIX>_SOCIAL__GITHUB__*`, `features/src/sign_in/config.rs` →
`<PREFIX>_SIGN_IN__*`; `<PREFIX>_DATABASE__URL` is `nest-rs-database`'s own, never a
driver's. A
product's stem never takes a family's word (`oauth`): that first level is its
members' alone, so a product module there reads as one of them in every path,
target and variable — the product names its own domain. One
namespace, one type; `Config` names a `#[config]` only (a nested struct is
vocabulary, `HttpTls`: the module's singular then its word, with `Options`
behind a word that is an edge's, `AudioQueueOptions`); seeding (`App::builder().provide`) is for hermetic
tests, and pins the value, never the checks a read one passes. A pinned base
supersedes a bare import; two fail the boot
(`ContestedDeclarationError`).

**A named instance inserts its name after the vendor** —
`<PREFIX>_<VENDOR>__<INSTANCE>__<PORT>__*`, `<PREFIX>_REDIS__CACHE__URL` for
`#[instance] struct Cache` — read off the marker's ident like a namespace off
its path; a port opened more than once, naming no vendor, inserts it after the port
(`<PREFIX>_MAIL__NEWSLETTER__URL`). The default instance, `Unnamed`, inserts nothing, and
a setting's value names it `default`, which no marker may read. A resource opened
more than once names the instance as a type argument where it is imported bare,
written as a type (`RedisModule<Cache>`, `<Vendor><Port>Module<Cache>`, which
`#[module]` holds by refusing the turbofish), and in the value
where its `for_root` pins it: `x` for the default, `(Cache, x)` for a named
one. Each instance pins once; two instances never
contest. A database is never opened twice: `Repo` holds one connection per
binary, and a second database is a second project.

## Providers — three questions, in order

`#[module]` takes only `imports` and `providers`; the name says what it is for:

1. **Is it listed in `providers`?** No ⇒ an entity, a `#[config]`, a DTO or
   vocabulary; only what is injected by type needs a module.
2. **Who calls it?** The framework, because of what it is ⇒ a **primitive**
   from the closed table below. Your code ⇒ custom.
3. **Does it own domain logic?** Yes ⇒ a **`Service`**. No ⇒ name it for what
   it is — factory, client, store, bridge, registry — never `Service`.

## Naming tables

Folder = module, file = role; snake_case; one role, one file per folder. **A
type reads from its end**:

1. **Its last word is its file**: `PostsController` is in `controller.rs`. A
   provider always says its role, since `providers` lists every kind side by
   side and a log line prints the name alone; what no module lists is bare where
   its use says what it is: an entity, a capability, an argument's or a field's pipe.
2. **The word before it is the folder, where several folders may hold that
   file**: `AuditHttpInterceptor` is in `http/interceptor.rs`, `PostAuthorGuard`
   at the module's root. A role one edge alone has names that edge, and never
   says it again.
3. **Its first word is its module**, as the folder spells it on a host, a
   module, a config, a service and an indicator, plural or singular on the rest;
   the module's singular alone is its entity. A word that is no module's takes a
   file of its own in the role's plural folder, which says the role:
   `strategies/jwt.rs` is `JwtStrategy`.
4. **What is left tells it from its siblings, where it has any**: a layer is
   bound beside others (`PostAuthorGuard`); alone in its file a host is its
   module's word, and two are told apart (`PostsV1Controller`,
   `PostsV2Controller`).

| Role | Name | File | Never |
|---|---|---|---|
| HTTP controller | `UsersController` | `http/controller.rs` | `UsersHttpController` |
| GraphQL resolver | `UsersResolver` | `graphql/resolver.rs` | `UsersGraphqlResolver` |
| WebSocket gateway | `ChatGateway` | `ws/gateway.rs` | `ChatWsGateway`, `ChatSocket` |
| Queue processor | `AudioProcessor` | `queue/processor.rs` | `AudioWorker` |
| Scheduled tasks | `AudioTasks` | `schedule/tasks.rs` | `AudioScheduler` |
| MCP tool | `PostsTool` | `mcp/tool.rs` | `PostsTools`, `PostsHandler` |
| Event listener | `PostsListener` | `events/listener.rs` | `PostsSubscriber` |
| DI module (one `#[module]` per file) | `UsersModule`, `UsersHttpModule` | `module.rs` | `HttpUsersModule` |
| Config (`#[config]`) | `AudioConfig` | `config.rs` | a nested struct named `…Config` |
| Service | `UsersService`, `InputService` | `service.rs`, `services/input.rs` | a provider with no domain logic |
| Health indicator | `UpstreamIndicator` | `indicator.rs` | a `health/` folder in a feature |
| Guard | `PostAuthorGuard`, `SignInHttpGuard`, `ApiKeyGuard` | `guard.rs`, `guards/api_key.rs` | `SignInGuard` under `http/` |
| Interceptor | `AuditHttpInterceptor` | `interceptor.rs`, `interceptors/` | `AuditInterceptor` under `http/` |
| Exception filter | `DomainExceptionFilter` | `exception_filter.rs`, `exception_filters/` | `DomainFilter` |
| Strategy | `AuthnStrategy`, `JwtStrategy` | `strategy.rs`, `strategies/jwt.rs` | `AuthnJwt` |
| App-wide pipe (`GlobalPipe`) | `NoNulPipe` | `pipe.rs`, `pipes/` | `NoNul` |
| An argument's or a field's pipe (`Piped<Trim, …>`, `#[pipe(Trim)]`) | `Trim` | `pipes/trim.rs` | `TrimPipe` |
| Entity, the `Model`'s `#[expose]`d struct | `User` | `entity.rs`, `entities/user.rs` | `UserModel` |
| Capability (`#[capability]`) | `City`; `Transcoding` | `capability.rs` for the port's; `transcoding.rs` for one named for what it grants | `blog/blog.rs`, a module inside its namesake |
| Transfer object, queue payload, GraphQL input | `LoginDto`, `TranscodeCommand`, `NameInput` | `dto.rs`, `dtos/login.rs`, `commands/transcode.rs`, `graphql/inputs/name.rs` | `dtos/login_dto.rs` |
| Published fact | `PostPublishedEvent` | `event.rs`, `<fact>_event.rs` each where several | a plural folder: `events/` is the edge |
| Mail (`#[mail]`) | `PostPublishedMail` | `mail.rs`, `mails/password_reset.rs` | `PostPublishedEmail` |
| Queue marker (`#[queue]`) | `AudioQueue`, for the queue named `audio` | beside the payload it carries | `TranscodeQueue` |
| Error, public or crate-private | `PostError` | `error.rs`, or beside the one concern raising it | `PostFailure` |
| Custom provider | `RedisThrottlerStore`, `PublicationStore` | `store.rs`, `publication_store.rs` | a `…Service` |
| An edge's view of the unit it dispatches | `HttpView` | `view.rs`, at the edge crate's root | — |
| Folder index (`mod`, `pub use` only); static constants | — | `mod.rs`; `constants.rs` | — |

A crate whose subject is one edge keeps that edge's roles at its root
(`nest-rs-server-timing`): the crate is the folder. A wire error document a
client parses, such as `ProblemDetails`, is named for its document. **Custom
providers** are named for what they are, never folded into `service.rs`, a
recognised word first. A host says its role word in a test too: the decorator
and the word are one thing.

**Vocabulary** (an enum, struct, alias or constants) is named for what it
declares, no role suffix: **the file and its folder, read together, spell the
type** — `seaorm/src/repo.rs` is `Repo`, `redis/src/connection.rs` is
`RedisConnection`. A `#[capability]` is vocabulary: one named for what it
grants is a file of its own (`audio/transcoding.rs` is `Transcoding`), and the
one named for its port, which `nestrs g` gates an operation on over a port with
no entity, is `capability.rs` (`cities/capability.rs` is `City`), never
`blog/blog.rs`, a module inside its namesake. Vocabulary sits flat at the module
root, never in `types/` or `shared/`; a crowded root is a module to split. No
crate is `shared` or `common`; `core` is the one every crate composes on and
that composes on none. Test doubles are the one crate-root file: `testing.rs`,
`#[cfg(test)]`, or behind a `test-support` feature where another crate's suite
reads them.

**`nestrs lint` holds what a path and a source can show**: a host, a layer, a
module, a config or a service whose last word is not its role, or whose file,
edge or first word is another's; a file repeating its plural folder's word; a
role file declaring no type of its role, nor the trait a host implements
(`ControllerHost`); and a vocabulary file whose stem
reaches nothing it declares, where a word shared through the folder or its
singular, an inflection (`scope.rs` holds `Scoped`), a function's namespace
(`consume::attempt`) and `inventory.rs` pass. It also refuses a path climbing two
levels or more, in every source, an entity's and a crate's root included, and in an
attribute's string. It reads no test, nothing under `src/bin/` and no workspace inside
another. A `proc-macro` crate, whose file is its decorator, and a library's fixture,
unpublished beside a crate its workspace publishes, answer for their paths alone. A queue
marker, a sibling's word and a vocabulary file's exact pairing are review's.

## Precedence — when a type carries a primitive role *and* logic

A primitive role wins only when the framework is the sole caller and the file
holds no domain logic: a hook, listener or tick never renames a service.

## Several of the same role

Several of a role stand in its plural folder, one bare-named file each, and so
does one whose word is no module's: `services/input.rs` is `InputService`,
`entities/user.rs` is `User`, `dtos/login.rs` is `LoginDto`. The singular trait
file stays at the parent. Events take no plural folder (`events/` is an edge):
several sit at the port as `<fact>_event.rs`. A second service comes only after
a factory, client or enum.

## Folders

- **A file exists only with real content, and holds one subject**; wiring the
  root imports once is still `<name>/module.rs`. **A module's sub-folders are
  edge adapters and plural role folders, never a third kind** (`types/`).
- **The edge vocabulary is closed**: `http`, `graphql`, `ws`, `queue`,
  `schedule`, `mcp`, `events`; a new edge, `<edge>/module.rs` +
  `<Module><Edge>Module`, is a framework change.
- **A file under `<edge>/` serves that edge alone**; a type several edges
  dispatch to (a guard declaring `GuardFor<HttpView>` and `GuardFor<WsView>`)
  sits at the crate or module root, or the other edges need that edge's feature
  to reach it.
- **A crate's sentences are in `locales/`**, beside its `Cargo.toml`: one file
  per language, one section per module, by the module's name.
- `mod.rs` and `lib.rs` carry `mod`, `pub use` and, where the crate writes doc
  comments, a `//!` — no logic.
- An injected service field is `svc`, or `<name>_svc` beside others; other
  dependencies keep descriptive names (`db`, `queue`, `config`).

## Reserved vocabulary

A module may not take a name from the structural vocabulary, nor a family's
word — pick the domain word (`programs`, not `apps`; `sign_in`, not `oauth`);
`nestrs new` and `nestrs generate` refuse them.

```
structure   apps  crates  features  src  bin  tests
roles       mod  lib  main  module  service  controller  resolver  gateway
            tool  processor  tasks  listener  indicator  guard  strategy
            pipe  config  interceptor  exception_filter
            entity  error  constants  testing
singulars   dto  command  event  input  mail  capability
plurals     services  entities  dtos  commands  inputs  mails  guards
            interceptors  exception_filters  strategies  pipes
edges       http  graphql  ws  queue  schedule  mcp  events
families    oauth
```

## Transfer objects — named for the boundary they cross

| Kind | Suffix |
|---|---|
| REST body, in or out | `Dto` — `LoginDto` |
| Queue payload, imperative ("do X", verb-led) | `Command` — `TranscodeCommand` |
| Published fact, on the event bus or a queue (past tense) | `Event` — `OrderPlacedEvent` |
| Mail, declared by `#[mail]` | `Mail` — `PostPublishedMail` |
| WS message payload | `Dto` — `SendMessageDto` |
| MCP parameters: a tool's, a prompt's, a resource's | `Dto` — `SearchPostsDto` |
| GraphQL input, hand-written | `Input` — `NameInput` |

A queue payload, a producer↔worker contract, lives at the port. The entity is
`Model` in `entity.rs`; its `#[expose]`d struct and `Create<E>`/`Update<E>` are
bare.
