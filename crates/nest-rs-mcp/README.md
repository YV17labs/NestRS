# nest-rs-mcp

Model Context Protocol server support for NestRS — wraps the rmcp SDK behind the DI container and mounts it on the HTTP transport.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features mcp
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/mcp/) · [GitHub](https://github.com/YV17labs/NestRS)
