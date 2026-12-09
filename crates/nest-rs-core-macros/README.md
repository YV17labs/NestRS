# nest-rs-core-macros

Macro crate for the NestRS framework — the surface-agnostic decorators (#[injectable], #[module], #[hooks], #[interceptor], #[derive(Layer)], #[input], #[output], #[wire_enum], #[instance], #[main]). Re-exported by `nest-rs-core`: depend on that crate, not this one.

A `proc-macro` companion crate — never added directly. Its decorators are re-exported by the surface crate, reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

[Documentation](https://nestrs.dev/7.x/decorators/) · [GitHub](https://github.com/YV17labs/NestRS)
