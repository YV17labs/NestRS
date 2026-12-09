# nest-rs-authn

Authentication for NestRS: a JwtService (sign/verify), a pluggable Strategy trait, and the AuthnGuard that establishes the caller's identity on each request.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features authn
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/security/authentication/) · [GitHub](https://github.com/YV17labs/NestRS)
