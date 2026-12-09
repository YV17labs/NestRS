# nest-rs-redis

Redis as one integration home: `RedisModule` opens the shared connection (`<PREFIX>_REDIS__*`, and `<PREFIX>_REDIS__CACHE__*` for a second Valkey named `#[instance] struct Cache`) to one Valkey server, a Sentinel deployment's primary or a Cluster — the URL's scheme says which, `rediss…://` for TLS, always verified — and one binding per port imports it, each a feature of its own — `RedisQueueModule` (the job queue on Redis Streams: the port's `Jobs` a feature pushes through, and the consumer the queue port's worker runs), `RedisThrottlerModule` (the rate-limit store shared across replicas), and `RedisScheduleModule` (the occurrence lock a scheduled job declared `replicas = "one"` claims through, so each occurrence fires on one replica). Beside `health`, each instance `RedisModule` opens attaches its own indicator, so an app importing `HealthModule` gates the readiness and startup probes on a `PING` to it, as `redis` or `redis:<instance>`, with no import of its own.

Part of [NestRS](https://nestrs.dev/7.x/) — every framework crate ships at the same version in lockstep, under one [semver policy](https://nestrs.dev/7.x/semver/).

```sh
cargo add nest-rs --features redis-queue          # the job queue
cargo add nest-rs --features redis-throttler      # cross-process rate limiting
cargo add nest-rs --features redis-schedule       # scheduled jobs that fire once across replicas
cargo add nest-rs --features redis,health         # each instance's readiness indicator
cargo add nest-rs --features redis                # the connection alone
```

Reached through the [`nest-rs`](https://crates.io/crates/nest-rs) umbrella: one dependency, one feature per capability. Adding this crate directly is supported but not the documented path — a decorator's expansion roots itself at `nest_rs::…`.

[Documentation](https://nestrs.dev/7.x/queue/) · [GitHub](https://github.com/YV17labs/NestRS)
