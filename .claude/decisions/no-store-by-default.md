# A response stating no Cache-Control is sent no-store

2026-12-09. `HttpSecurityHeaders::cache_control` defaults to `no-store`, written
like every default header on an answer stating none (`HttpSecurityHeaders`'
rustdoc, `/http/#setting-the-security-headers`). `<PREFIX>_HTTP__SECURITY_HEADERS_CACHE_CONTROL` sets
another value or `off`.

**Why.** Security, by the standards. OWASP's REST Security Cheat Sheet asks
`Cache-Control: no-store` on every API response. RFC 9111 §4.2.2 lets a cache
keep a `200`, a `404` or a `301` that states nothing, by heuristic, and §3.5
shields from a shared cache only a request carrying `Authorization`, not one a
cookie or a forwarded identity authenticates. A response a developer forgot to
mark would otherwise be one a CDN may serve to the next user: the framework
closes it by default, and caching is the visible line a route writes. Off by
default, every route would have to say it, a cross-cutting concern the
developer hand-manages (`AGENTS.md`, *Identity*).

It joins `HttpSecurityHeaders` rather than a config of its own: it is one more
header a deployment sets once for every response, read and validated through
the same table, and OWASP's Secure Headers list names it beside the others.
A `304` takes it as every status does (`default-headers-read-no-status.md`).

**Refused:**

- **`no-cache`, or `private`, as the default.** `no-cache` lets every cache
  store the response and `private` lets the browser's; both keep a copy of
  what an authenticated response held, which the cheat sheet's `no-store`
  forbids.
- **Writing it only on authenticated answers.** The transport cannot tell one
  from its headers alone (a cookie, a forwarded principal), and a guess would
  leave uncovered the `404` a cache keeps by heuristic.
- **Leaving the edge's own answers out.** The router's `404` and `405` are
  cacheable by heuristic as a handler's are (RFC 9110 §15.1), and one header
  policy holds for every answer the transport writes.
- **A per-route opt-in attribute.** `#[response_header("cache-control", …)]`
  already states a route's own value; a second way would be two for one
  concern.
