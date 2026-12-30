# Storage is the capability's port, its object_store backend picked by URL

`nest-rs-storage` is the storage port, and its default implementation is
object_store, a library already multi-backend: `<PREFIX>_STORAGE__URL` names
the store, and its scheme picks the backend, as a Redis URL's scheme picks its
topology (`valkey-topologies.md`). 7.0 opens `s3://<bucket>[/<prefix>]` — AWS
and every server speaking its API — and `memory:///`, the in-process store a
development or test profile alone may open. Decided with 7.0's foundation
(2026-10-09); the sentence in `architecture.md` *Ports & Adapters* states it for
any port whose default is such a library.

The store is proved at boot through `nest_rs_core::prove` (one page of the
bucket's listing under the prefix). object_store reports no listing's status
through its error type, so the proof reads the answer's status through an HTTP
connector of its own: 404 refuses the boot, 403 and 401 boot on with one `warn`
(a least-privilege policy without `s3:ListBucket` is correct), a refused TLS
handshake refuses at once, the rest is retried within the operation budget.

**Refused:**

- **Renaming the crate `nest-rs-s3`.** An adapter is named for its vendor, but
  this crate is the capability's port — the market's word, Laravel's
  `Storage`, NestJS's `@nestjs/storage` — and `memory` is no S3.
- **A nestrs driver trait over object_store.** object_store already is the
  abstraction; a second one would carry no semantics of ours and wrap every
  backend twice.
- **`file://`, `gs://`, `az://` without a user.** No consumer asks; presigning
  does not exist on the filesystem; the transfer's `ETag`-fenced resume is
  unverified on a local filesystem. Each is a scheme learned in a minor.
- **`AmazonS3Builder::from_env`, `parse_url` and `parse_url_opts` on an
  `s3://` URL.** `from_env` reads every `AWS_*` variable,
  `AWS_ALLOW_INVALID_CERTIFICATES` among them, beside the namespace; the two
  parsers build the client from the URL and string options, past the explicit
  setters, `ClientTls` and the namespace's refusals. The URL is parsed here and
  the client built with explicit setters; `clippy.toml` disallows all three.
  The AWS default chain, which `<PREFIX>_STORAGE__CREDENTIALS=chain` names and
  nothing else, reads the variables naming one of its sources alone, from the
  deployment (`signing.rs`, `READ`), never `from_env`'s whole set
  (`storage-credentials-chain-explicit.md`).
- **Classifying the probe by object_store's error variant.** A listing's 404
  arrives as `Error::Generic`, never `NotFound`; reading the status off the
  error's sentence would parse a dependency's wording.
- **Named stores (`Storage<I>`) in 7.0** — `named-instances.md`.

## 2026-10-17 — the registry joins the disallowed parsers

`object_store::registry::DefaultObjectStoreRegistry` resolves a URL it holds
no store for through `parse_url_opts` and every process variable,
`AWS_ALLOW_INVALID_CERTIFICATES` among them — a store opened past
`StorageConfig`'s refusals and `ClientTls`, as the two parsers above open one.
`clippy.toml` disallows the type beside them.

## 2026-10-17 — a presigned `PUT` binds its content type; its length waits

`presign_put` takes a `SignedPut` and folds its `content_type` into the SigV4
signature (`X-Amz-SignedHeaders=content-type;host`): the store refuses an
upload sending another type, or none, so a client can no longer store
`text/html` under a key the app serves. `content_type` is required — a caller
accepting any type writes `application/octet-stream`, a visible line — and a
value no header carries as sent is refused at the call, naming the argument.
Both presigns refuse a lifetime outside SigV4's `X-Amz-Expires`, 1 second to 7
days, which S3 would refuse only when the URL is used. `head` reads the stored
type, ETag and last write through `get_opts` with `head: true`, since
object_store's `head` keeps only `ObjectMeta`.

**Refused:**

- **Binding the length (`SignedPut::with_content_length`) in 7.0.** object_store
  0.14 refuses `content-length` among a presigned URL's signed headers
  (`RESERVED_SIGNED_HEADERS`) and leaves it out of every canonical request, so
  the field could only be a promise the store never checks. A size bound is
  read back with `head` once the upload lands. It is a minor once object_store
  signs `content-length` on a presigned URL, or a POST policy's
  `content-length-range`: `SignedPut` is `#[non_exhaustive]`.
- **Signing with a SigV4 implementation of our own, or a second signer beside
  object_store's** to reach the length: a signature improvised, or the
  bucket's URL built twice.

## 2026-11-06 — a key the store rejects refuses the boot; only a policy boots on

The reason recorded above for booting on a `403` or a `401` ("a least-privilege
policy without `s3:ListBucket` is correct") covers a policy, and the proof gave
it to every refusal: a revoked or mistyped key booted and read `up`, with one
`warn`, while every call failed. S3 tells them apart in its error document, so
the connector reads a refusal's, at most 64 KiB, and the `<Code>` decides.
`InvalidAccessKeyId`, `SignatureDoesNotMatch`, `InvalidSecurity` and any `401`
refuse the boot naming both credential variables, and read `down` on a probe.
`AccessDenied` boots on with the `warn`, and so does what names no key: a code
nobody listed, a gateway's page, no document. A boot is never refused over a word
this code cannot read. The `warn` says what is known, a `403` naming no rejected
key and most often a policy, with S3's code when a closed list holds it, so
`RequestTimeTooSkewed` is not sent to read a policy. A read of the document that
fails is what it is, an interruption: the proof retries it, since a document cut
before `</Code>` may have named a rejected key.

object_store then meets an empty body: it quotes what it meets in its error's
sentence, and this document echoes the key and the request signed. A refused boot
reaches a `main` returning it, which prints each link's own `Display`, past every
`SafeLink`, so `Refused` and `Unreachable` hold object_store's error as the
sentence `error_message` says it, never the error: its links also quote the
request's URI, and the document of a `400` or a `404`.

**Refused:**

- **Reading the code off object_store's error.** Its type is unreachable, as the
  status's is; the connector already stands where the answer is.
- **A second request to tell them apart** (a `HeadBucket`, a `GetObject` of a key
  that does not exist). Each costs every probe a request, and a policy may refuse
  those too.
- **An XML parser for one element.** The code is matched against a closed list,
  so what a parser would add is rejecting a malformed document that names no
  rejected key anyway.
- **Handing the document back to object_store.** Nothing there reads it for a
  `401` or a `403` but the sentence it writes, so all it adds is what a `{:?}` of a
  call's error would repeat.
- **Quoting the code as the store spelled it.** A line repeats a member of the
  list, never a word of the document.

**The limit.** A valid key whose policies were all removed still answers
`AccessDenied`, which nothing tells from least privilege: it boots, reads `up`,
and shows at its first call. A server speaking S3's API with a code of its own
for a rejected key reads as a policy's refusal until its code joins the list. A
call's error keeps object_store's as its source, by contract, so a `{:?}` of it
still quotes the request's URI, the key among it, and a document other than a
`401`'s or a `403`'s; only `error_message` says it without them.

## 2026-11-06 — a call's error holds the sentence too

The limit above is closed, and the contract it kept is what moved. A call's error
held object_store's as its source, and a test holding a marked key showed what that
prints: the object's path in a `{:?}`, the request's URI in each of the chain's
`Display`s, and a document other than a `401`'s or a `403`'s, whoever read the error
but `error_message`. Those errors now hold the sentence `error_message` says, as a
refused boot's already did. `downcast_ref::<object_store::Error>()` goes with it:
`source()` is what every chain reader walks, so no spelling keeps the library's error
there and out of their print. Its one everyday use, telling a key holding nothing
from a failure, is a variant, `StorageError::NotFound`, which takes no
`object_store` line in a manifest. `Init` still holds what the builder refused: no
key or request exists yet, and a test holding a marked URL, endpoint, secret and
material shows it quotes none.

**Refused:**

- **A wrapper holding object_store's error behind a redacting `Debug`, with an
  accessor to reach it.** It keeps a downcast nobody writes, at the price of an
  error holding the value and a manifest line on a private dependency.
- **A kind enum mirroring object_store's variants.** No caller decides on a
  `PermissionDenied` or a `Precondition`: an operator reads them in the sentence.

The lines follow: `key` leaves the abandoned upload's and the resumed download's,
which name the `store` and carry the trace. The operator who must reconcile a
dangling upload lists the bucket's incomplete uploads (S3's `ListMultipartUploads`)
or leaves them to its lifecycle rule; object_store could never list them anyway.

## 2026-11-08 — a key with no policy left is told from least privilege by nothing the store answers

The limit the entry on a rejected key states (2026-11-06), read off the code, is
now seen. On the dev container's RustFS
1.0.1, three keys listed the suites' bucket: one never given a policy, one
stripped of its only one, and one granted `s3:GetObject`, `s3:PutObject` and
`s3:DeleteObject` on the bucket's objects and no `s3:ListBucket`. Each was
answered `403` with the same 110-byte document, `<Code>AccessDenied</Code>
<Message>Access Denied</Message>`, and the same headers but the request id: both are
one refusal, no policy allowing `s3:ListBucket`, and a policy has no other way to
refuse it. A `GetObject` of a key that does not exist parted the third
(`404 NoSuchKey`) from the two others (`403`), only because its policy grants
`GetObject`; a write-only uploader's policy refuses it as no policy does. So the
boot keeps booting on an `AccessDenied` with its `warn`, and the first call that
policy refuses names it. Kept as a limit; `TODO.md` lists it.

**Refused, again:** the second request, which tells only the keys whose policy
grants it, and reading the key's own policies, which takes administrative rights
no application key should hold.


## 2026-12-10 — one `Put` for every upload, its user metadata signed

User metadata (S3's `x-amz-meta-<name>`, pull request #31) is a field of the
value an upload already took, so `SignedPut` became `Put` — `content_type` and
`user_metadata`, `#[non_exhaustive]` — and `put_bytes`, `put_stream` and
`presign_put` take it alike. `Put::headers` is the one function refusing it,
before any backend: a value the store would not hold as written (printable
ASCII, not blank, not padded, no two spaces in a row), a name no HTTP token
holds, two names differing by letter case alone, and past 2 KB. `head` reads
the entries back as `ObjectMetadata::user_metadata`.
`StorageError::Unsignable` became `InvalidArgument`, an argument refused
before the store whichever call took it.

- **A presigned `PUT` refuses a value holding a space or a comma**, read off
  SigV4's canonical form: a value is trimmed, each run of spaces made one, and
  a header's lines joined by commas. A value holding neither is the only
  visible-ASCII value signed as itself (`signed_as_itself`); `put_bytes` and
  `put_stream` send the one line they sign, so they keep a single space and a
  comma.
- **The 2 KB counts each header's name, `x-amz-meta-` included**: AWS documents
  the limit over each key and value, and counting the prefix accepts nothing a
  server counting it would refuse, on `memory:///` as on `s3://`.
- **An RFC 2047 encoded-word is returned as the store answers it.** A store
  keeps a value outside ASCII that way (RustFS 1.0.5 does), and `head` returns
  what the store holds.
- **The client drops from an answer the headers it never returns** before
  object_store reads them, since object_store fails a call on any holding a
  byte outside visible ASCII (`.claude/upstream/object_store.md`): the four
  entity headers from every answer, and the type and user metadata from an
  answer to a `GET`. `head`, which returns those two, fails as
  `StorageError::Head` naming the header, never its value.
- **What RustFS does with each sending of one presigned `PUT`** is the table
  `the_dev_store_answers_each_sending_of_a_presigned_put_as_recorded` holds,
  compared whole: a changed, missing or second-line signed value is `403
  SignatureDoesNotMatch`; an unsigned `x-amz-meta-*`, `x-amz-acl` or
  `x-amz-tagging` is `403 AccessDenied`; a signed value padded with spaces
  lands as signed; a type padded with a no-break space is `400
  InvalidArgument`; a user metadata value padded with one lands, kept as an
  encoded-word; an unsigned entity header outside visible ASCII is `400
  InvalidArgument`, and one within it is kept.

**Refused:**

- **A `*_with_metadata` beside each upload call.** Three calls would grow a
  twin per field a `Put` takes next; one value carries every field.
- **Decoding an encoded-word in `head`.** It would hand back a value outside
  the ASCII `Put` accepts, a decoder of a 1996 mail standard to own, and a
  value no longer the one the store holds.
- **`head` dropping an entry it cannot read**, or failing on an encoded-word: the
  first swallows what the object holds, the second hands an uploader a way to
  make an object `head` refuses.

**Limits:**

- **A presigned `PUT` binds each value it signs, up to Unicode whitespace
  padding a store's verifier may fold**: RustFS 1.0.5 then keeps the value as
  an RFC 2047 encoded-word, which `head` returns as is, so an app comparing what
  it reads with what it signed sees a mismatch, never a value of the uploader's
  choosing (`.claude/upstream/rustfs.md`).
- **A presigned `PUT` cannot forbid an entity header it did not sign**:
  `Content-Disposition`, `Cache-Control`, `Content-Encoding` and
  `Content-Language` are kept and served by a presigned `GET`. Closing it takes
  a POST policy, as the length does (its `content-length-range`, 2026-10-17
  above).
- **Only RustFS is run.** AWS S3 checks every signed header as SigV4 defines;
  another server is proved with the same table before the binding is relied on.

## 2026-12-30 — a `Put` names a cache policy, signed spaces and commas included

`Put::cache_control` is a field of the one value every upload takes, held to the
content type's rule, and `head` reads it back. The limit above narrows: a
presigned `PUT` naming a policy admits no other, and one naming none still
cannot forbid it.

- **`presign_put` takes a policy holding spaces**, which it refuses elsewhere:
  `Cache-Control` is a list of directives (RFC 9111 §5.2, RFC 9110 §5.6.1), and
  one respaced says the same. RustFS 1.0.5 keeps it as sent.
- **A space follows each of its commas, or `presign_put` refuses it.** SigV4
  joins a header's lines with bare commas, so `private,no-store` is also signed
  as two lines, and a server keeping the first alone would serve the object
  without `no-store` (RustFS answers `400 InvalidRequest`). `private, no-store`
  is signed as no split of it, whatever a server does with several lines.
  `put_bytes` and `put_stream` send the one line they sign, and take both.
- **RustFS refuses** another policy, a split or added line and none (`403
  SignatureDoesNotMatch`), as
  `a_presigned_put_lands_under_the_cache_policy_it_signs_and_no_other` records.
  A no-break space in place of a space is `400 InvalidArgument` there; a
  verifier folding Unicode whitespace that kept it would let the uploader put
  one inside the policy, where a cache may no longer read the directive.
- **`head` fails on a policy outside visible ASCII**, as on a type: an unsigned
  one is the uploader's to write where the store keeps it, and answering `None`
  would say the object has none. RustFS refuses that upload (`400
  InvalidArgument`), and a download reads the object whatever it holds. This
  reverses, for this header, what the entry of 2026-12-10 refused: an uploader
  has a way to make an object `head` refuses, where a store keeps such bytes and
  the `Put` names no policy. An app reads that failure as a refused upload and
  deletes the key.

`Content-Disposition`, `Content-Language` and `Content-Encoding` are the
family's others, each a field when an app needs it.
