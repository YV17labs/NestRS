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
  valid")`), so a header the builder refused — a content type holding CR, LF,
  DEL or a byte beyond ASCII — panics inside the upload instead of failing it.
- **Effect** — `put_bytes` or `put_stream` handed such a type panicked the task
  on `s3://`, where `memory:///` stored it as written.
- **Our side** — both refuse a type no header carries before any backend
  (`crates/nest-rs-storage/src/client.rs`, `upload_attributes`), so no header
  object_store builds can fail.
- **Canary** — none: the refusal comes first, so object_store never meets such
  a header; `an_upload_whose_type_no_header_carries_is_refused_before_either_store`
  holds that it never does.
- **Upstream** — not filed.
- **When fixed** — nothing changes: the refusal stays, the store not holding
  such a value as written.
- **Ticket** —

  > **A header that fails to build panics a signed S3 request**
  >
  > `CredentialExt::with_aws_sigv4` calls `request.expect("request valid")` on
  > the builder's request (`aws/credential.rs:461` in 0.14.2). Passing an
  > `Attribute::ContentType` holding a newline or a non-ASCII byte to `put_opts`
  > makes the builder's `header()` fail, and the upload panics instead of
  > returning an error. Could the builder's error be returned as an
  > `Error::Generic` (or a dedicated variant) instead?
