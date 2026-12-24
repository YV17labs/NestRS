# serde_json

## A NaN and an infinity are written as `null`

- **Seen** — 1.0.157: `serialize_f32` and `serialize_f64` write `null` for a value that is not
  finite, and answer `Ok` (`src/ser.rs`).
- **Effect** — a document would be stored holding a `null` nobody wrote, which its own type may
  then refuse to read.
- **Our side** — `crates/nest-rs-database/src/json.rs` writes the document, and where its text
  holds a `null` asks the value whether a number in it is not finite
  (`crates/nest-rs-database/src/finite.rs`): the document is then never sent.
- **Canary** — none: a serializer refusing one is met by the same refusal.
- **Upstream** — not filed, and none to file: JSON has no such number, and `null` is the answer
  `JSON.stringify` gives and serde_json chose. A program that wants a refusal asks for it.
- **When fixed** — `finite.rs` goes the day a setting of the serializer refuses one.
