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
  keyed the same way, under the boot id, and numbers its connections once per
  registry, as `Peer::connection` says.

## 2026-12-04 — a connection's number is given once, and its bucket is counted apart

**A connection's part of the key rests on `ConnId` being handed out once by its
registry**, closed or not, now pinned in nest-rs-ws's unit suite and at the store's
seam in nest-rs-throttler's: a connection opened once another closed on one boot is
numbered and counted apart, and inherits nothing.

That makes a connection the one caller a client mints at will: each reconnect is a
new key, the key space without bound this decision refused for a raw path. Under a
`#[public]` message on a gateway whose upgrade runs no guard, about ten thousand
connections refused inside one window filled `InMemoryThrottler`, which kept every
refused bucket, and it then refused every new key on every edge.

**Built**: `InMemoryThrottler` counts connections in a table of their own, as large
as the other. Full, it drops its oldest bucket that never refused, a refusal only
when it holds nothing else, and so refuses no key for want of room: dropping a
connection's refusal gives its caller only what a reconnect gives, and where the
upgrade is metered a reconnect costs, so a refusal goes last. The other table is
unchanged. `ThrottlerGuard` hands a connection's
hit to the store's tier-2 entry for connections, chosen by one exhaustive match on
the caller, which every other store answers as `hit`.

**Refused:**

- **A per-connection budget carried across a reconnection.** A message has no
  identity to carry it on, the peer that keyed the upgrade being gone, and a client
  opening connections in parallel is not bounded by a per-connection budget either.
- **Dropping any refused bucket when a shard is full.** It resets a denial for a
  caller that cannot mint one: a client's network, an actor.
- **Admitting a new key uncounted when full.** That fails open.
- **One shared overflow bucket.** The flood spends it too.
- **A larger cap.** It moves the number.
- **Refusing the boot for a message-scope guard over an unmetered upgrade.** A break,
  and metering the upgrade only divides the mint.
- **Releasing a connection's buckets at its close.** A lifecycle seam across core, ws
  and the throttler plus a tier-1 store method, and ten thousand sockets held open
  still fill a table.
- **A flag on `Throttle`, or the caller's kind read off the key.** A string state.
- **A tier-1 `ThrottlerStore` method** on the patch line.

**Residuals**, accepted:

- A reconnecting client starts a fresh per-connection bucket; what meters it is the
  upgrade's limit under the global binding or on the gateway, a line the developer
  writes.
- Past about ten thousand live connection buckets, the oldest that never refused
  start their count afresh.
- The other table still refuses a new key once a shard holds refusals alone, and may
  drop a bucket that never refused: the first takes ten thousand, divided by the
  app's throttled units, client networks or actors each refused inside one window,
  the second as many unrefused; one IPv6 /48 holds 65,536 /64s. A denial is never
  reset by a caller's traffic; the bound on addresses is the deployment's proxy.
- Under `RedisThrottlerModule`, a connection's bucket is still a key in the server
  and a round trip per message, though only its own process can read it. Counting
  connections in process whatever store is bound changes what the store's seam is
  handed, a change of its own on main.
- A third-party store cannot tell a connection's hit, the entry being tier 2: one
  bounding its table and refusing a new key once full keeps 7.0.0's hole, which
  *Writing a store* says. Closing it takes a tier-1 entry, a minor's.
- The flood is proved on units declared by hand, never on twenty thousand real
  sockets; the suite proves a real socket's key is the hand-declared unit's.
