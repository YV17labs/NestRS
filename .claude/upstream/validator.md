# validator

## A list validated as a value files its failures under a made-up key

- **Seen** — 0.21.0: a list's `validate()` returns its failing items as
  `ValidationErrors({"_tmp_validator": List(..)})` (`src/traits.rs:34-39`,
  `:67-72`), a key that names no field. Only `ValidationErrors::merge_self`
  strips it (`src/types.rs:76-80`), so it survives wherever a list is validated
  outside a derived struct's field: an argument, an item of another list, a
  hand-written `merge`.
- **Effect** — a client refused for a list body read
  `{"_tmp_validator": {"1": {...}}}`, a library's private marker, in place of
  `{"1": {...}}`; validator's own `Display` still writes `_tmp_validator[1].name`
  in a log line.
- **Our side** — `validation_details` reads the key as a list only when it is the
  sole entry and holds a `List`, and answers by position
  (`crates/nest-rs-pipes/src/validate.rs`, `UNNAMED_LIST`). The shape is on
  `fundamentals/pipes.mdx`.
- **Canary** — `nest-rs-pipes`' unit test
  `validate::tests::upstream_validator_still_files_a_list_validated_as_a_value_under_a_made_up_key`.
- **Upstream** — not filed.
- **When fixed** — delete `UNNAMED_LIST` and `unnamed_list`; the list tests in
  `validate.rs` then pin the position-keyed shape on validator's own value. Under
  an hour.
- **Ticket** —

  > **`Validate` for collections returns errors under a `_tmp_validator` key**
  >
  > Validating a `Vec<T>` (or a slice) directly returns
  > `ValidationErrors({"_tmp_validator": List(..)})` (`src/traits.rs`). The key is
  > stripped only by `merge_self`, when the collection is a derived struct's
  > field; a caller validating the collection itself, or merging by hand, gets a
  > made-up field name in its errors, its serialization and its `Display`. Could
  > a collection's result expose its items without a synthetic field — for
  > instance a `ValidationErrorsKind::List` returned directly, or a public
  > accessor for the items?
