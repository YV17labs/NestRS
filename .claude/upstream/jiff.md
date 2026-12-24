# jiff

## A sixtieth second is read as the fifty-ninth

- **Seen** — 1.1.1: the Temporal parser turns a second of `60` into `59`, wherever it stands
  and with no leap second there (`src/fmt/temporal/parser.rs`, `parse_second`), as Temporal
  asks. No setting refuses it.
- **Effect** — `2026-12-22T21:15:60Z` would be stored as `21:15:59Z`, a value nobody wrote.
- **Our side** — `crates/nest-rs-database/src/timestamp.rs` refuses a text whose seconds are
  `60` before jiff reads it, for a `Timestamp`, a `Time` and a `LocalDateTime`. A real leap
  second is refused too: no column holds one.
- **Canary** — none: the refusal is right whichever way jiff reads it.
- **Upstream** — not filed.
- **When fixed** — the check on the text goes, and the parser's setting takes its place.
  Minutes.
- **Ticket** —

  > **An option to refuse a leap second when parsing**
  >
  > `fmt::temporal::DateTimeParser` reads a second of `60` as `59`, whatever the instant. A
  > comment in `parse_second` says it could be configurable. For an application storing what a
  > user sends, a refusal is safer than another value: would a setting of the parser rejecting
  > `:60` be welcome?
