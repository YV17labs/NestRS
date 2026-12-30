# A sentence is checked in every language as it compiles

2026-12-29. Every problem, denial and validation message left in English, and an app wanting
another language brought a crate of its own on each edge. `t!("posts.already_published", id)`
now says a sentence of `locales/<locale>.toml` in the language its reader reads, over every edge.

**What holds:**

- **The call is the check.** `t!` reads every file of its crate's `locales/`: a language lacking
  the sentence, a value one of them forgets, in one plural form as in all, and a form a language
  takes (Unicode CLDR) do not compile. A form one number takes may leave that number out, `0`,
  `1`, English's `one`, Hebrew's `two`: refusing it refused correct grammar. A form several take
  says it, or 21 read "a thing" in Russian, and -1 reads `other`, never "a thing". Every other
  value is said in every form but `0` and `1`: whoever had one item was not told whose. No policy
  for a missing sentence is left to choose at run time.
- **A language is only ever one of the app's own.** `Locale` has no constructor taking a text:
  a header, a claim and a job's baggage are matched against the files, and anything else is
  never held, echoed or logged. Security, and the reason `Locale` lives in core, hidden, beside
  `TenantId`.
- **Which language**: the one the address names, else the one its reader saved, on their account
  (`#[principal(locale)]`) or wherever a layer reads it, else `Accept-Language` (RFC 9110
  §12.5.4), else the default. The address comes first, as in Django and next-intl: whoever opens
  `/fr/…` asked for French by hand. A mail speaks the one its field `locale` names, since its
  reader is rarely the client.
- **An answer says it depends on the language only once a sentence was found in it**:
  `Content-Language` and `Vary` on every answer would split a cache for nothing, and an app of one
  language writes neither, nor pays for it: a binary linking sentences in one registers no
  interceptor, which cost a plain route a tenth of its time.
- **What decided the language decides `Vary`** (`LocaleSource`), and the value a layer attaches
  says which. The set is where a language is read, in the order it wins and by what a cache tells
  of it: `UriLocale`, the address, which is a cache's own key, and varies on nothing;
  `SavedLocale`, whatever a reader saved, under `*`; `Accept-Language`, the framework's own to
  read. A bare `Locale` is no value to attach, since it would not say.
- **`SavedLocale` holds an `Option`, attached found or not.** A layer attaching only what it found
  left `accept-language` on the others, and a cache served the answer it kept for a reader who
  saved none to one who saved French. `AuthnGuard` attaches it likewise, before it knows its
  caller, where `PrincipalIdentity::LOCALE` says its principals may name a language: matched,
  anonymous or refused, the answer says `*`.
- **A language is found by its CLDR names**: an older code, a longer one, and one written as the
  same, `nb`, `nn` and `no`. The macro works the few of the app's own out as it compiles, so a
  request reads no table.
- **A denial speaks the account's language**, on every edge, where a guard ahead of the refusing
  one attached it: that guard's value ends with the refused stage, so the denial keeps its
  language, and a later guard runs speaking it.
- **What an app reads of a refusal is what its client reads**: `Problem::errors`,
  `PipeError::details` and `validation_details` answer the sentence said, since the text standing
  for a `t!` reached a client through a handler rendering them by hand. A stored job's record is
  an operator's: in English where the app speaks it, else in its default language.
- **A mail with no reader speaks the default**, its dates included: whoever sends it is no reader.
- **The framework's own sentences stay English on the value carrying them**, and are said as
  the edge writes them. A log line, a dead letter and a client each get theirs. What a program
  reads is never translated (`every-refusal-carries-its-class.md`).
- **The English text is the key of `[nest_rs]`**, where an app words them. An unknown one is said
  at boot, at `warn`, and compiles: prose is not API, so rewording one stays a patch.

## rust-i18n for the files, and nothing of it in the app

rust-i18n 4.2 gives the format and the reader, `try_load_locales`, which `t!` calls while the app
compiles: a known format decided, over one of ours. No line of it is in the app's program. Left
out:

- **Its filling, `replace_patterns`**: it reads `50% of {id}` as holding a value, which the check
  does not, and brings its run time into every app for one function. The text is filled by the
  function filling the framework's own sentences, in one pass that reads a name as the check
  does, so a value holding `%{name}` prints as it is.
- **`i18n!` and its storage**: the catalog of a crate compiled into each module importing it, and
  a lookup, which can fail, for what the check has found. A call holds its own sentences.
- **`set_locale`**: one language for the process. With two readers at once, 1,210 answers of
  20,000 came in the other's.
- **Its `t!`**: the language written at each call, a missing key printed, no plurals (its issue
  65, open since October 2023).
- **YAML**, which reads `No` as `false` and cuts a text at ` #`. `t!` refuses the file. TOML is
  documented; JSON is read, for the tools that write it.

It is private, and its file format is API (`public-dependencies.md`). What it gets
wrong is in `upstream/rust-i18n.md`.

**Numbers and dates are ICU4X's**, built at each call: 0.12 µs a number, 0.49 µs a date, less
than a lock around a shared formatter would cost to reason about. They hold their value and are
written where the sentence is, so a mail writes them in its reader's language.

**A file's name is checked against the CLDR**: `en-UK` is refused naming `en-GB`, and `faq` as no
language. `api`, `app`, `log`, `new` and `old` are languages of a few thousand speakers, so the
data cannot tell a mistaken one.

**A crate with `locales/` and no `#[module]` declares no language**, so the boot cannot say what it
leaves out: what a registry entry brings serves only through a module the app imports, and it has
none (`forward-principal.md`). Its sentences are still checked as it compiles.

**Refused:**

- **Fluent.** Its plurals and genders written in the file, and its marks around a Latin name in
  Arabic, are better than ours. `fluent-bundle` has no release since 2025-05-22, past the
  freshness bar, and its checked macro compares a call with one language alone. A release of it,
  and an app whose sentences turn on gender, would reopen this.
- **MessageFormat 2, today.** No maintained Rust implementation: `mf2` 3.0 is weeks old, with
  one author, and `mf2_parser` is GPL-3.0. Moving to it later converts every file, in a major.
- **A key built at run time, and an injected `I18nService`**: nothing checks the first, and every
  caller would repeat the second. A `match` holds one `t!` an arm.
- **A query parameter, a cookie or `x-lang` read by the framework**: three more ways for one
  need. An app wanting one attaches a `SavedLocale` in an interceptor.
- **The value a client sent, quoted in a validation sentence**: a hard "no". A bound is quoted
  only where the source writes it as a literal; another reads "is out of bounds".
- **ICU4X's currency formatter**: its crate calls its code unstable. The sign stands in the
  sentence.
- **Files read or fetched while the app runs**: the check would be lost.

Held by `crates/nest-rs-i18n-fixture`'s suite, `nest-rs-i18n-macros`' unit tests and the
diagnostics of `crates/nest-rs-macro-hygiene`.
