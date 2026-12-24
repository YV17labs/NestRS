# A secret is redacted by its type: `nest_rs::core::Secret`

A value no `Debug`, log line or serialized reply may print is a
`nest_rs::core::Secret<T>`: its `Debug` writes `<redacted>`, it has no
`Display`, it serializes as the string `"<redacted>"`, and `expose_secret()` is
the one read. Every secret the framework stores in a field is one — the
credential-bearing URLs, the storage pair, the encryption keys, the JWT secret
and private key, every OAuth client secret, the tokens of an exchange, a TLS
private key, the personal data a social provider reports — and the types
holding them have a `Debug`. Under `nest-rs-seaorm` it is a column type over
its value's own, and `#[expose]` refuses it. Decided by the owner on
2026-10-28 ("Tout faire", the identity audit's feat-11): the hard "no" on a
secret in a log line is held by a type instead of review.

Until then the rule was held by hand, type by type: eight framework types
restated every field in a `Debug` of their own to hide one, a ninth printed a
key by its size, five more had no `Debug` at all — so no app struct holding
one could derive it — and the demo's user entity restated its nine columns in
two impls to hide a hash whose newtype serialized it raw. A field added beside
a hand-written impl printed its value until someone remembered the impl; the
third occurrence was long past.

**Serialization writes the placeholder, deserialization reads the value.** The
response mask serializes a row and keeps only its exposed keys, so a secret
column never reaches a reply either way; writing the placeholder makes a reply,
a stored document and a `validator` refusal — whose parameters serialize the
rejected value — hold nothing even where a key slipped through. No path
round-trips a row through serde to keep it: the mask's rebuild fills an
unexposed column from its placeholder and strips it again — for a `Secret`,
the value it holds, written over the `"<redacted>"` a raw `Model` carries,
which a byte-like value type cannot read back. A configuration decodes a
secret from its value, so deserialization reads it.

**A URL beside a secret is shown, not hidden.** An endpoint whose userinfo
or query may carry a credential — a provider's, a JWK Set's, a redirect —
stays a `String`, so its host and path can still be read in a log line; the
type holding it writes its `Debug` and shows it through `endpoint_shown`, as
the storage and OpenTelemetry configs already did. A URL that is a
credential as a whole — a database's or Redis's, carrying its password — is
a `Secret`.

**`==` is constant-time over the bytes.** sea-orm's `ActiveModel` derives
`PartialEq`, which needs it of every column; a type named `Secret` whose `==`
leaked where two values differ would invite exactly the comparison it must not
serve. It is defined for byte-like values (`AsRef<[u8]>`) through
`constant_time_eq`.

**The sea-orm column traits live in `nest-rs-core`, behind its `seaorm`
feature**, which `nest-rs-seaorm` enables: the traits are sea-orm's and the
type is the kernel's, so the orphan rule allows them nowhere else. sea-orm is
a public dependency already, and an app without `nest-rs-seaorm` compiles none
of it.

**`#[expose]` refuses by spelling** — a field whose type names `Secret` — since
a macro reads no type; an alias meets the wire DTO's `JsonSchema` derive, which
`Secret` does not implement, so it still fails to compile.

**Refused:**

- **secrecy.** Its last release, 0.10.3, dates from 2024-10-09: past the
  twelve-month bar.
- **Zeroizing on drop.** The values are handed to libraries as owned strings
  (sqlx, object_store, the JWT and OAuth clients) that never zeroize, so the
  wrapper would promise what the process does not keep; the hard "no" is about
  what is printed, stored and replied.
- **`Deref`, `AsRef<str>` or `Display`.** Each is a read that does not say it
  reads a secret; `expose_secret()` is the one place a review searches.
- **Failing serialization instead of writing a placeholder.** The mask
  serializes the whole row, so every reply of an entity with a secret column
  would fail closed.
- **`JsonSchema` for `Secret`.** It would let `#[expose]`'s DTO compile around
  an alias.
- **A second type for personal data.** A provider's email is kept out of a
  line for the reason a key is, and one concept takes one word.

**Limits — what the type leaves to review:** a secret passed through a
function boundary (`hash_password`'s return, `verify_password`'s and
`authenticate_against_registry`'s parameters) is a borrowed `&str` or a
`String` the caller stores into a `Secret` field; the type holds what is kept
in a struct, not every value in flight.

## 2026-10-29 — a stored password hash is a `Secret` on its way out

`hash_password` returns `Secret<String>`: what it hands back is exactly what a
struct keeps (the user's password column), and its caller had to remember to
wrap it. The limit above holds for the rest — `verify_password`'s and
`authenticate_against_registry`'s parameters, `ThrottlerGuard::new`'s — which
borrow a value in flight, read once where it arrives; a `&Secret` there would
add an `expose_secret()` at every caller and keep nothing.

## 2026-10-31 — the mask writes no row: a hidden secret is never serialized there

The response mask no longer serializes a row, nor rebuilds one through serde
(the mask-provenance decision, same date): `#[expose]` writes the exposed
columns alone and gives every hidden column its placeholder without reading the
wire, so a `Secret` column reaches neither side of a mask. The reasons above
that cite the mask — the fill written over a raw `Model`'s `"<redacted>"`, and
the refusal of failing serialization because the mask serialized the whole
row — no longer bind; the rule stands for every other path a `Secret` is
written through: a stored document, a `validator` refusal, a type that derives
`Serialize` of its own.

## 2026-11-06 — a secret a DTO holds is a `Secret` too

The demo's login password was a `String` in an `#[input]`, whose bundled
`Serialize` wrote it raw and whose refused length carried it in `validator`'s
`value` parameter, on the hard "no" this type holds. It is a `Secret<String>` now,
as the exemplar a copy starts from: the rules judge the value through the
`ValidateLength` impl, the refusal's parameter is the placeholder, and the one read
is the call handing it to the service. `grant_password` keeps its `&str`, by the
limit above.

**`#[schemars(with = "String")]` is the visible line**, the attribute a framework
DTO already writes for a field whose wire form its type does not derive, and
`JsonSchema` for `Secret` stays refused for the reason above. A forgotten attribute
is a compile error on the DTO, so it fails safe.

**Not taken: `#[input]` reading `Secret<T>` by spelling** and writing the attribute
itself, which would spare that line. It is additive, so it can land in a minor if the
line proves a cost; it also has to read `Option<Secret<T>>` and whatever else a field
wraps it in, where the attribute already works on any shape.

## 2026-12-22 — a URL holding an `@` after its host is shown by its scheme alone

A password whose `/` is not percent-encoded ends the authority early, and
`endpoint_shown` printed its rest as a path; what a setting may hand on is
`handed-url-carries-no-credential.md`.

## 2026-12-24 — an encrypted value stores what a secret holds

`Encrypter::encrypt` and an encrypted queue serialize a `Secret` as what it holds, and it comes
back a `Secret` (`one-ring-encrypts-what-is-stored.md`). Everywhere else it still writes the
placeholder, after a write that panicked included. So `Secret<T>` serializes only where `T` does.

**A payload or a checkpoint holding one is refused on a queue stored in clear**
(`QueueError::ClearSecret`). It was stored as `<redacted>`, and its handler took that word for the
secret: a swallowed error, on the hard "no". The published 7.x keeps it, documented there: the
refusal is a new error variant, which no patch takes.

## 2026-12-24 — a document of the framework's own ORM holding one is refused

It was stored as `<redacted>` and read back as that word, the swallowed error a clear queue was
refused for the same day (`the-orm-types-its-entities.md`). A JSON column of SeaORM's still
stores the word: the derive writing it is SeaORM's, and leaves with it.
