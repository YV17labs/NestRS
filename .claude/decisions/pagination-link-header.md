# The next page is a `Link`, as RFC 8288 writes it

Settled on 2026-10-08, under the owner's mandate to decide the OpenAPI audit's
open questions by the project's values. A `#[crud]` list named its next cursor
in `x-next-cursor`: an `X-` field RFC 6648 retired in 2012, which no client
library recognises. Standards decided: the list answers
`Link: </posts?first=20&after=<cursor>>; rel="next"` (RFC 8288, and the IANA
`next` relation), as GitHub's and GitLab's APIs do. The target is a relative
reference built on the path the caller addressed, so a global prefix and a
version survive and the client-controlled `Host` is never named. The last page
carries none.

**Refused:**

- **An envelope body** (`{ items, next_cursor }`): the body stays a flat array
  because response masking works row by row on the exposed type
  (`data-layer.md`, *Response masking*); an envelope would make every edge's
  mask unwrap it.
- **Keeping `x-next-cursor` beside `Link`**: two names for one fact, and the
  break belongs in the major that makes it (7.0).

Reopened when a list carries a filter the link must also carry — then the link
keeps the caller's query whole (the entry of 2026-12-30).

## 2026-10-22 — a cursor no page issued is refused, and its text stays the key's

`after` was read with `Uuid::parse_str(..).ok()` at all three edges reading it
(the HTTP and GraphQL `#[crud]` lists, an auto-resolved relation), so a
truncated or mangled cursor answered `200` with the first page, and a sync loop
following `next` re-read the whole collection. The cursor is now a type,
`PageCursor`, parsed at the edge; one no page issued is the edge's client error
— HTTP's `400` through its `pipe_error`, GraphQL's `INVALID_ARGUMENT` field
error, the one a malformed id answers there — and an empty `after` is the first
page, so a client templating `?after=` on its first call still works. The refusal names the parameter, never the value
(`payload-never-quoted.md`).

**Refused:** an opaque, base64url cursor. The GraphQL list's protocol is "pass
back the last `id`" — it returns a plain list, no cursor to pass back — so an
encoded cursor would force a Relay connection on every `#[crud]` list, a schema
change for every client, and the masking cost an envelope body was refused for
above. The type gives the Rust side room: a later key type's cursor is that
key's own text, added beside `From<Uuid>`, and a keyset order other than the
primary key reopens this.

## 2026-10-30 — the link is written by a typed answer

The rule above holds; what writes it moved. A list returns
`Paginated<Json<Vec<T>>>`, which marks its response with the next page, and
the route's tail writes the `Link` on the path the caller addressed, as
`set_next_link` built it — so a hand-written list takes no `&Request` and the
document declares the `Link` off the return type, where it declared one only
for `#[crud]`'s internal marker. `set_next_link` and `caller_path` left the
public API (`crud-reads-the-service.md`).

## 2026-10-31 — written whoever answers

The `Link` is written by every tail that runs a developer's code — a route's,
a self-mount entry's, a route registered by hand — not by the `#[routes]` tail
alone, and the document reads the body inside `Paginated` by its type, an
alias included (`crud-reads-the-service.md`, its entry of this date, under the
owner's agreement to the identity audit's second pass, 2026-10-31).

## 2026-12-30 — the link keeps its caller's query

A list filtering by `?tag=` linked a next page without it, so a client following
the link read rows its filter excludes. Correctness decided: the target's query
is the caller's, pair by pair as they spelled it, but for each pair whose decoded
name is `first` or `after`, which this page's own two replace at the end. A byte
RFC 3986 §3.4 allows in no query is percent-encoded, since `http::Uri` takes more
and the header holds a URI: it decodes to the same value. A `,` or a `;` stays,
which RFC 8288 reads inside the `<…>` and which a route may read undecoded. The
path stays as sent, UTF-8 included: the router matches a literal segment
undecoded.

**Limits.** A token a caller put in the query comes back in the header of its
answer. The request line had already given it to whoever keeps either, but for a
shared cache keyed on less than the query, which would hand one caller's link to
another. The head grows with the query, past what a proxy buffers by default for
a filter of several kilobytes; a link without the filter would be a wrong page,
and none a false end.
