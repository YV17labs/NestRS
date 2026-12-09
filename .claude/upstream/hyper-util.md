# hyper-util

## The error of a tunnel a proxy did not open cannot be named

- **Seen** — 0.1.21: `TunnelError`
  (`src/client/legacy/connect/proxy/tunnel.rs`) is a `pub enum` of a private
  module, and `proxy/mod.rs` re-exports `Tunnel` alone, so no caller can
  downcast to it. Its `Display` writes `tunnel error: ` then one of seven
  constants, one per variant; `ConnectFailed` and `Io` hand their cause out as
  `source()`.
- **Effect** — a client cannot tell by type a proxy asking for credentials
  (`407`) from one refusing, closing or resetting: it reads the sentence, which
  any release may reword.
- **Our side** — `KNOWN` in `crates/nest-rs-reqwest/src/safe_link.rs` holds six
  of the seven sentences by their text, so a line says
  `error sending request: tunnel error: proxy authorization required`, and
  beneath the last two (`failed to create underlying connection`,
  `io error establishing tunnel`) the cause as any other is said.
  `missing destination host` is left out: reqwest 0.13.5 refuses a URL with no
  host before it reaches a connector (`src/into_url.rs`, `has_host`). On a
  hyper-util bump, `Display for TunnelError` is read again and the list moved
  with it.
- **Canary** — `a_proxy_refusing_the_tunnel_is_said_by_why_it_opened_none` and
  `a_tunnel_its_connection_failed_under_is_said_with_the_reason_the_os_gave`
  (`crates/nest-rs-reqwest/tests/integration/safe_link.rs`) meet each of the
  six through reqwest over a real socket, so a sentence reworded fails its
  row. The type made public fails nothing: it is looked for on a bump.
- **Upstream** — not filed.
- **When fixed** — `below` reads the cause as `TunnelError` and says its
  variant; the six entries leave `KNOWN`. An hour.
- **Ticket** —

  > **Export `TunnelError`**
  >
  > `client::legacy::connect::proxy::Tunnel` is public and its
  > `Service::Error` is `TunnelError`, a `pub enum` the private `tunnel` module
  > keeps: it appears in a public signature and cannot be named. A caller
  > holding a `Box<dyn Error>` from a client built on it — reqwest's, for one —
  > cannot tell a proxy asking for credentials from one that refused or closed
  > except by matching the `Display` text. Could `proxy` re-export
  > `TunnelError`, `#[non_exhaustive]` if its variants are to stay free to
  > change?

## The auto builder cannot bound an HTTP/1 head

- **Seen** — 0.1.21: `server::conn::auto::Http1Builder`
  (`src/server/conn/auto/mod.rs:721-870`) forwards `max_buf_size` and
  `max_headers`, never `max_header_size`, which hyper 1.13.0's
  `server::conn::http1::Builder` offers (`src/server/conn/http1.rs:356`). The
  read buffer is then the only bound on a head (`src/proto/h1/io.rs:174-245`):
  checked before each read, it is exact on a connection's first head, but on a
  reused one the buffer's spare capacity, which bytes 1.12.2's `reserve` grows
  past what was asked, lets a head arriving whole in the read that crosses
  `max_buf_size` be read and parsed.
- **Effect** — a request head on a reused HTTP/1 connection may reach about
  twice `MAX_HTTP1_BUFFER` (64 KiB) where its first is held to it: it is served
  when its target is under 65,535 bytes, and answered hyper's bare `414`
  otherwise (`src/proto/h1/role.rs:183-192`, `494-511`), which carries none of
  the transport's default headers.
- **Our side** — documented: `MAX_HTTP1_BUFFER`'s rustdoc
  (`crates/nest-rs-http/src/server.rs`). No workaround: such a head stays
  bounded, at about twice the buffer.
- **Canary** — `a_head_read_whole_past_64_kib_on_a_reused_connection_is_parsed`
  (`crates/nest-rs-http/src/server.rs`): with `max_header_size` set, both of its
  rows answer `431`.
- **Upstream** — not filed.
- **When fixed** — `builder()` calls `.max_header_size(MAX_HTTP1_BUFFER)`, the
  canary is rewritten to expect `431` on both rows, and the rustdoc's clause on a
  reused connection goes. An hour.
- **Ticket** —

  > **Forward `max_header_size` from `auto::Http1Builder`**
  >
  > hyper's `server::conn::http1::Builder::max_header_size` bounds the bytes of
  > a request head, but `hyper_util::server::conn::auto::Http1Builder` does not
  > offer it, so a server built on the auto builder bounds a head by
  > `max_buf_size` alone. That bound is checked before each read, so on a
  > kept-alive connection whose buffer holds spare capacity a head arriving in
  > the read that crosses it is parsed whole, up to about twice the size set.
  > Could `Http1Builder` forward `max_header_size` as it forwards `max_headers`?
