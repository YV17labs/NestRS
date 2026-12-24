# nest-rs-storage

Object storage for NestRS: an injectable `Storage` client (presigned PUT/GET, head, byte and streamed read/write, prefix listing) over the `object_store` crate. One URL names the store and its scheme picks the backend — `s3://<bucket>[/<prefix>]` for AWS S3 and the servers speaking its API (tested against RustFS over TLS), `memory:///` for development and tests — and the boot proves the bucket answers before the app serves. Beside `health`, `StorageModule` attaches the store's indicator, so an app importing `HealthModule` gates the readiness and startup probes on one attempt of that proof, as `storage`, with no import of its own. Beside `mail`, a mail reads from it each file it names by its key.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features storage
cargo add nest-rs --features storage,health   # the store's readiness indicator
cargo add nest-rs --features storage,mail     # a mail's stored files
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/storage/) · [GitHub](https://github.com/YV17labs/NestRS)
