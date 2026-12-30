# schemars

## `required` takes no `message`

- **Seen** — 1.2.3: `#[derive(JsonSchema)]` reads `#[validate(…)]` too, and takes `required` as a
  bare word, so `#[validate(required(message = "…"))]`, which validator reads, does not compile.
- **Effect** — an `#[input]` cannot word the refusal of a missing field.
- **Our side** — `nest-rs-pipes` says the framework's sentence for `required` by its code, and
  `docs/src/content/docs/pipes/index.mdx` says what an app may word.
- **Canary** — none.
- **Upstream** — not filed.
- **When fixed** — write `required`'s sentence as the other rules' are, from the decorator, and
  drop the lookup by code. An hour.
- **Ticket** —

  > **`#[validate(required(message = "…"))]` is refused by `JsonSchema`**
  >
  > validator accepts `required(message = "…", code = "…")`. The derive reads the same attribute
  > and expects `required` alone, so a type deriving both cannot word that rule. Could it read
  > and skip the arguments, as it does for `length(min = 1, message = "…")`?
