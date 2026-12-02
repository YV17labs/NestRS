# reqwest

## A redirect reqwest will not follow is raised as a builder error

- **Seen** — 0.13.5: `TowerRedirectPolicy::redirect` (`src/redirect.rs`)
  answers `error::builder(e)` for a `Location` `url` does not parse and
  `error::url_bad_scheme(next_url)`, `Kind::Builder` too, for one whose scheme
  is neither `http` nor `https`, both once the request was sent and its
  dependency answered; under `https_only` it answers `error::redirect` holding
  that `url_bad_scheme` as its source. `Client::execute_request`
  (`src/async_impl/client.rs`) raises the same `url_bad_scheme`, and
  `url_invalid_uri`, before it sends anything, and `IntoUrl`
  (`src/into_url.rs`) the same shapes before a request exists. So
  `Error::is_builder()` says "raised by a builder or by the redirect policy",
  and no public predicate tells the two apart: `BadScheme` is private,
  `url::ParseError` is shared, and the URL the error holds, which differs,
  goes with `without_url()`.
- **Effect** — a resilience policy cannot read `is_builder()` as "nothing was
  sent": read so, a dependency's redirect counted nowhere, a half-open probe
  handed its turn on, and a fallback answered in its place. So a URL reqwest
  refuses before the send — unparsed, of another scheme, past `http`'s length,
  which a client's input in a path can make — says no class and counts as the
  dependency failing.
- **Our side** — `unbuilt` in `crates/nest-rs-reqwest/src/error.rs` reads a
  reqwest error as a request never built by its kind and its cause together:
  a builder error whose cause is `http`'s refusal of a header's name or value,
  which reqwest raises from `RequestBuilder::header` and `ClientBuilder`'s
  default headers and nowhere past a send; the limit is named in
  `.claude/decisions/resilience-policy.md`
  (2026-11-27, *Limits*) and on
  `docs/src/content/docs/fundamentals/calling-another-service.mdx`. On a
  reqwest bump, `src/redirect.rs` and `RequestBuilder::header_sensitive` are
  read again.
- **Canary** —
  `a_redirect_reqwest_will_not_follow_is_a_builder_error_and_no_request_unbuilt`
  (`crates/nest-rs-reqwest/tests/integration/error.rs`) asserts `is_builder()`
  of a redirect to another scheme against a live peer, so it fails the day
  that kind moves.
- **Upstream** — not filed.
- **When fixed** — `unbuilt` takes a builder error whose cause is a URL's
  refusal too, a URL refused before the send joining the refused header, and
  that limit leaves the decision and the page. It still reads the cause, never
  the kind alone: a body reqwest could not serialize is a builder error the
  decision keeps a failure (2026-11-27, *Limits*), and so is every builder
  error whose cause is no header's. An hour.
- **Ticket** —

  > **A redirect the policy refuses is `Kind::Builder`**
  >
  > `TowerRedirectPolicy::redirect` returns `error::builder(e)` when the
  > `Location` does not parse and `error::url_bad_scheme(next_url)` when its
  > scheme is not HTTP, so `Error::is_builder()` is true for a request that
  > was sent and answered, and `is_redirect()` false. A caller deciding whether
  > a failed request reached its server — a circuit breaker, a retry — cannot
  > tell it from a `RequestBuilder` error: `BadScheme` is private and the URL
  > goes with `without_url()`. Could both be `error::redirect(…)`, as the
  > `https_only` branch beside them already is?
