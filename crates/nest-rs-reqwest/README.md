# nest-rs-reqwest

W3C Trace Context, HTTP client telemetry and the error of a call on the reqwest client a NestRS app builds itself.

A call made with that client fails as `nest_rs::reqwest::ReqwestError`, built by `?` from reqwest's error and reqwest-middleware's. It says the status the dependency answered, the wait a `429` or a `503` asks, which `ReqwestError::for_status` keeps, and whether a header of the request was refused, by reqwest or by a middleware of the client, which was then never built (`is_unbuilt()`); one built from reqwest-middleware's says no status, a status there being maybe another request's, a token fetch's. It never says the URL it was sent to, nor a word that dependency wrote but what a middleware's own sentence quotes. That sentence is told with each URL it writes whole cut to its origin, [as a line reads one](https://nestrs.dev/7.x/fundamentals/resilience-events/#what-a-line-tells-of-a-url), and each phrase reqwest writes for a status cut. Beneath reqwest-middleware's error, held as an error's `#[source]`, every reader of a chain answers a resilience policy's refusal alone: a token fetch's `401` there is the server's own failure; `#[error(transparent)]` hides that error from every reader, its boundary included.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features reqwest
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/fundamentals/calling-another-service/) · [GitHub](https://github.com/YV17labs/NestRS)
