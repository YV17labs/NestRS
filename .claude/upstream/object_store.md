# object_store

## A retried request does not say it is one

- **Seen** — 0.14.2: the retry loop sends a failed request again through the
  `HttpService` a connector built, as a request of its own; nothing it hands
  the service says which attempt it is.
- **Effect** — the HTTP conventions' `http.request.resend_count` cannot be read
  off the request a client sends.
- **Our side** — storage infers it: the witnessed unit keeps its last failed
  sending, its method and address hashed and never kept, and the next request
  alike is its retry (`crates/nest-rs-storage/src/store.rs`, `resends_of`). Two
  requests alike that the app itself sends after a failure read as a retry.
- **Canary** — none: the inference holds whatever object_store hands over.
- **Upstream** — not filed.
- **When fixed** — read the attempt off the request and drop the inference and
  its task-local. An hour.
- **Ticket** —

  > **Expose a request's retry attempt to an `HttpService`**
  >
  > `RetryableRequest` sends each attempt through the `HttpService` a connector
  > built, but an attempt cannot tell it is a retry, nor which one. An
  > application recording its client requests as OpenTelemetry's HTTP
  > conventions ask (`http.request.resend_count`) has to guess by comparing
  > requests. Could the retry loop put the attempt number in the request's
  > extensions (or a header the service may strip) before each send?

## A header that fails to build panics the signed request

- **Seen** — 0.14.2: `CredentialExt::with_aws_sigv4` unwraps the request its
  builder holds (`src/aws/credential.rs:461`, `request.expect("request
  valid")`), so a header the builder refused — a content type holding CR, LF
  or DEL — panics inside the upload instead of failing it. A byte beyond ASCII
  passes the builder as obs-text and reaches the store.
- **Effect** — `put_bytes` or `put_stream` handed a type holding CR, LF or DEL
  panicked the task on `s3://`, where `memory:///` stored it.
- **Our side** — every upload's `Put` is refused before any backend
  (`crates/nest-rs-storage/src/put.rs`, `Put::headers`), so no header object_store
  builds can fail.
- **Canary** — none: the refusal comes first, so object_store never meets such
  a header; `an_upload_no_header_carries_reaches_no_store` holds that it never
  does.
- **Upstream** — not filed.
- **When fixed** — nothing changes: the refusal stays, the store not holding
  such a value as written.
- **Ticket** —

  > **A header that fails to build panics a signed S3 request**
  >
  > `CredentialExt::with_aws_sigv4` calls `request.expect("request valid")` on
  > the builder's request (`aws/credential.rs:461` in 0.14.2). Passing an
  > `Attribute::ContentType` holding CR, LF or DEL to `put_opts`
  > makes the builder's `header()` fail, and the upload panics instead of
  > returning an error. Could the builder's error be returned as an
  > `Error::Generic` (or a dedicated variant) instead?

## A read fails on an answer header outside visible ASCII

- **Seen** — 0.14.2: `get_attributes` (`src/client/get.rs:356`) reads
  `Cache-Control`, `Content-Disposition`, `Content-Encoding`,
  `Content-Language`, `Content-Type` and every `x-amz-meta-*` with
  `HeaderValue::to_str`, and fails the call on any holding a byte outside
  visible ASCII, a `GET` as much as a `HEAD`, through `GetResultError`, a
  private type (`:109`) whose sentence is all a caller gets.
- **Effect** — an object whose header a presigned `PUT`'s uploader, or any
  writer of the bucket, set outside visible ASCII could not be read by `head`,
  `get_bytes` or `get_stream`, and the failure said only `S3`.
- **Our side** — the store's HTTP connector drops the headers the client never
  returns before object_store reads them (`crates/nest-rs-storage/src/store.rs`,
  `drop_unreturned`): the four entity headers from every answer, the type and
  user metadata from an answer to a `GET`. `head`, which returns those two,
  fails as `StorageError::Head`, its chain read off object_store's sentence by
  `UNREAD_HEADERS` (`crates/nest-rs-storage/src/error.rs`), naming the header,
  never its value.
- **Canary** —
  `an_object_answered_with_a_header_outside_visible_ascii_is_downloaded_and_head_fails_saying_what_it_holds`
  (`crates/nest-rs-storage/src/client.rs`): the day object_store reads such a
  value, `head` answers `Ok` and it fails.
- **Upstream** — not filed.
- **When fixed** — `head` returns the value, `drop_unreturned` and
  `UNREAD_HEADERS` go, and `StorageError::Head` no longer says a header is
  unread. An hour.
- **Ticket** —

  > **`get` fails on a response header outside visible ASCII**
  >
  > `get_attributes` (`client/get.rs` in 0.14.2) converts each attribute header
  > with `HeaderValue::to_str` and fails the whole `get_opts` — a `HEAD` and a
  > `GET` alike — when one holds a byte outside visible ASCII, which RFC 9110
  > §5.5 allows as `obs-text`. An object whose `Content-Disposition` or user
  > metadata a client set to UTF-8 then cannot be read at all, and the error,
  > `GetResultError`, is private. Could such a value be kept as bytes (or
  > lossily), or the attribute skipped, rather than failing the read? A public
  > error variant naming the header would help too.

## The signer folds Unicode whitespace in a signed value

- **Seen** — 0.14.2: `canonicalize_headers` (`src/aws/credential.rs:522`) trims
  each value with `str::trim` and folds it with `split_whitespace`
  (`append_normalized_whitespace_value`, `:507`), both Unicode whitespace;
  SigV4's canonical form trims and folds spaces alone.
- **Effect** — a value padded with a no-break space signs as the bare one, so
  a presigned `PUT` signing `staging` is also signed for `\u{a0}staging`, which
  a store folding as object_store does accepts.
- **Our side** — `Put` signs printable ASCII alone, and `presign_put` refuses a
  value holding a space or a comma (`crates/nest-rs-storage/src/put.rs`,
  `signed_as_itself`); two property tests,
  `a_presigned_put_signs_a_value_exactly_when_no_other_field_value_is_signed_as_it`
  and
  `a_verifier_folding_every_unicode_whitespace_admits_a_signed_value_or_one_no_client_reads`,
  hold what is signed as what. The padding a store's verifier admits is the
  documented limit (`.claude/decisions/storage-port-by-url.md`, 2026-12-10;
  `.claude/upstream/rustfs.md`).
- **Canary** — none: the signer's folding is not observable from the URL.
- **Upstream** — not filed.
- **When fixed** — nothing changes here while a store's verifier folds as well.
- **Ticket** —

  > **SigV4 canonical headers fold Unicode whitespace**
  >
  > `canonicalize_headers` (`aws/credential.rs` in 0.14.2) trims values with
  > `str::trim` and folds them with `split_whitespace`, both Unicode-aware, while
  > SigV4's canonical request trims leading and trailing spaces and collapses
  > sequential spaces only. A header value holding U+00A0 or U+3000 therefore
  > signs as a value the specification tells apart from it. Could the canonicalization trim
  > and fold ASCII spaces alone, as the specification defines?
