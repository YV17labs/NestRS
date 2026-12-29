# rust-i18n

## A `%` not followed by a name makes the next `{name}` a value

- **Seen** — 4.2.4: `replace_patterns` hands a text holding a `%` that no `{` follows to
  `replace_patterns_legacy`, whose state stays "after a percent" past any other character
  (`src/lib.rs`, `replace_patterns_impl`), so `50% of {id}` given `id = 3` is `50% of3`: a name
  written without its `%` is filled, and the space before it lost.
- **Effect** — a text holding a real percentage and a brace is said wrong, silently.
- **Our side** — `t!` refuses a text holding `{name}` where `%{name}` was meant, naming its file
  (`crates/nest-rs-i18n-macros/src/`), so no such text reaches the filling.
- **Canary** — `nest-rs-i18n`'s unit test
  `sentence::tests::upstream_rust_i18n_still_fills_a_name_after_any_percent`.
- **Upstream** — not filed.
- **When fixed** — the refusal stays, for the reader who forgot a `%`; the canary leaves.
- **Ticket** —

  > **`replace_patterns` fills `{name}` after any earlier `%`**
  >
  > `replace_patterns("50% of {id}", &["id"], &["3"])` returns `50% of3`. A `%` followed by
  > anything but `{` sends the text to the legacy path, which keeps its "saw a percent" state
  > until the next `{`. The space before the brace is dropped too. Resetting the state on any
  > character other than `{` would leave the text as written.

## A list, and a null, read as an empty text

- **Seen** — 4.2.4: `try_load_locales` returns `""` for a TOML array, a JSON array and a JSON
  `null`, with no error.
- **Effect** — a sentence is said as nothing.
- **Our side** — `t!` refuses an empty text, saying it may be a list.
- **Canary** — `nest-rs-i18n-macros`' unit test
  `t::tests::a_folder_holding_a_mistake_is_refused_whichever_sentence_is_called`, for the list.
- **Upstream** — not filed.
- **When fixed** — reword the refusal, which then says only that the text is empty.
- **Ticket** —

  > **A list or a null in a locale file is read as an empty string**
  >
  > `greeting = ["Hello"]`, or `"greeting": null` in JSON, loads as `greeting = ""`. Could
  > `try_load_locales` refuse a value that is no text, number or boolean, naming its key?

## A value that is no quoted text changes on the way in

- **Seen** — 4.2.4: `version = 1.10` in TOML is read as `1.1`, and a JSON key written twice keeps
  the last text, both with no error.
- **Effect** — a sentence is said otherwise than its file reads.
- **Our side** — none: the reader returns the text alone. Every example of `/i18n/` quotes its
  texts.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — nothing here.
- **Ticket** — a strict mode of `try_load_locales` refusing an unquoted number and a repeated key.

## No text can hold the words `%{name}`

- **Seen** — 4.2.4: the format has no escape for a placeholder.
- **Effect** — a sentence cannot show a reader the words `%{name}`.
- **Our side** — none; the call gives them as a value.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — nothing here.
- **Ticket** — an escape, `%%{name}`.

## `cargo i18n` reads a counted sentence as untranslated

- **Seen** — 4.2.4: it looks for the key `posts.drafts` a call names, finds `posts.drafts.one`,
  reports it missing and writes a `TODO.yml` in `locales/`.
- **Effect** — that file is YAML, so the next build refuses the folder.
- **Our side** — the tool is recommended nowhere: the compiler names what is missing.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — nothing here.
- **Ticket** — none: plurals are not its feature (its issue 65).
