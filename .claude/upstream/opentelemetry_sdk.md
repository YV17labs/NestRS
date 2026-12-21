# opentelemetry_sdk

## Of two `Error` statuses, a span keeps the description sorting last

- **Seen** — 0.33.1: `Span::set_status` (`src/trace/span.rs`, around line 153)
  replaces the status only when the new one is greater, and `Status` derives
  `PartialOrd` (`opentelemetry` 0.33.1, `src/trace/span.rs`, around line 282),
  so two `Error`s compare by their description. The API's own doc says only the
  last call is recorded.
- **Effect** — a span given two descriptions, an `error = %e` line's value and
  the framework's cause, or two such lines, exports the one sorting last byte
  by byte (a capitalised one before every lowercase one), whichever was
  written last.
- **Our side** — the framework writes one description per unit, the last cause
  kept on the unit's span (`nest-rs-core`'s `operation_log::record_cause`,
  written by `record_error`; `.claude/decisions/client-error-is-its-line.md`);
  a line's value beside it is a documented limit, in
  `docs/src/content/docs/opentelemetry/index.mdx` (*A failed span says why*).
- **Canary** — `nest-rs-opentelemetry`'s unit test
  `linker::tests::a_units_description_and_an_error_fields_value_export_whichever_sorts_last`.
- **Upstream** — not filed.
- **When fixed** — the limit's sentence leaves the page. Minutes.
- **Ticket** —

  > **`set_status` keeps the greater of two `Error` descriptions, not the last**
  >
  > `Span::set_status` replaces the status only when `status > data.status`,
  > and `Status` derives `PartialOrd`, so `Error { description }` values
  > compare by their description: of two errors set on one span, the one
  > sorting last byte by byte is exported, whichever was set last. The
  > API's documentation of `Status` says only the value of the last call is
  > recorded. Could `set_status` rank the variants alone (`Ok > Error >
  > Unset`), so a later `Error` replaces an earlier one?
