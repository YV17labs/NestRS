# multer

## A form is read as fast as its body comes, and searched again at each read

- **Seen** — 3.1.0: `StreamBuffer::poll_stream` takes every frame that is ready,
  whatever it already holds (`src/buffer.rs:32-58`), and `poll_next_field` calls
  it first, a part never read whole included (`src/multipart.rs`). Until the first
  boundary, then a part's blank line, is found, `read_to` and `read_until` search
  the whole buffer from its start at each poll (`src/buffer.rs`).
- **Effect** — a part streamed into a slow sink is gathered in memory as fast as
  its body is ready, a decompressed one above all. And a preamble or a part's
  headers that never end cost the square of their length, one search a read off
  the socket: 16 MiB sent plain takes seconds in a debug build.
- **Our side** — `crates/nest-rs-http/src/multipart.rs`: `Metered` and `Room` give
  the parser 64 KiB past what its reader took, and refuse a body where that many
  hold no part, nor the end of its headers; `Dropped` reads a part let go before
  its end. The search repeated at each read of a slow body stays, over 64 KiB at
  most: 60 ms of a release build where each read brings one byte.
- **Canary** — none: what it takes is bounded by our own wrapper.
- **Upstream** — not filed.
- **When fixed** — `Room`, `Metered` and `Dropped` go, and `Field` holds its part
  bare. An hour.
- **Ticket** —

  > **The parser buffers ahead of its reader, and rescans its buffer at each poll**
  >
  > `StreamBuffer::poll_stream` loops until its stream is pending, so a field read
  > slowly has the rest of a ready body buffered: could it stop once it holds
  > enough to answer, 64 KiB for instance? And `read_to` / `read_until` search the
  > whole buffer at each poll, so a preamble or headers of `n` bytes arriving in
  > `k` reads cost `n * k`: could the buffer remember how far it was searched?
