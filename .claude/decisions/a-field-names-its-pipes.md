# A field names the pipes run before its rules

**2026-12-31.** Rules judged a DTO's value as sent, so an email typed with a space was a `400`.
`Piped<Trim, …>` binds a whole argument, once its rules ran. A `GlobalPipe` runs early enough, but
over every string of raw JSON, a password among them, and reaches no form, tool or queued job.

**`#[pipe(Trim, Lowercase)]` sits on the field and runs as it is decoded**, `pipe(Trim)` in
`#[expose]` for the inputs it generates. Elegance decided: the line is on the value it changes, once
for every edge. Security decided what it leaves alone: a field naming none is never altered, so no
password needs an exception.

- A field's pipe is a `FieldPipe`: it keeps the type and has no way to refuse. The schema and the SDL
  never move, and every refusal stays a rule's, with its sentence and its place under the field.
- Every `FieldPipe` is a `Pipe` by one blanket impl, so `Trim` on a field and `Trim` in `Piped` are
  one type and one implementation.
- `Normalized<Reach, P>` finds the value inside what the field holds, the way `Rules<Reach>` finds
  rules, through the shapes `FieldPipe`'s rustdoc names. Any other does not compile.
- async-graphql decodes an `InputObject` without serde, so `#[input]` hands it the same function
  through `process_with`. It can only do so for a derive written beneath it; one written above
  conflicts with an impl the umbrella's `__no_input_object!` writes, type parameters or not, since it
  would answer raw values in silence.
- serde reads an absent field as `None` only where no `deserialize_with` stands, so an `Option` is
  given `#[serde(default)]`, which its schema is told to leave out.
- What would leave the value raw in silence is refused: `skip` on the field, `from` and `try_from` on
  the struct, whose values serde builds without decoding the field.

**Refused:**

- **`Pipe` itself on a field**: its refusal, raised by a decoder, would have neither its sentence nor
  its `errors` entry, and its output could be another type than the schema says.
- **A walk of the decoded value in each edge's tail**, beside the rules: it misses a tagged union and
  an input decoded outside an edge.
- **`#[serde(remote = "Self")]`**: its inherent `deserialize` answers raw values to whoever writes
  `Dto::deserialize(…)`.
- **A hidden copy of the struct, decoded then normalized**: it repeats every name, bound and
  attribute, and alters a default over REST that GraphQL leaves as written.
- **Every shape a rule reaches** (`Box`, sets, a map's values, async-graphql's `Json`), written then
  cut: no DTO of the framework, the demo or the docs held a text to normalize in one, and each fails
  at compile time, never in silence. One is an impl away when it is asked for.
- **A check that an `Option` hidden by an alias is spelled out**, written then cut: its absence
  answers a `400`, which its first request says.
- **Our own sentence where rustc or serde has one**: `pipe` under a `cfg_attr`, `pipe` beside a
  `deserialize_with`.
- **Normalizing in `validate()`**: it reads, and a service building an input means what it wrote. It
  calls `Trim::normalize(&mut email)`.
- **Pipes on a `#[config]`**: an operator's value is read as set.

What it leaves:

- A job is stored as it was pushed until its worker decodes it, since a push runs no rules either.
