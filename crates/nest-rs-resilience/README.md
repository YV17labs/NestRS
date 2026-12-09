# nest-rs-resilience

Resilience for NestRS: `#[resilient]` runs a method calling a dependency under a named policy — a timeout per attempt, retries when it is idempotent, a failure told from the dependency's answer by the status an error carries, or by keys, a fallback, a circuit breaker read and switched by hand, a bulkhead and an outbound token bucket — answered 503 with Retry-After; events and state readable in code.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features resilience
```

A method calling another service with reqwest adds `reqwest`, under which a key left out reads a reqwest error's status: `cargo add nest-rs --features resilience,reqwest`.

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path.

[Documentation](https://nestrs.dev/7.x/fundamentals/resilience/) · [GitHub](https://github.com/YV17labs/NestRS)
