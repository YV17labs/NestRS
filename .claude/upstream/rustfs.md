# rustfs

The dev container's S3 server, run by the storage e2e suite; not a dependency
of any crate.

## The SigV4 verifier folds Unicode whitespace in a signed value

- **Seen** — 1.0.5 (`rustfs/rustfs:1.0.5`, commit `34e6449e`): a presigned `PUT`
  signing `x-amz-meta-environment: staging`, sent with
  `\u{a0}staging`, `staging\u{a0}`, `\u{a0}staging\u{a0}` or `\u{3000}staging`,
  answers `200` and stores the value as sent, as an RFC 2047 encoded-word
  (`=?UTF-8?B?wqBzdGFnaW5n?=`); the same padding on a signed `Content-Type`
  answers `400 InvalidArgument`. SigV4's canonical form trims and folds spaces
  alone, so such a value is not signed as the bare one.
- **Effect** — a presigned `PUT`'s uploader can wrap a signed user metadata
  value in Unicode whitespace: `head` returns an encoded-word the app never
  signed. It cannot choose the value, only make it differ.
- **Our side** — the documented limit: `Put`'s and `Storage::head`'s rustdoc,
  `docs/src/content/docs/storage/transfers.mdx`, and
  `.claude/decisions/storage-port-by-url.md` (2026-12-10). `head` returns the
  value as the store answers it, never decoded.
- **Canary** — the row `a signed user metadata value padded with a no-break
  space` of `the_dev_store_answers_each_sending_of_a_presigned_put_as_recorded`
  (`crates/nest-rs-storage/tests/e2e/client.rs`): the day RustFS verifies as
  SigV4 defines, it answers `403 SignatureDoesNotMatch` and the row fails.
- **Upstream** — not filed.
- **When fixed** — the row records the refusal, and the limit leaves the
  rustdoc, the page and the decision. An hour.
- **Ticket** —

  > **SigV4 verification folds Unicode whitespace in signed header values**
  >
  > On RustFS 1.0.5, a presigned `PUT` whose signature covers
  > `x-amz-meta-environment: staging` is accepted when the request sends
  > `x-amz-meta-environment:  staging` (or the value followed by U+00A0,
  > or preceded by U+3000): the object is stored with the padded value,
  > RFC 2047-encoded. SigV4's canonical request trims leading and trailing
  > spaces and collapses sequential spaces only (AWS, *Create a canonical
  > request*), so the padded value should not match the signature. The same
  > padding on a signed `Content-Type` is answered `400 InvalidArgument`.
  > Could the verifier trim and fold ASCII spaces alone when it builds the
  > canonical headers?
