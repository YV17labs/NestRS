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
  valid")`), so a header the builder refused — a content type holding a
  control byte other than HTAB, such as CR, LF, NUL or DEL — panics inside the
  upload instead of failing it. HTAB and a byte beyond ASCII pass the
  builder (`HeaderValue` admits them, the latter as obs-text) and the request
  is sent.
- **Effect** — `put_bytes` or `put_stream` handed such a type panicked the task
  on `s3://`, where `memory:///` stored it.
- **Our side** — both refuse a type holding a control byte other than HTAB, or a character outside ASCII (`http` 1.6)
  before any backend (`crates/nest-rs-storage/src/client.rs`,
  `upload_attributes`), so no header object_store builds can fail.
- **Canary** — none: the refusal comes first, so object_store never meets such
  a header; `an_upload_whose_type_no_header_carries_is_refused_before_either_store`
  holds that it never does.
- **Upstream** — not filed.
- **When fixed** — nothing changes: the refusal stays, CR or LF injecting a
  header.
- **Ticket** —

  > **A header that fails to build panics a signed S3 request**
  >
  > `CredentialExt::with_aws_sigv4` calls `request.expect("request valid")` on
  > the builder's request (`aws/credential.rs:461` in 0.14.2). Passing an
  > `Attribute::ContentType` holding a newline or DEL to `put_opts`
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
- **Effect** — an object another writer of the bucket stored with such a
  header outside visible ASCII could not be read by `head`, `get_bytes` or
  `get_stream`, and the failure said only `S3`. A presigned `PUT` carrying one
  is refused by the dev container's RustFS (`400`).
- **Our side** — the store's HTTP connector drops the headers the client never
  returns before object_store reads them (`crates/nest-rs-storage/src/store.rs`,
  `drop_unreturned`): the four entity headers and every `x-amz-meta-*` from
  every answer, the type from an answer to a `GET`. `head`, which returns the
  type, fails as `StorageError::Head` on one it cannot read, its chain read off
  object_store's sentence by `answered` (`crates/nest-rs-storage/src/error.rs`):
  the store answered a `Content-Type` outside visible ASCII, never the value.
- **Canary** —
  `an_object_whose_type_is_outside_visible_ascii_is_downloaded_and_head_fails`
  (`crates/nest-rs-storage/src/client.rs`): the day object_store reads such a
  type, `head` answers `Ok` and it fails.
  `an_object_answered_with_a_header_this_client_returns_none_of_is_read_whatever_it_holds`
  holds that the others never reach object_store.
- **Upstream** — not filed.
- **When fixed** — `head` returns the type, `drop_unreturned` and the
  sentence `answered` reads may go. An hour.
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
