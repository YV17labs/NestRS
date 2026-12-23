# A dependency is declared by `#[inject]`, never by its type alone

Settled by the owner on 2026-12-23, over a change built that far and dropped.

```rust
#[inject]
svc: Arc<PostsService>,
```

`Inject<T>`, a type standing for both lines, had been agreed on 2026-12-22 as shorter: the
attribute and the `Arc` never go one without the other. The owner chose the attribute once
both stood written.

Kept, by identity:

- **A decorator says what the framework does for a field**, as it does for a struct, an
  `impl` and a method. That grammar comes from NestJS, and it is what tells a NestRS app from
  a Laravel Rust one, which writes `Inject<T>`.
- **`#[inject]` is a word a newcomer reads**, so *Simple to look at* (`AGENTS.md`) asks
  nothing of it. A shorter line is not a simpler one, and length alone reopens nothing here.

Refused with it:

- **`Inject<T>` beside `#[inject]`**: two ways to say one thing.
- **A bare `Arc<T>` read as a dependency**: an `Arc` may also be the host's own state, and an
  opening left to a guess is not declared.

The change found a gap that stands whatever the spelling: a field holding a provider or a
`#[config]` by value, with neither `#[inject]` nor `Arc`, is filled with that type's
`Default`, and nothing says so. `ROADMAP.md` item 21 carries it.
