# nest-rs-encryption

Encryption for NestRS: an injectable `Encrypter` encrypts what an app stores, reads it back, and hashes what it looks up, each under a purpose declared once with `purpose!`. A value is encrypted with AES-256-GCM under a key of its own, derived from the deployment's with HKDF-SHA-256, and bound to what it belongs to: copied onto another row, it does not decrypt. A deployment's key is replaced while the ones before it are still read. No value, stored text or key reaches a log line or an error.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features encryption
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path.

[Documentation](https://nestrs.dev/7.x/encryption/) · [GitHub](https://github.com/YV17labs/NestRS)
