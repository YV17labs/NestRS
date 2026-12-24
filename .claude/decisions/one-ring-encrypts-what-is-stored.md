# One set of keys encrypts what the framework stores

2026-12-24, the owner's yes. A job's payload rested in clear in the outbox, on the queue and
in a dead letter, so a mail holding a reset link could not be queued, and an app had no way to
store a value under a key of its own. `nest-rs-encryption` holds the deployment's keys,
`<PREFIX>_ENCRYPTION__KEY` and `PREVIOUS_KEYS`, and one type, `Encrypter`, encrypts, reads back
and hashes for every package storing a secret.

## The construction

- **AES-256-GCM** (SP 800-38D; approved by ASVS 5.0 Appendix C and OWASP's Cryptographic
  Storage sheet), a 128-bit tag, a random 96-bit nonce (§8.2.2), through `aws-lc-rs`, the
  process's one provider already.
- **A key per value.** HKDF-SHA-256 (RFC 5869) extracts from the deployment's key with 32 zero
  bytes, then expands under an `info` of `A256GCM`, the purpose, each context part and 12 random
  bytes stored beside the value. No key nears the 2^32 uses §8.3 allows, and no caller counts
  them. Each part goes behind its length on 32 bits, big-endian (RFC 7518 §4.6.2).
- **A hash is HMAC-SHA-256** under a key expanded from `HS256`, the purpose and the context: no
  key that encrypts ever hashes (SP 800-57 part 1 §5.2).
- **The `info` holds a value to its place** (RFC 5869 §3.2), so the associated data is empty. A
  payload's context is its queue, its job's id and its tenant, or nothing.
- **The text is `v1.<key id>.<base64url>`**, the id the first 8 bytes of the key's SHA-256, in
  hexadecimal. `v1` names the whole construction: no algorithm is read off a text (RFC 8725
  §3.1).

**A release changing that text raises the envelope's version too.** `"v":2` says a payload is
such a text, and an older worker hands an unknown envelope version back for a day; given a
`"v":2` record whose text starts `v2.`, it dead-letters the job at once. The two constants move
together, `VERSION` in `encrypter.rs` and `ENCRYPTED_WIRE_FORMAT_VERSION` in `envelope.rs`. An
app keeps such texts in its own tables, so `v1` is read by every release after.

## What holds

- **A queue is encrypted by one word, `encrypted`**, never by default nor because a key is set
  (elegance): every app with a queue would need a key, and an operator would lose what they
  read in an incident. Every mailer's queue is.
- **`Queue::ENCRYPTED` and `Destination::encrypted` have no default** (security): one written by
  hand that forgot would store in clear in silence.
- **No key, no boot for a worker, no push** (security): a credential is never a default. A
  process that only pushes boots, since an app links queues it never pushes to.
- **The record decides at the read, never the declaration** (correctness): turning the flag on
  loses no job. The threat answered is a reader of the store; its writers are trusted already,
  and a clear job on an encrypted queue is said at `warn`.
- **A key not held takes the hand-back a newer release's job takes** (correctness): one path,
  one day, then dead-lettered and kept.
- **The checkpoint is encrypted under its payload's key**, so whoever opened the job reads its
  progress during a rotation.
- **The unique key and a dead letter's reason stay in clear** (correctness): a keyed hash changes
  at a rotation, and two jobs would hold one key; the reason is what an operator acts on.
- **A `Secret` is revealed to what encrypts and refused on a clear queue**, where its placeholder
  used to be stored (`secret-redacted-by-type.md`).
- **A purpose is declared once, by `purpose!`**, its form held at compile time and its uniqueness
  at boot. It is `nestrs:queue:payload` and `nestrs:queue:checkpoint` here, `<feature>:<what>` in
  an app and `<crate>:<what>` in a package, and never read off the crate's name: a stored value
  outlives the crate that wrote it.
- **`keyed_hash` and `keyed_hashes` need the current key** (security): a lookup with no hash
  fails open. sea-query renders an empty `NOT IN` as true, so a uniqueness check would pass.
- **The framework's modules queue `EncryptionConfig` and never import `EncryptionModule`**: an
  app whose queues are clear needs no key.

## 2026-12-24 — the rate limiter's pseudonyms and a sign-in's cookie

The rate limiter hashed under a key of its own, and a flow's transaction was a token signed
by the key that signs access tokens, under the same issuer and audience. RFC 8725 §3.11 warns
that validators often ignore `typ`, all that told the two apart, and §3.12 suggests a key per
kind of token.

- **`nestrs:throttler:subject` is a `keyed_hash` cut to 128 bits**, made in the port: a
  driver changes nothing, and a store in this process needs no key.
- **`nestrs:oauth:transaction` is encrypted, and `OAuthClient` holds the `Encrypter`**
  (elegance): neither leg takes a key.
- **The value holds the provider and the redirect URL the flow began under, both compared at the
  callback** (security, RFC 9700 §4.4.2.2). Two apps on one ring, registered at one provider,
  read each other's cookies, and one would mint for a resource only the other allows; the signed
  token's `aud` told them apart. Both stay out of the context, so `provider_mismatch` keeps its
  own reason.
- **Its expiry is checked with no leeway**: the deployment that wrote it reads it.
- **An OAuth client, and a social provider whose credentials are set, refuse the boot with no
  key; a provider without credentials stays inert** and asks for none.
- **A flow begun on one release and ended on the other starts again**: ten minutes at most, the
  smallest design. 7.x keeps the signed cookie, since a patch cannot require a new key.
- **Neither RFC 9700 §2.1.1 nor ASVS 5.0 V10.1.2 asks that the browser cannot read the
  verifier**: hiding it is a second line. Whoever steals the cookie can still present it, and
  a single-use transaction needs a store.

**Kept out of the ring:** a password, which has no key and is never reversed; the DKIM, TLS and
S3 keys, whose other half a third party holds; and the JWT key, which every app verifying HS256
holds, so one derived from the ring would hand each of them the ring. `Secret` stays in
`nest-rs-core`, which config and this crate build on.

**Refused: counting under the previous keys too**, so a counter survives a rotation: twice the
round trips, for one window.

## What it costs

About 2 µs more per push of 1 KB and 75 µs for 100 KB, measured on the development machine, and
a stored payload a third larger, plus about 75 bytes.

## Refused

- **`nest-rs-core` as its home**: the kernel owns no `#[config]`.
- **A key in the queue's own settings, or one per queue**: a second way to hold a key.
- **The deployment's key used directly, or one key per purpose**: at 1,000 jobs a second, 2^32
  uses come in about 50 days.
- **AES-256-GCM-SIV**, on neither approved list, and **XAES-256-GCM**, not in `aws-lc-rs`.
- **JWE**, which names its algorithm in the record and binds by headers compared by hand;
  **PASETO** and **Fernet**, another library for the same primitives.
- **One ordered list of keys**: which key encrypts would hang on an order.
- **Hashing the unique key**, for the reason above.
- **Answering the previous keys' hashes when no KEY is set.** `decrypt` reads with previous keys
  alone, since a text names its key and one not held fails as `UnknownKey`. A hash names none, so
  the rows under the missing key would read as no row.
- **Zeroizing the keys in memory**: a process holding them reads every value anyway.
- **An expiry, a KMS source, a compact form for bytes**: no caller yet. `_FILE` and `for_root`
  take a key a vault hands over.
- **A facade**, and **the word `sealed`** for encrypted, which in the port means wrapped in the
  envelope.

**Limits, all on the page:** a leak opens everything the keys protect there, copies already taken
included; losing the key loses the data; a rotation changes every `keyed_hash`; a writer of the
store is not held off. A process hashing under a key another does not hold misses its rows in
silence, which the page's two-deployment rotation avoids.

Held by the suites of `crates/nest-rs-encryption`, by `job_cipher.rs` and `jobs.rs` of
`nest-rs-queue`, and by those of `nest-rs-throttler`, `nest-rs-oauth-client` and
`nest-rs-social`.
