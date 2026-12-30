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
  `drop_unreturned`): the three entity headers no call returns from every
  answer, the type, `Cache-Control` and user metadata from an answer to a
  `GET`. `head`, which returns those three, fails as `StorageError::Head`, its
  chain read off object_store's sentence by `UNREAD_HEADERS`
  (`crates/nest-rs-storage/src/error.rs`), naming the header, never its value.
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

## An address its request builder refuses panics the request

- **Seen** — 0.14.2: `RetryableRequestBuilder::send` builds each request from
  the address it was handed and `expect`s it (`client/retry.rs`, `"request must
  be valid"`); the reqwest service unwraps the URI it parses back
  (`client/http/connection.rs`), and the credential providers build their
  request URLs by formatting strings (`aws/credential.rs`). Nothing is checked
  when the builder is built.
- **Effect** — an endpoint, a region or a credential URI the HTTP client cannot
  dial (`REGION=eu-west-1:`, a port past 65535, a trailing space) builds a
  store, then panics its first request, the boot's proof included.
- **Our side** — every address the store or a fetch dials is parsed at boot the
  two ways the client parses it, and refused naming the variable that wrote it
  (`crates/nest-rs-storage/src/address.rs`, `Address`): the endpoint, AWS's S3
  and STS addresses built from the region, the container URIs,
  `AWS_ENDPOINT_URL_STS`.
- **Canary** — `address::tests::an_address_is_read_as_the_http_client_reads_it`
  holds the values that panic it today.
- **Upstream** — not filed.
- **When fixed** — keep `Address`: its refusal names the variable, which a
  library error cannot. Drop the second parse once the service stops unwrapping.
- **Ticket** —

  > **An invalid endpoint or credential URL panics the first request instead of
  > failing the build**
  >
  > `RetryableRequestBuilder::send` calls `expect("request must be valid")` on
  > the request built from the configured address, so an endpoint such as
  > `https://minio:9000x`, or a region that makes
  > `https://s3.{region}.amazonaws.com` unparsable (`eu-west-1:`), panics the
  > task on the first request. Could `AmazonS3Builder::build` parse the
  > endpoint, the STS endpoint and the metadata and container URLs it will
  > format, and return `Error::Generic` for one `http::Uri` refuses?

## No option refuses a proxy or a redirect

- **Seen** — 0.14.2: `ClientOptions` sets a proxy (`proxy_url`,
  `proxy_excludes`) but cannot refuse the ones reqwest reads from
  `HTTP_PROXY`, `HTTPS_PROXY` and `ALL_PROXY`, and sets no redirect policy:
  reqwest's default follows up to ten.
- **Effect** — a plaintext credential fetch to a link-local or loopback address
  would go through any proxy the process names, and follow a redirect to
  another host, carrying an EKS Pod Identity token or reading an instance's
  role from wherever the answer points.
- **Our side** — a plaintext fetch dials through a client built here, with no
  proxy, no redirect followed, a one-second connect bound and each request
  bounded (`crates/nest-rs-storage/src/signing.rs`, `Dialed::Direct`); a fetch
  over `https://` and the store's own requests keep object_store's client.
  "Redirects are object_store's" stays a limit on `/storage/`.
- **Canary** —
  `signing::tests::a_plaintext_fetch_dials_its_address_whatever_proxy_the_process_names`
  and `a_plaintext_fetch_follows_no_redirect_and_refuses_it_at_once`.
- **Upstream** — not filed.
- **When fixed** — set the options on the connector object_store builds and
  drop `Dialed::Direct`. An hour.
- **Ticket** —

  > **`ClientOptions`: refuse the environment's proxies, and set the redirect
  > policy**
  >
  > Credential fetches to the instance metadata service or the ECS and EKS
  > credential endpoints are plaintext requests to a link-local address. Today
  > they go through any proxy `HTTP_PROXY`/`ALL_PROXY` names and follow
  > redirects, since `ClientOptions` can add a proxy but not refuse one
  > (`reqwest::ClientBuilder::no_proxy`) and sets no
  > `redirect::Policy`. Could `ClientOptions` expose both, and
  > `metadata_options()` refuse proxies and redirects by default?

## A credential fetch's error quotes its endpoint and its document

- **Seen** — 0.14.2: a failed fetch's error (`aws/credential.rs`, the
  providers' `Error`) says the endpoint's URL, and the retry error the body the
  endpoint answered.
- **Effect** — a refusal printed whole repeats the container credential URI,
  whose path may be the token's, and an STS or metadata document.
- **Our side** — the fetch's connector keeps what the endpoint did and empties
  a refusal's body before object_store reads it; the provider answers a
  `FetchFailed` naming the source and the status in place of the library's
  error (`crates/nest-rs-storage/src/signing.rs`, `Fetch`, `Chain`).
- **Canary** — `signing::tests::an_instance_refusing_its_token_is_a_failed_fetch_every_attempt_would_meet`
  asserts no address in the sentence.
- **Upstream** — not filed.
- **When fixed** — the connector's bookkeeping stays: it also tells the fetch's
  answer from the bucket's. Drop the emptied body.
- **Ticket** —

  > **Credential provider errors include the endpoint URL and the response
  > body**
  >
  > When fetching credentials from STS, IMDS or a container endpoint fails, the
  > error's `Display` includes the full URL and the response body. Applications
  > that log errors whole then log the container credentials URI and whatever
  > document the endpoint returned. Could these errors name the provider and the
  > status, and keep the URL and body out of `Display`?

## STS's address is built from the bucket's region

- **Seen** — 0.14.2: without `AWS_ENDPOINT_URL_STS`, the web identity provider
  exchanges its token at `https://sts.{region}.amazonaws.com`, `region` being
  the store's (`aws/builder.rs`), even beside a custom S3 endpoint.
- **Effect** — a region naming another host (`other.example/x`) sends the web
  identity token there; one the request builder refuses panics the fetch (see
  above).
- **Our side** — under `chain`, a web identity with no STS endpoint checks that
  address as the store checks S3's and refuses naming `<PREFIX>_STORAGE__REGION`
  and `AWS_ENDPOINT_URL_STS` (`crates/nest-rs-storage/src/signing.rs`, `open`).
- **Canary** —
  `signing::tests::a_region_building_another_sts_host_is_refused_before_the_token_is_sent`.
- **Upstream** — not filed.
- **When fixed** — keep the check: it names the variable.
- **Ticket** —

  > **The default STS endpoint is formatted from an unvalidated region**
  >
  > `https://sts.{region}.amazonaws.com` is built by string formatting, so a
  > region such as `other.example/x` sends the web identity token to
  > `other.example`. Could the builder validate the region as a DNS label
  > sequence before using it in a host, for S3 and STS alike?

## STS's throttling is not retried

- **Seen** — 0.14.2: the retry loop retries a `5xx`, a `408`, a `429` and a
  connection failure; STS answers `400` for `Throttling`, `ThrottlingException` and
  `IDPCommunicationError`, which its documentation calls transient, and the
  token exchange fails at once.
- **Effect** — a throttled exchange fails the fetch, and without a reading of
  its code, a boot as if every attempt would.
- **Our side** — the fetch's connector reads the `<Code>` of a refusal's
  bounded document; a fetch meeting one of those codes may clear, so the boot's
  proof retries it within the budget (`crates/nest-rs-storage/src/signing.rs`,
  `TRANSIENT_CODES`). A call meeting one fails at once.
- **Canary** —
  `store::tests::an_sts_refusal_naming_a_code_that_may_clear_is_retried_within_the_budget`.
- **Upstream** — not filed.
- **When fixed** — object_store's own retry covers a call too; our reading
  stays for the boot's sentence.
- **Ticket** —

  > **Retry STS `Throttling` and `IDPCommunicationError` in the web identity
  > provider**
  >
  > `AssumeRoleWithWebIdentity` returns HTTP 400 with `<Code>Throttling</Code>`
  > (or `ThrottlingException`) under load, and `IDPCommunicationError` when it
  > cannot reach the identity provider; AWS SDKs retry both. object_store
  > treats them as permanent. Could the web identity request retry a 400 whose
  > error code is one of these?

## No IPv6 metadata mode short of an arbitrary endpoint

- **Seen** — 0.14.2: the instance provider asks `metadata_endpoint`,
  `http://169.254.169.254` by default; the only way to reach EC2's IPv6 address
  is to set that endpoint to any URL (`AWS_METADATA_ENDPOINT` through
  `from_env`). `AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE` and
  `AWS_EC2_METADATA_SERVICE_ENDPOINT`, the SDKs' names, are not read.
- **Effect** — an IPv6-only instance cannot sign as its role unless the
  deployment may point the credential request anywhere.
- **Our side** — the store reads `AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE`
  (`IPv4` or `IPv6`) and `AWS_EC2_METADATA_SERVICE_ENDPOINT`, accepted only
  when it is one of the two fixed addresses and agrees with the mode, and hands
  object_store that address; `AWS_METADATA_ENDPOINT` is never read
  (`crates/nest-rs-storage/src/signing.rs`, `resolve`).
- **Canary** —
  `signing::tests::an_instances_endpoint_or_its_mode_picks_its_link_local_address_and_nothing_else`.
- **Upstream** — not filed.
- **When fixed** — hand object_store the mode and drop the two addresses.
- **Ticket** —

  > **Support `AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE` for IMDS**
  >
  > AWS SDKs select `http://[fd00:ec2::254]` when
  > `AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE=IPv6`. object_store only offers
  > `metadata_endpoint`, an arbitrary URL. Could the builder take an endpoint
  > mode (`IPv4`/`IPv6`) choosing between the two documented addresses?

## When a cached credential is fetched again is private

- **Seen** — 0.14.2: `TokenCache` hands the credentials it holds until they
  lapse within `min_ttl`, 300 s by default, and fetches again past it; the
  field and its default are crate-private (`client/token.rs`).
- **Effect** — a provider wrapping object_store's cannot ask whether a call
  would fetch, so every call takes the lock a fetch runs under.
- **Our side** — the chain's provider hands the credentials it last saw
  fetched without the lock while their expiry is further than its own copy of
  that bound (`crates/nest-rs-storage/src/signing.rs`, `REFETCHED_WITHIN`). A
  smaller `min_ttl` upstream only sends more calls through the lock; a larger
  one would have the fast path hand credentials object_store would refresh.
- **Canary** — none: read `min_ttl`'s default when the version moves.
- **Upstream** — not filed.
- **When fixed** — read the bound, or ask the cache, and drop the copy.
- **Ticket** —

  > **Expose `TokenCache`'s refresh threshold, or a non-blocking peek**
  >
  > A `CredentialProvider` wrapping one of object_store's AWS providers cannot
  > tell whether a call will refresh (`min_ttl`, 300 s, is private), so it
  > cannot avoid serialising calls on cached credentials. Could the threshold be
  > public, or the cache offer a lock-free read of a token still valid past it?
