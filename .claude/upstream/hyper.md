# hyper

## The HTTP/2 server sends the body of a `204` and of a `304`

- **Seen** — 1.13.1: `H2Stream::poll2` (`src/proto/h2/server.rs:517-527`) reads no status: a body
  not at its end has its `Content-Length` set and its `DATA` sent. The HTTP/1 encoder leaves a
  `204`'s and a `304`'s out (`src/proto/h1/role.rs:539-557`). Neither does so for a `205`, whose
  content RFC 9110 §15.3.6 forbids too.
- **Effect** — a client refuses the stream. curl on nghttp2 answers a `204` holding `hello` with
  `Invalid HTTP header field was received: name: [content-length], value: [5]`, and a `304` with
  `HTTP/2 stream 1 was not closed cleanly: PROTOCOL_ERROR`. A `205`'s body is read.
- **Our side** — `without_content` (`crates/nest-rs-http/src/response_body.rs`), run by the edge on
  each final answer. A `304` over HTTP/1 states no `Content-Length` once its body is empty, which
  hyper drops there (`src/proto/h1/role.rs:803-821`): the field is optional.
- **Canary** — none: the edge empties the body whatever hyper does, and `205` on both versions needs
  it.
- **Upstream** — not filed.
- **When fixed** — nothing goes: `205` stays ours, and the access line counts no byte unsent.
- **Ticket** —

  > **The HTTP/2 server sends content on a `204` and a `304`**
  >
  > Over HTTP/1, `Server::can_have_body` keeps a service's body off the wire for a `204` and a
  > `304`. Over HTTP/2, `H2Stream` sends it, and sets `content-length` from its size hint, so a
  > service answering `204` with a body that is not empty works over HTTP/1 and is refused over
  > HTTP/2 by nghttp2: RFC 9110 §8.6 forbids `Content-Length` in a `204`. Could the HTTP/2 server
  > end the stream on the head for these statuses, as HTTP/1 does?
