# rustc

## `type_name` is neither `const` nor specified

- **Seen** — 1.100.0 (`0ef1bc386 2026-11-09`, the toolchain
  `rust-toolchain.toml` pins): `std::any::type_name` is not a `const fn` (its
  `const` form is unstable, `const_type_name`), and its rustdoc says the string
  it returns is for diagnostics only, its contents and format unspecified and
  free to differ between compiler versions. Today it spells a type by its module
  path, `nest_rs_core::handler::tests::PostsController`.
- **Effect** — `ThrottlerGuard`'s bucket key reads it for its host part, so
  two hosts of one ident keep two buckets
  (`.claude/decisions/bucket-is-its-unit-and-its-caller.md`): a toolchain that
  spells a type otherwise restarts every bucket once at the deploy that brings
  it, and replicas of two builds that disagree count apart until the rollout
  ends, a caller reaching both getting up to twice its limit for that window.
- **Our side** — a documented limit, the decision's *Residuals*. `Handler` keeps
  `type_name::<Host>` as a function pointer, read when asked, since a `static`
  cannot call it (`host_type_name` in `crates/nest-rs-core/src/handler.rs`), and
  `bucket_key` reads it (`crates/nest-rs-throttler/src/guard.rs`).
- **Canary** — `nest-rs-core`'s unit test
  `handler::tests::upstream_type_name_still_spells_a_host_by_its_module_path`,
  which fails on a toolchain spelling a host otherwise; checked again each time
  `rust-toolchain.toml`'s pin moves.
- **Upstream** — rust-lang/rust#63084, `const_type_name`'s tracking issue. The
  unspecified spelling is the library's stated contract, not a defect.
- **When fixed** — `const` stabilised: `Handler` holds the `&'static str` its
  declaration reads, and drops the function pointer. The spelling specified: the
  canary pins the specified form and this entry closes. An hour.
- **Ticket** — none to file: stabilising the `const` form is the tracking
  issue's, and the spelling is unspecified on purpose.
