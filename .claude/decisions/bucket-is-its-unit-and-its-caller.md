# A rate-limit bucket is its unit and its caller

## 2026-12-03 — the unit as its `mounted` line names it, then the caller

7.0.0 keyed a bucket on the edge, the address a site declared and the caller, so
units the framework tells apart shared one budget: two verbs of one path, a query
and a mutation of one name, a `#[field_resolver]` and a root field of its name, one
event on two gateways, one tool on two endpoints, a tool and a prompt of one name.
A connection's number, counted from 0 by each process, shared connection N's bucket
across replicas under `RedisThrottlerModule` and handed it on across a restart; an
actor named `<anonymous>` read as the anonymous caller; and a request no route
matched keyed on the path its client wrote.

`ThrottlerGuard`'s key (`bucket_key`) is thirteen parts joined by U+001F, a
character no declaration writes, the caller last:

- the edge (`http`, `graphql`, `ws`, `mcp`, or `unit` off the framework's edges);
- the host, by its type as `std::any::type_name` spells it, and the method;
- the seven coordinates `UnitView::served_address` may state but `kind` — verb,
  path, field, event, tool, prompt, resource — then the address the site declares,
  written only where the view states none;
- the caller's kind — `client`, `connection`, `actor`, `anonymous` — and its
  identity: the client's network, the connection under the boot's random id, the
  actor's id, or nothing.

**Host and method are in it because a unit is a site**, and coordinates alone do
not tell two sites apart: a field resolver and a root field share a field's name,
and a feature's `PostsResolver` and an app's, which the naming law gives one ident,
can each serve `post` from a method of that name. The host is its type, never the
ident a line says, for that second case.

**What the key leaves out**: the operation type (`kind`), which the `mounted` line
says and which is the caller's document's — a `#[field_resolver]` reached under a
query, a mutation or a subscription is one site, and one budget; and the verb at
an entry answering every method (`route_any`, a self-mount, the fallback), one site
whatever the method, an extension method included, whose line, where one is filed,
names no verb. A `HEAD` the router hands a
route's `GET` counts as that `GET`.

**Refused:**

- **A random `ConnId` minted at the upgrade.** A `u64` past 2^53 corrupts in a
  JavaScript client an app sends `client.id()` to, the docs promise a
  per-namespace counter, and a patch changes no value an app holds. The guard's
  boot id, joined with the number, closes the collision without moving it.
- **A `parent` field on `ServedAddress`, or a field on `Peer`**, to tell the sites
  apart. Each is a tier-1 addition, a minor's; the host's type and the method
  already tell them apart on the patch line.
- **The request's verb as the key's.** A `HEAD` would double every `GET` route's
  budget, and a self-mount's budget would multiply by the methods a client sends.
- **The client's raw path for a request no route matched.** It is a key space a
  client chooses without bound.
- **A limit remembered by the in-memory bucket.** The limit is the port's answer
  per hit, as `RedisThrottler` applies it; the bucket keeps its own window and
  whether it refused, which its wait and its eviction read.
- **The operation type in the key.** It made one `#[field_resolver]` a budget per
  operation type a client chose to reach it through.

**Residuals**, accepted:

- A coordinate `ServedAddress` gains joins `bucket_key` by review alone; one left
  out makes two units share a bucket.
- `type_name`'s spelling is unspecified: moving or renaming a host, or a toolchain
  that spells it otherwise, starts that host's buckets afresh at the deploy, and
  replicas of two builds that disagree count apart until the rollout ends.
- Every bucket's subject changed with this decision, so live counters start afresh
  once at its deploy, and old and new replicas count apart during a rolling one.
- The boot id comes from the system's random source: a source giving no bytes
  fails the boot, naming `ThrottlerGuard`, rather than key connections without it.
- Only the WebSocket edge sets `Peer::connection`; an edge that sets one later is
  keyed the same way, under the boot id.
