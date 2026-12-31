# An upload is declared by one struct, its file last

**2026-12-31.** A route taking a file read its form by hand, trusted the type its client wrote, and
could take a large one only by raising `<PREFIX>_HTTP__MAX_BODY_BYTES` for every route. A presigned
upload was checked by nobody.

**`#[upload]` declares the form as a struct**, the handler's parameter: its texts, each an `#[input]`
field, then `#[file(max_bytes = …, accept = […])]`. Security decided what it holds, elegance that it
is said once: the route, the OpenAPI document and `Storage::confirm`, for a file sent through a
presigned URL, read the one `nest_rs_core::Upload` it implements.

- **One file, and last.** The texts are held to their rules before the file is read, and nothing is
  stored before all that can refuse the form, the file aside, was judged. With two files the first is
  stored before the second is read.
- **The type is read off the bytes, by a table of ours** (`core/src/signature.rs`): the WHATWG MIME
  Sniffing standard's signatures, narrowed where a short one passes on other content. Only a type of
  that table compiles in `accept`. A text starting with `<`, past its byte order mark and its blanks,
  shows none: it may be HTML, XML or SVG, whose scripts a browser runs, and a list of their openings
  was never whole.
- **The cap is raised for the file's own bytes**: `Capped` reads a task-local the file sets while it
  polls the body, so the parser, the extractors and every other route keep the cap. The raise follows
  the bytes the file took, and what the parser reads ahead of them, never `max_bytes` at once: a form
  of headers would otherwise be read up to it. A length is refused unread past the cap and the
  largest file a route mounted by `#[routes]` takes.
- **The size is counted as the file streams**, so the refusal may come once the handler holds the
  file: the stream fails, `put_stream` stores nothing, and `body_refusal` answers the `413`.
- **`confirm` deletes nothing**: the key a client sends back may name another's object. It refuses a
  type it is not stored under, since the store serves the object under that one. An object replaced
  between its two reads is read again once: whoever holds the URL may do it, so it is no failure.

**Refused:**

- **`infer`, or the `file` table**: broad signatures, two bytes for some, and no check of `accept` as it
  compiles.
- **`accept = ["image/*"]`**: it takes the SVG of tomorrow's table in silence.
- **A cap for the whole route**: the texts, buffered, would grow to the file's size.
- **A key on the route** (`#[post("/", upload(…))]`): `confirm` could not read it.
- **Spooling the file to disk before the handler**: every upload would pay a copy for the refusals
  that are rare.

What it leaves:

- A handler taking the stream's error for its end keeps a file cut short; `UploadedFile`'s rustdoc
  says so.
- The type of an Office document is `application/zip`, and a file valid as two types is the one the
  table recognizes. Whether a file is harmful is an antivirus's to say.
- A presigned URL writes the object again until it expires, whatever `confirm` answered.
