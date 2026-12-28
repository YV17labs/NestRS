# An app's layer goes beside the console, behind its filter and its clamps

2026-12-28, from issue #175: an app wanting one `tracing` layer of its own had to
rebuild the console out of `__private`, or install a subscriber of its own and
lose the clamps that keep a payload and a secret off its lines.

**`install_console_with(&settings, layer)` takes one layer and tells it what the
console writes**; its rustdoc holds the contract, `BesideConsole`
(`crates/nest-rs-core/src/beside_console.rs`) the mechanism. Security decided the
order: a layer that files events elsewhere is an exit, so the filter and the
clamps stand in front of it, an error value reads as the line says it, and no
span reaches it, whose fields hold what a client addressed.

- **It stands on a `Registry` of its own**, so no span is there to read, and
  what it refuses costs the console nothing.
- **It refuses by its filter's `enabled` or its own, and by nothing else.**
  Neither's `event_enabled` is asked: refused there by one of several joined
  layers, a per-layer filter's verdict stays on the thread, and the next span
  opened panics in a debug build.
- **Its panic ends in it**, at every call into it. Seen: a `tokio::spawn` in
  `on_event`, on a thread outside the runtime, ended the thread writing the
  console, silent for the rest of the process, and unwound the code filing the
  line. The panic hook says it on stderr, as any panic inside the subscriber.

Refused:

- **A public function returning the filter and the console's layer to compose
  with**, the issue's other suggestion: each app would then decide what stands in
  front of its layer, and the console's formats would become API.
- **The same seam on `OpenTelemetry::init`**: its log bridge already sends what
  the console writes elsewhere, and nobody has asked for both.
- **Naming `tracing-log`** to learn from `set_global_default` whether an install
  was refused: the crate fails the freshness rule (`manifests-ci.md`). A layer
  keeping a `Dispatch` of its own, which `Layer::on_register_dispatch` says not
  to, may so have a refused install answered as done.

Held by `beside_console.rs`'s unit tests and `tests/integration/logging.rs`.
