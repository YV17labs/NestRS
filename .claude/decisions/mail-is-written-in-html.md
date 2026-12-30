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
- A template, a translation or an image created is seen once a Rust file of its crate is saved, and an error of type
  names the template's line without drawing it (`upstream/rustc.md`).
- A rule in `@media` stays in the head with `!important`, so it wins over an element's own
  style.
- A page of its own is said without its `<style>`: words a class hides there are in the text.
- Gmail shows the first 102 KB of a mail, which nothing checks.
- `safe` is trusted.
- A pushed mail holds about 1.5 MiB of images and files, a job's 2 MiB once written: a larger one
  is stored, or an address.
- An image is hashed at each mail made, 0.3 ms a megabyte.
- `preview` names a stored image without showing it: nothing reads the storage there.
- The layout is not mirrored for a language written from right to left: an app writes
  `layout.ar.html` with `dir="rtl"`.

## 2026-12-25 — a mail in its reader's language

- **The languages are listed on `subject`**, `subject("en" = "…", "fr" = "…")`, the mail's own
  first, so each missing translation is a compile error, and so is a translation no `subject`
  names. Found by what stands in the folder alone, a file forgotten would be a mail in the
  wrong language, in silence.
- **The field `language` says which is read**: the reader's, else the next wider, else the first
  (RFC 4647 §3.4). It is a field like any other, since the worker sending the mail knows no
  request's language.
- **What a mail includes falls back to the file with no language**, its layout and its images
  too: a footer without words has one file. A mail's own page never does.
- **A field one language writes and another does not is not refused**: it can be meant, and
  `preview` shows it.

## 2026-12-25 — an image travels with the mail

- **`<img src="logo.png">` names a file, and `src="{{ code }}"` a field holding a
  `MailAttachment`**: the word HTML has, no function to call and no `cid:` to write. Each goes
  in a `multipart/related` beside the page (RFC 2387, RFC 2392), under an identifier read off
  its content, so one image shown twice is carried once.
- **A PNG, a JPEG or a GIF, told by its first bytes**, a file as the mail is compiled and a field
  as it is made: a name can say what the file is not, and the large clients show neither every
  WebP nor an SVG. A stored one is told by its name's type, since nothing reads it before the
  mail leaves.
- **`alt` and `width` are required**: the first is the image's words in the text, and Outlook
  draws every pixel of an image with no second.
- **An image under an `{% if %}` that says no is sent nowhere**, neither shown nor as a file: its
  field is one the template writes.

## 2026-12-25 — a mail is looked at in a folder

- **`file:///` keeps each mail as a page and its `.eml`, in a folder, in place of a route of the
  app**: a route serves every mail of the machine, a reset link included, to whatever reaches its
  port, and the worker, which sends, may serve nothing. The folder is its user's alone, and a
  page runs nothing: its policy lets no script in, and each mail stands in a sandboxed frame.
- **`preview` draws one mail from a test**, on the same page, so a mail is looked at before
  anything sends it, and with no app running.
- **The page is a browser's, and no client's**: it says what the mail holds, never what Outlook
  makes of it.
- **`nestrs g mail` writes the struct, its HTML and that test**, and refuses a feature whose one
  mail is in `mail.rs`: moving it is three lines of work, and a promotion as `g entity` has is
  some 500 lines.

## 2026-12-28 — a page the app holds whole is one line of template

- **`<!doctype html>{{ page|safe }}` takes a page rendered as the mail is sent, or kept in a
  database**: it leaves as it stands, with the queue, the text and the unsubscribe link of any
  mail. Run with a page `mrml` 7.0 rendered.
- **Refused: a public constructor taking HTML.** One line of template does it, with `safe` in
  sight where the page is written.
- **Refused: dropping the doctype such a page opens with.** `safe` writes what it is given, an
  HTML reader ignores a second one (WHATWG HTML, the "before html" insertion mode), and the app
  takes it off with one call.

Held by the unit tests of `crates/nest-rs-mail-macros/src/template/`, by
`crates/nest-rs-mail`'s suites and by the diagnostics of `crates/nest-rs-macro-hygiene`.

## 2026-12-29 — a mail's languages are the app's

- **`subject = t!("mails.welcome", name)`, one page per language and the field `locale`** replace
  `subject("en" = …, "fr" = …)` and the field `language`, never released: one way says a sentence
  in several languages, wherever it is said (`a-sentence-is-checked-as-it-compiles.md`).
- **No page goes without its tag beside a `t!`**: a bare `welcome.html` is read as the mail of
  one language, and which one is no longer guessed.
- **Refused: `t!` inside a page.** A page per language already says every word of it, and a
  translator reads a whole mail.
