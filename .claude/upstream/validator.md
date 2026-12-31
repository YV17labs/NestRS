# validator

## A list validated as a value files its failures under a made-up key

- **Seen** — 0.21.0: a collection's `validate()` returns its failing items as
  `ValidationErrors({"_tmp_validator": List(..)})`, keyed by iteration index, a
  key that names no field: every `impl_validate_list!` container (`Vec`, slices,
  `VecDeque`, `LinkedList`, `HashSet`, `BTreeSet`, `BinaryHeap`;
  `src/traits.rs:34-39`, `:46-52`), arrays (`:67-72`), `&HashMap` and `&BTreeMap`
  (`:90-93`, `:111-114`). Only `ValidationErrors::merge_self` strips the key
  (`src/types.rs:76-80`), so it survives wherever a collection is validated
  outside a derived struct's field: an argument, an item of another list, a
  hand-written `merge`. A set's or a map's index is its iteration order, which
  for a hashed collection changes from one validation to the next and names no
  key the client sent.
- **Effect** — a client refused for a list body read
  `{"_tmp_validator": {"1": {...}}}`, a library's private marker, in place of
  `{"1": {...}}`; validator's own `Display` still writes `_tmp_validator[1].name`
  in a log line. A set's or a map's failing item is said under an index no
  client can map back to what it sent (a map's key is lost).
- **Our side** — `said` reads the key as a list only when it is the sole entry and
  holds a `List` (`UNNAMED_LIST`, `crates/nest-rs-core/src/rules.rs`, whose walks
  write it), for `validation_details` and for a config's boot error alike, which
  answer by position. The shape, and the
  set's and map's index as a limit, are on
  `docs/src/content/docs/pipes/index.mdx`.
- **Canary** — `nest-rs-pipes`' unit test
  `validate::tests::upstream_validator_still_files_a_list_validated_as_a_value_under_a_made_up_key`.
- **Upstream** — not filed.
- **When fixed** — delete `UNNAMED_LIST` and `Said::Items`; the list tests in
  `validate.rs` then pin the position-keyed shape on validator's own value. Under
  an hour.
- **Ticket** —

  > **`Validate` for collections returns errors under a `_tmp_validator` key**
  >
  > Validating a collection directly — a `Vec<T>`, a slice, an array, a set, a
  > `&HashMap` or `&BTreeMap` — returns
  > `ValidationErrors({"_tmp_validator": List(..)})` (`src/traits.rs`). The key is
  > stripped only by `merge_self`, when the collection is a derived struct's
  > field; a caller validating the collection itself, or merging by hand, gets a
  > made-up field name in its errors, its serialization and its `Display`. Could
  > a collection's result expose its items without a synthetic field — for
  > instance a `ValidationErrorsKind::List` returned directly, or a public
  > accessor for the items?
  >
  > Relatedly, a set's or a map's items are keyed by iteration index: for a
  > `HashMap` the index changes between runs and the map's key is lost, so a
  > caller cannot say which entry failed. Could a map's errors be keyed by the
  > map's own key (its `Display`, or a `Map` kind)?
