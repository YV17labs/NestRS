# Every dependency is public or private, as Cargo names them

A third-party type in a public signature makes that library's next major a
nestrs major — for a `0.x` library, its next minor. A major was meant to last years,
and these libraries cut majors on a shorter clock: opentelemetry went from 0.32
to 0.33 and jsonwebtoken from 10 to 11 while 7.0 was prepared. Until 2026-10-11
one manifest comment covered seven of them, and nothing covered the rest.

**A library is a public dependency when the developer writes its vocabulary in
their own code** — its derives, its attribute grammar, its types in their
signatures — so that a nestrs wrapper would re-implement it or re-export it
whole. A public dependency's major moves only with a nestrs major; its
requirement is `major.minor`, or `=` with the reason at the pin; an app may
name it directly, at a requirement compatible with the framework's. **Every
other library is a private dependency, and the framework wraps it**: no tier-1
signature, field, error variant or re-export names one of its types, and no
tier-1 type implements one of its traits, so its next major is a nestrs minor
or patch. A private dependency's error reaches a public error as a boxed
source — `Arc<dyn Error + Send + Sync>` in an error that is `Clone`,
`Box<dyn Error + Send + Sync>` otherwise, built with
`nest_rs_core::boxed_error` — so its chain reads as before and `source()`
still downcasts to the library's type — through a source the error hands out
itself, since thiserror's `#[source]` on an `Arc` hands out the `Arc`. The
words are Cargo's (RFC 1977 and RFC 3516), and the manifest marks each public
dependency at its pin with `public`; Cargo's own `public = true` is
still unstable in 1.97 (`-Zpublic-dependency`), so the marker is a comment
until it stabilises.

| Library | Decision |
|---|---|
| async-graphql 7 (`=7.2`; `=7.2.1` until 2026-11-05, three segments against the requirement form every other third-party pin takes) | **Public**: its derives and `Context` are what a resolver is written in. If 8.0 is released final before 7.0 is published, 7.0 takes it — a public dependency's major is free until the first publish; after that, async-graphql 8.0 waits for the next nestrs major. Until 2026-11-18 this row said 8.0 carries RUSTSEC-2026-0253's fix; no release does (below). Its poem integration, `async-graphql-poem`, left with `nest_rs::graphql::async_graphql_poem` on 2026-10-19: `/graphql` is served on the transport's own types. |
| rmcp 3 | **Public**: the MCP SDK under the protocol's own organisation; its model types are the MCP schema. |
| sea-orm 2 (`=2.0`), sea-orm-migration 2 | **Public**: `Repo`'s API by design, and `nest_rs::testing::EphemeralDatabase` takes a `MigratorTrait`. |
| validator 0.21 | **Public**: `#[validate(…)]` is the app's. A `0.x`, so its next minor is a nestrs major. |
| schemars 1 | **Public**: `#[derive(JsonSchema)]` and `#[schemars(…)]` are the app's. |
| inventory 0.3 | **Public** for packages (`submit!`) and an app's tests (`iter`); at 0.3 since 2021. |
| redis 1 (`=1.7`) | **Public**: `RedisConnection` implements its `ConnectionLike` so an app sends its own commands, and `redis::RedisError` stays the source of `RedisError`'s variants. |
| rust-embed 8 | **Public**: `#[derive(Embed)] #[folder = "…"]` is the app's. |
| futures-util 0.3 | **Public** while an `#[sse]` route's stream is written in it; the HTTP edge may narrow it to `futures_core::Stream`. |
| async-trait 0.1 | **Public**: every public async trait is implemented through it. Moving one to a native `async fn` is a nestrs major, and `Transport` cannot move while it is used as `Box<dyn Transport>`. |
| tokio 1, tokio-util 0.7, tracing 0.1, serde 1, serde_json 1, anyhow 1, uuid 1, chrono 0.4, http 1, http-body 1, bytes 1 | **Public**: the ecosystem's foundations. `nest-rs-ws` re-exports `serde_json` and `tracing` in tier 1, since a gateway writes both; `nest_rs::http::Body` implements `http_body::Body`. |
| syn 3, proc-macro2 1 | **Public** in `nest-rs-codegen`, whose root takes and returns their types. |
| tokio-rustls 0.26, rustls 0.23 | **Public in `nest-rs-testing` alone**, a dev-dependency: a suite dials a test double through `TestAuthority::acceptor` and `system_connector`. |
| multer, async-compression, serde_urlencoded | **Private**: `nest-rs-http`'s multipart parser, content codings and form decoder. `Multipart` and `Field` are nestrs's own; clippy's `disallowed-types` refuses multer's and async-compression's types outside `multipart.rs` and `compression.rs`, the one file wrapping each; serde_urlencoded's error is serde's, held by the crate-private refusals. poem, the HTTP library 6.x exposed, left every lockfile in 7.0 (`http-server.md`). |
| jsonwebtoken | **Private**: `nest_rs::authn::Algorithm`, which `AuthnConfig` and `JwtOptions` hold, is nestrs's own enum, spelled as RFC 7518 spells `alg`; a crate-private bridge maps it to the library's. |
| opentelemetry (metrics API) | **Private**: an app records through `nest_rs::opentelemetry::Metrics` and its instruments — `Counter`, `UpDownCounter`, `Histogram`, `Gauge`, with `Attribute` and `Describe` — named by the OpenTelemetry Metrics API, and no public signature names an `opentelemetry` type. `nest-rs-resilience` records a breaker's transitions on the API's global meter behind its `opentelemetry` feature, naming no `opentelemetry` type either. |
| argon2 | **Private**: its errors are boxed sources of `PasswordError`, shared behind an `Arc` so the error stays `Clone`. |
| object_store | **Private**: its errors are boxed sources of `StorageError`, read with `downcast_ref`, and the backend a store opens is picked by its URL (`storage-port-by-url.md`), so no public signature names an object_store type. |
| tracing-subscriber 0.3 | **Public** since 2026-12-28: `nest_rs::core::logging::install_console_with` takes an app's own `Layer` (`a-layer-beside-the-console.md`). A `0.x`, so its next minor is a nestrs major. Nothing else of it is: no public error carries one of its errors, since `LogSettings` reads the console's settings into nestrs's own, no tier-1 type implements one of its traits, and the console's writer and formats sit behind core's `__private`. The filter syntax `RUST_LOG` takes is its `EnvFilter`'s, so a major that changes what parses is taken only with that syntax kept, or in a nestrs major. |
| rustls, outside `nest-rs-testing` | **Private**: the process's rustls `CryptoProvider`, which `nest-rs-config` hands to its sibling crates, is reached through its `__private` alone. |
| rust-i18n 4.2 | **Private**: no public signature names it. Its file format, `%{name}` and what `t!` adds to it, the plural forms, are what an app's `locales/` is written in, so a major of it that changes what a file means is taken only with that format kept, or in a nestrs major. |
| icu_plurals, icu_locale, icu_locale_core, icu_decimal, icu_datetime, icu_calendar, fixed_decimal | **Private**: `nest_rs::i18n::number` and `date` answer types of our own, whose dates take chrono's. The words they write are the CLDR's, which a minor may reword. |
| maxminddb 0.35 | **Private**: `nest_rs::geoip` answers types of its own. The MMDB format it reads is what a deployment's country file is written in, so a major of it is taken only with that format kept, or in a nestrs major. |
| croner, jiff, jiff-tzdb | **Private**. The cron grammar and the zone names they read are `#[cron]`'s grammar, so a major of either that changes what parses is taken only with that grammar kept, or in a nestrs major. |
| reqwest 0.13, reqwest-middleware 0.5 | **Public** since 2026-11-12, in `nest-rs-reqwest` alone since 2026-11-13, and in `nest-rs-resilience` too since 2026-11-20: `nest_rs::reqwest::ReqwestMiddleware` and `nest_rs::resilience::ResilienceMiddleware` implement reqwest-middleware's `Middleware`, around the reqwest client an app builds and calls in reqwest's own words, `nest_rs::reqwest::ReqwestError` converts from either crate's error and reads a `reqwest::Response` and its `StatusCode`, and an app enables the `reqwest` feature to name any. Elsewhere the framework's reqwest clients stay private to the crate whose protocol needs them. |
| oauth2, hyper, h2, sqlx, tokio-tungstenite, and every other dependency | **Private** already: no public signature names them. The record says so, so that it stays true. |

Each wrap above lands before 7.0 is published, and the change that lands it
rewrites its row's "until" clause.

**A vulnerability fixed only in a public dependency's next major ships in the
next nestrs major.** Until then the advisory's `deny.toml` ignore carries a
reason covering what apps can reach — the library is re-exported whole, so an
app can build what the framework never does — and the docs page an app would
reach it from says what not to build. RUSTSEC-2026-0253 is held the same way
today, though no async-graphql release fixes it, 8.0's candidates included
(`.claude/upstream/async-graphql.md`): lru's `LruCache::pop` is unsound when a
key's `Drop` panics, async-graphql 7.2 calls it from the storage its
`dataloader::LruCache` cache factory creates, nestrs never builds one, and
`nest_rs::graphql::async_graphql` lets an app do so; the SeaORM page, *Reading a
loader*, says not to.

**Refused:**

- **A second condition — "and it implements the standard the edge speaks".**
  validator, schemars, inventory and rust-embed implement no standard, yet each
  is public by the first; two conditions that disagree with the table do not
  hold it.
- **Wrapping every dependency.** A wrapper over async-graphql's derives or
  sea-orm's query builder is a second framework to maintain, and the developer
  loses the library's own documentation for a copy of it.
- **"Surface" for a public dependency.** The rules already call the runtime
  crate a `*-macros` crate is re-exported from its surface crate; Cargo names
  this pair, and one word holds one concept.

Held by review — a third-party type in a public signature is a public
dependency listed here, or it is wrapped — and by each pin's marker in the root
manifest; once 7.0 is published, `cargo-semver-checks` sees a public
dependency's type change as the break it is.

## 2026-10-27 — redis `=1.8`, rmcp 3.8, parking_lot 0.13

7.0 builds on the latest release of each library it names (the owner's call for
the release). Two rows above state a version that is no longer the pin:

- **redis is pinned `=1.8`**, its reason unchanged: 1.8.0 keeps
  `ClusterClient::get_async_generic_connection` `#[doc(hidden)]`, with the same
  signature and body, and the `Connect` trait `nest-rs-redis`'s node connection
  implements. An app naming `redis` itself requires `1.8`.
- **rmcp's floor is 3.8**, a minor of a public dependency: 3.6 looks a tool's
  schema up per request and keeps nothing, so the endpoint's gate in front of
  the cache it kept (`every-refusal-carries-its-class.md`, this date) leaves.
- **parking_lot moves to 0.13**, private as before. tokio, object_store and
  sqlx's futures-intrusive still require 0.12, so both sit in the tree until
  they move; `deny.toml`'s bans allow a duplicate, and no skip is needed. 0.13
  (2026-10-21) is within the freshness bar, which 0.12.5 had crossed.

## 2026-10-28 — `RepoSelect` implements sea-orm's builder traits

"A wrapper over … sea-orm's query builder is a second framework" was put to the
test by `Repo`'s select, which stopped handing out a connection
(`repo-hands-out-no-connection.md`). `RepoSelect<E>` implements sea-orm's own
`QueryFilter`, `QueryOrder`, `QuerySelect` and `QueryTrait` by delegating
`query()` to the `Select<E>` it holds: every builder method is sea-orm's, with
its documentation, and the developer writes sea-orm's vocabulary as before. What
the framework owns is where the statement runs — `all`, `one`, `count` and
`exists` on the ambient executor — which is no copy of the library. The refusal
stands for a wrapper that re-implements the builder; sea-orm stays a public
dependency, and its next major is still a nestrs major.

## 2026-11-04 — `EventBus::stream` answers futures-util's `Stream`

Agreed by the owner's "Tout faire (Recommandé)" of 2026-10-31. futures-util stays
public on a second count: the bus's read side returns `impl Stream`, the trait a
subscription and an `#[sse]` route are written in. Narrowing to
`futures_core::Stream` stays open, a re-export of the one trait.

## 2026-11-04 — rmcp's root picks leave

**`nest_rs::mcp` keeps `rmcp` whole, and only what a page or an expansion names
beside it**: `model`, `service`, `McpError`, `ServerHandler`, `ServerConfig`,
`Parameters`, `Json`. The identity audit's second pass found rmcp's host macros,
its routers, the streamable-HTTP transport types, `schemars`, the `handler` and
`transport` modules and the root `CallToolResult` and `ContentBlock` giving one item
up to three paths, offering the router macros as a second way to write tools and
freezing as API transport types no app mounts; `ServerCapabilities` and
`ProtocolVersion`, added since, were the same. Each stays reachable through
`nest_rs::mcp::model` or `nest_rs::mcp::rmcp`, where a host writing `ServerHandler`
by hand reaches it and through which `#[tools]` emits. Agreed by the owner ("Tout
faire (Recommandé)", 2026-10-31).

## 2026-11-04 — `nest_rs::pipes::validator` is validator, in tier 1

`custom(function = …)` on a `#[input]`, an `#[expose]`d column or a `#[config]`
makes the developer name `validator::ValidationError`, and that took a manifest
line pinned to the framework's `0.x` minor, against the project's hard "no" on a
decorator forcing one. It is re-exported whole beside the pipe that runs the rules,
as `nest_rs::graphql::async_graphql` sits at its edge, and the umbrella's `seaorm`
and `config` features enable `pipes`, a crate of pure transforms over what they link
already, so neither needs a second feature to reach it. Its row above stands: a
`0.x`, so its next minor is a nestrs major, and an app may still name it directly at
a compatible requirement. Agreed by the owner ("Tout faire (Recommandé)",
2026-10-31).

## 2026-11-05 — `RepoSelect` implements none of sea-orm's builder traits

The 2026-10-28 entry above is reversed, security first
(`repo-hands-out-no-connection.md`, this date): a trait's `query()` cannot be
sealed, and it hands out the statement `Repo` filtered. The refusal "a wrapper over
… sea-orm's query builder is a second framework" stands for what it refuses: the
select's eight narrowing methods re-implement nothing, each one line over the
`Select<E>` it holds, in sea-orm's own vocabulary (`IntoCondition`, `Order`,
`NullOrdering`), and sea-orm stays public, its next major a nestrs major. The cost
is sea-orm's documentation on those methods, each carrying its own sentence.

## 2026-11-06 — figment holds parking_lot 0.12 too

The entry of 2026-10-27 names tokio, object_store and sqlx's futures-intrusive as
what still requires parking_lot 0.12. figment 0.10 does as well (`Cargo.lock`), so
all four must move before the duplicate leaves the tree.

## 2026-11-06 — object_store's errors are no source

The object_store row above says its errors are boxed sources of `StorageError`, read
with `downcast_ref`. They no longer are: a call's error holds the sentence saying
them (`storage-port-by-url.md`, this date), so object_store is private with nothing
of it reachable, and `Init`'s boxed source is what refused the configuration, not a
contract to read.

## 2026-11-12 — rmcp 3.9, aws-lc-rs 1.19, rust-embed 8.14

`cargo deny` refused both lockfiles on RUSTSEC-2026-0462 (rmcp before 3.9.0: a
Streamable HTTP client buffers a response body without bound). The framework
builds rmcp's server alone, but the advisory names the crate's version, and a
floor below the fix lets an app resolve it, so rmcp's floor is 3.9. aws-lc-rs and
rust-embed take their newest minors, as every requirement does (2026-10-27,
above); every lockfile was re-resolved whole, the owner lifting the run's
refusal of `cargo update` for this change.

## 2026-11-12 — `public = true` is still unstable in 1.100

The workspace moves to Rust 1.100 (`manifests-ci.md`, *Workspaces and
toolchain*), and Cargo's own marker still is not there: cargo 1.100.0 reads
`b = { path = "../b", public = true }` as "ignoring `public` on dependency b,
pass `-Zpublic-dependency` to enable support for it", and none of the 1.98, 1.99
and 1.100 changelogs stabilises it. The pin's `# public` comment stays the
marker, as the body says, until a stable cargo reads the key.

## 2026-11-17 — rmcp 3.11, jsonwebtoken 12, jiff-tzdb 1.0; jiff waits for croner

7.0 builds on the latest release of each library it names (2026-10-27, above).
crates.io was read again for every third-party requirement of both workspaces
and of the manifests `nestrs new` and the generators write: four libraries had
a newer `major.minor`, and every other requirement already named its library's
latest, its locked version left where it was.

- **rmcp's floor is 3.11**, a minor of a public dependency. Every refusal
  `nest-rs-mcp` matches word for word reads the same in 3.11, and its
  streamable-HTTP server still quotes the session id a client named at `error`,
  so `rmcp=off` stays. 3.11's `ServerHandler` refuses a listing whose
  capability a host does not advertise (`-32601`, where it answered an empty
  list), as a client calls only what a server advertises: a shared path's
  listing is the union of the hosts serving it, and a path none serves answers
  `-32601`, as each of its hosts does. Refused: an empty listing there, which
  would keep 6.x's wire but say the endpoint serves what none of its hosts does.
- **jsonwebtoken moves to 12**, private as before. A token whose header lists a
  critical parameter other than `b64` is refused (RFC 7515 §4.1.11), where
  `JwtService` verified it under 11.1. Its refusal of an empty HMAC key and its
  fix for a `sub`, `iss` or `aud` of the wrong type change nothing here: the
  service refuses an empty secret first, requires `iss` and `aud`, which 11.1
  already refused when they did not parse, and checks no `sub`.
- **jiff-tzdb moves to 1.0**, private: it holds the same 598 zone names as
  0.1.9, so `#[cron(tz)]` accepts what it accepted.
- **jiff stays on 0.2**, though 1.0 was released on 2026-11-15: croner 4.0.3,
  its latest, evaluates a pattern over 0.2's `Zoned` (`jiff = "^0.2.35"` behind
  its `jiff` feature), and 0.2.46 does not re-export 1.0's types. jiff moves
  when croner does, a private change.

## 2026-11-17 — a nestrs major waits for a public dependency's active release candidate

The owner's rule for publishing a major, given for 7.0. A public dependency's
major moves only with a nestrs major, so the major a release builds on is the
one its whole line keeps:

- **A nestrs major is published on the latest stable major of each public
  dependency** (the table above; a `0.x` library's minor counts as its major).
- **An active release candidate delays the publication**: a release candidate
  of a public dependency's next major, published within the last 30 days, holds
  the release until that major is final, or until the date the owner sets for
  it, past which the release ships on the stable major.
- **A stalled release candidate delays nothing**: one with no release in the
  last 30 days leaves the release on the stable major, and the next major of
  that library waits for the next nestrs major.
- **On the day of the tag, crates.io is read again for each public
  dependency**, and the release's report says what it found.

Applied on 2026-11-17:

- **redis 2.0 is an active release candidate** (2.0.0-rc.1 on 2026-10-24, rc.2
  on 2026-10-30, rc.3 on 2026-11-14): 7.0 waits for 2.0 until 2026-12-31, and
  with no final release by then it ships on redis 1.8.
- **async-graphql 8.0 is stalled** (8.0.0-rc.5 on 2026-04-21, and no release of
  either line since): 7.0 ships on 7.2, and async-graphql 8.0 waits for the next nestrs major;
  RUSTSEC-2026-0253's ignore stays either way (above).
- **rustls has development snapshots of 0.24, no release candidate**
  (0.24.0-dev.2 on 2026-10-14, dev.3 on 2026-11-12): its publisher names none a
  candidate, so nothing waits for it; rustls is public in `nest-rs-testing`
  alone.

**Refused:** a release candidate in a published release. Its API is not yet
its publisher's promise, and a public dependency's would be nestrs's for the
whole line.

## 2026-11-18 — chrono stays a public dependency of 7.x, unmaintained

RUSTSEC-2026-0543 declares chrono unmaintained, every version, with no release
to move to, and recommends jiff or time. nestrs names it in tier 1 through
sea-orm's `DateTimeWithTimeZone` — `nest_rs::seaorm::now`, the timestamps and
soft deletes `#[expose]` writes — and turns it on in schemars (`chrono04`, in
every build), sea-orm (`with-chrono`) and async-graphql (`chrono`). rmcp,
object_store and oauth2 require it outright, behind the `mcp`, `storage` and
`oauth-client` features, and sea-orm-migration turns sea-orm's default features
on, `with-chrono` among them, wherever it is linked: an app's migrations crate,
`nest-rs-seaorm` and `nest-rs-testing`'s `orm`
(`.claude/upstream/sea-orm.md`).

**7.0 keeps chrono.** Replacing it — with time, the alternative sea-orm 2.0
carries — changes the public surface of the seaorm capability, `#[expose]`, the
GraphQL scalars and schemars; after 7.0 it is a nestrs major. Measured on
2026-11-18, the move compiles, but REST then spells an instant otherwise
(`.250Z` becomes `.25Z`), an app writes two attributes on each `time` field of
its DTOs, since time's default serde is a tuple of nine integers and schemars
1.2.3 has no `time` support, and chrono stays in every app with migrations.
jiff, the advisory's other recommendation, is carried by neither sea-orm 2.0.4
nor sqlx 0.9: it is the next nestrs major's target. `deny.toml` ignores RUSTSEC-2026-0543
with this reason; it ignored RUSTSEC-2026-0542, humantime, which object_store
alone brought, until object_store 0.14.3 dropped it (2026-12-25).

## 2026-11-18 — a release candidate never holds a release

The owner's rule replaces the second and third points of 2026-11-17: nothing
outside the tree holds a nestrs release, which ships the day the owner tags it.

- **A release builds on the latest stable major of each public dependency**,
  read on crates.io the day of the tag. A release candidate never enters it
  (refused on 2026-11-17, and still refused).
- **A next major still in release candidate, active or stalled, holds
  nothing**: the release ships on the stable major, and that next major waits
  for the next nestrs major. One released final before the tag is taken in the
  release, after its gates.

Applied: **redis** is still 2.0.0-rc.3. Tagged first, 7.0 ships on redis 1.8
and 2.0 waits for the next nestrs major; final first, 7.0 takes it, `nest-rs-redis` having
passed every topology's suite against rc.3. async-graphql 8 and rustls 0.24
are unchanged: both wait for the next nestrs major.

**Refused:** a date set per release candidate. It is still a wait, and the
owner decides when a release ships, not a third party's calendar.

## 2026-11-27 — rmcp's floor is 3.12

The lockfile took rmcp 3.12.0 (`build(deps)`, 2026-11-27). 3.12's
streamable-HTTP server answers a body typed JSON that is no JSON-RPC message
itself, `400` with a JSON-RPC error: `-32700` and `Parse error: <serde's
error>` for a body that is not JSON, `-32600` and `Invalid request: <serde's
error>`, with the id it read off the JSON, for JSON that is no message. 3.11
answered `415` with `fail to deserialize request body <serde's error>`, which
`nest-rs-mcp` read by its opening and answered `400` itself. Under 3.12 that
reading met nothing: rmcp's error reached the client in its code's words, as
every rmcp JSON-RPC error does, but without the `INVALID_ARGUMENT` class.

- **`nest-rs-mcp` reads rmcp 3.12's refusal** by its code and the opening of
  its message (`error::unread_message`), and answers as before: `400`, no id,
  the code's words, the `INVALID_ARGUMENT` class. rmcp's message is serde's
  error, which may quote the body, and the id it reads off a body holding two
  is one of them, so neither is kept: JSON-RPC 2.0 §5 answers an id it could not
  detect with none.
- **The requirement moves to `3.12`**, a minor of a public dependency: under
  3.11 the refusal would be read by nothing, and the client answered the `415`'s
  problem document. Correctness decided it, the floor being what the code reads.

## 2026-12-24 — two jiffs, both private

croner evaluates a pattern over jiff 0.2, so the scheduler stays there, and storage with it.
The ORM's instants are read and written by jiff 1.1, and no signature names it. 0.2 leaves
the tree when croner does.

## 2026-12-24 — the numbers and the zones of the ORM's columns, all private

- **`rust_decimal`** holds a `numeric`: the market's, 1.43 of 2026-09-02, MIT, 128 bits and
  `Copy`, in the tree through SeaORM already. `bigdecimal` allocates and has no bound.
- **`jiff-tzdb`** serves the ORM's days too, so a zone is read from the binary.
- **`serde_json` is built with `float_roundtrip`**, so a float read from a document is the one
  written.
