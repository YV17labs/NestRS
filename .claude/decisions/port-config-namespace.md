# A port owns a config namespace only when its contract requires a config

A port owns a namespace if and only if its contract requires the integrator to
honour a config — the throttler's does, so `<PREFIX>_THROTTLER__*` survives a
backend swap. Otherwise the adapter's config takes the namespace its path gives
it (`SeaOrmConfig` → `<PREFIX>_SEAORM__*`, `RedisWorkerConfig` →
`<PREFIX>_REDIS__WORKER__*`). `<PREFIX>_QUEUE__URL` (a connection filed under
whichever binding asked first) and `<PREFIX>_DATABASE__URL` (naming neither the
crate nor the type that parsed it) were retired by this rule; the second came back on
2026-12-23 as `nest-rs-database`'s own, whose pool the port opens itself.

Three earlier tests were rejected, so none is re-proposed:

- classifying a field as *policy* or *connection* — a judgement no outsider can
  repeat;
- asking whether *a second driver would write it identically* — a
  counterfactual whose answer depends on the driver imagined;
- reading the namespace off the file's path alone — mechanical, and it does name
  the variable, but it decides nothing about where the field should have been
  declared. The contract decides where; the path then gives the name.

Extended (2026-10-05): a port that runs a transport of its own owns the settings
that transport reads, as `HttpModule` owns `<PREFIX>_HTTP__SHUTDOWN_TIMEOUT_SECS`.
With the consume loop in nest-rs-queue, the drain window is `QueueConfig` →
`<PREFIX>_QUEUE__SHUTDOWN_TIMEOUT_SECS`, and it survives a backend swap. The QUEUE
namespace returns for the port's own transport only: a connection never files
under it, and `<PREFIX>_QUEUE__URL` stays retired. `RedisWorkerConfig` went with
the worker folder; the adapter example is now `RedisQueueConfig` →
`<PREFIX>_REDIS__QUEUE__*`.
