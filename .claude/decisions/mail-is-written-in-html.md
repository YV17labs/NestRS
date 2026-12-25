# A mail is written in HTML, compiled with the app

2026-12-25. A mail had plain text alone, so an app brought an engine, an inliner and a
layout for Outlook of its own. `#[mail(subject = "…", html)]` now names a file beside the
struct, read by the macro.

**What holds:**

- **The word is `html`, and the file is named by the mail**: `PostPublishedMail` is in
  `post_published.html`. A path would be a second name for one thing.
- **The grammar is Jinja's, cut to what a mail needs**: a field, `if`, `for`, `include`,
  one filter, `safe`. What is worked out is a field, set in Rust and tested there. A word
  of another engine is refused with ours in its place, and one build says every mistake.
- **A value stands where it can write nothing but itself**: among words, in an attribute
  saying one thing, as an address, or as one part of one. Nowhere else, so no escaping by
  context has to be guessed. `safe` is the one opening.
- **An address goes to the web, a mailbox or a telephone**, a value adding to no host, and
  is written as parsed: what is checked here is what the reader's client reads.
- **Each style is written on its elements as the mail is compiled**, since Gmail and others
  drop a `<style>` in some of their readers. What large clients drop is refused by name
  (caniemail.com's data of 2026-09-16).
- **A `<table>` written for Outlook is in Outlook's comments**, a padded `<div>` staying a
  `<div>` for every other client: as a table for all it lost its `max-width`, its `display`
  and what `@media` says of it.
- **The text is read off the HTML each mail holds**, as a browser hands it over, so it never
  says otherwise. `text = "…"` beside `html` takes its place.
- **`src/mails/layout.html` is the app's look**, with no line of Rust.
- **A page opening with `<!doctype html>` is another tool's**, taken as it is but for what
  runs, and for where a value stands.

**Refused, on the engine.** The same mails were written for each, the versions those of
crates.io on 2026-12-25:

| | Ours | askama 0.16.1 | maud 0.28.0 | minijinja 3.1.0 |
|---|---|---|---|---|
| A wrong name | the template's line | the derive, no place in the template | in Rust | when the mail is sent |
| `href="{{ url }}"` holding `javascript:` | refused | written | written | written |
| An element left open, a value in `style` | refused | in silence | the second in silence | in silence |
| Crates the engine brings to an app that sends mail | none | 7 | 4 | 1 |
| `cargo check` of 20 mails | 76 ms, 73 as text | 30 ms | 20 ms | 15 ms |

- **Our checks before askama**: they read elements, positions and styles, which no engine
  knows, so the file would be read twice, by two grammars. The 50 ms between the columns is
  what linking `nest-rs-mail` costs a mail in text too.
- **`html5gum`** (MIT) is the one crate added, whatever the engine: it reads the text off the
  page as the HTML standard cuts it, which a reader of ours would do less exactly.
- **`css-inline`** stands on `cssparser` and `selectors`, both MPL-2.0, which `deny.toml`
  refuses, and works as each mail is sent.
- **MJML in the framework**: its export is a page of its own, and an app that wants it
  runs it.
- **A color or a class chosen by a value**: an `{% if %}` around the element says it, and no
  value reaches a style.

**Limits:**

- No mail was looked at in Outlook, Gmail, Yahoo or Apple Mail: what they do is read in
  caniemail's data. Closing it is one mail of each kind sent to an inbox of each.
- A template created is seen once a Rust file of its crate is saved, and an error of type
  names the template's line without drawing it (`upstream/rustc.md`).
- A rule in `@media` stays in the head with `!important`, so it wins over an element's own
  style.
- A page of its own is said without its `<style>`: words a class hides there are in the text.
- Gmail shows the first 102 KB of a mail, which nothing checks.
- `safe` is trusted.

Held by the unit tests of `crates/nest-rs-mail-macros/src/template/`, by
`crates/nest-rs-mail`'s suites and by the diagnostics of `crates/nest-rs-macro-hygiene`.
