# A WebSocket registry holds gateways of one posture

## 2026-12-21 — the boot refuses an open gateway and a guarded one on one registry

On 7.x every gateway naming no `namespace` puts its sockets in `WsServer<Global>`,
and a push reaches every socket of the registry it goes through. A gateway open to
visitors sat there beside gateways whose upgrade authenticates, so a broadcast or a
room emit from either reached the other's sockets, and no boot line said so. Security
decided. It ships in a patch by `semver-7x.md` (2026-10-12): a member's push read by a
caller with no credential is OWASP Top 10's A01, Broken Access Control.

**Built**: the boot holds each gateway against every one already wired on its registry,
the default or a marker's, and refuses an open one beside one whose upgrade runs an
`Authentication` or `Authorization` guard, whichever registers first. The secure form is
`namespace = FeedNs` on the open gateway and `Arc<WsServer<FeedNs>>` where a provider
pushes to its sockets. No item, key, name or wire format changes.

- **Several gateways may name one marker**, which failed the boot as a duplicate
  provider. The edit a refusal prescribes has to work for the app it is prescribed to,
  and one with two open gateways would otherwise lose the broadcasts they shared. `main`
  refuses sharing, each registry being keyed by its gateway's type
  (`registry-per-gateway.md` there); 7.x cannot, since `namespace`, `Global` and
  `WsServer<N>` are API.
- **Two gateways at one address are the transport's to refuse** (`boot-refusal-order.md`:
  one fact at a time, with the remedy it has). A path has one owner, and no `namespace`
  parts the two. Each is still held against every gateway at another address.

**Refused:**

- **A registry per gateway naming no `namespace`.** An `Arc<WsServer>` that reached every
  gateway would reach none, with no error: a break, which waits for the next major.
- **Refusing, or warning on, two gateways behind different guards.** Two guards may admit
  the same callers, and two chains have no sound equality once `#[meta]` and a guard's own
  fields take part. Such an app is insecure by no standard, which the patch exception
  asks, and a `warn` would tell a right one it is wrong.

## 2026-12-21 — two registries take their connection numbers in turn

Each registry counted from 0, so once an app took the edit above, a number a provider kept
from a visitor's socket and passed to the default registry named a member's. The default now
starts at 0 and each marker's registry at its own place after it, all in steps of how many
registries the binary links. A number names one connection of the app: any other registry
answers `Ok(false)`, and its `join` and `leave` do nothing.

It contradicts nothing in `bucket-is-its-unit-and-its-caller.md`: each registry still counts
its own connections and gives a number once, a number stays small enough for a JavaScript
client, and every boot numbers alike, so the throttler's key still needs its boot id. A
binary linking no marker counts 0, 1, 2 as before.

**Refused:**

- **A random number, or a registry's serial in its high bits**: past 2^53 it corrupts in the
  JavaScript client an app sends `client.id()` to.
- **A `ConnId` type carrying its registry**, `main`'s answer: `ConnId` is a `u64` on 7.x, and
  its type is API.
- **One counter for the process**: a second app booted in it, a suite's, would start where the
  first stopped, and each registry's numbers would tell of the others' traffic.

## 2026-12-21 — a handle writes for its caller in its connection's own units alone

`WsClient` is `Clone` with a public `new`, so a handler could keep another connection's handle
and push its caller's row there, judged for the pusher. `WsClient::emit` now asks one
question: is this handle the socket whose unit is running? That socket is installed in one
place, where a connection is served, so its units are its messages, its hooks and what
either carried on. Anywhere else `emit` writes as `WsServer::emit` does, and a row judged
for a caller refuses.

**`Gateway::dispatch` installs nothing**: a route, a job or a tool dispatching on a kept handle
does not become that connection. Off every socket, `WsClient::for_test`'s client alone is
written for the caller, and it reaches no one.

**Refused:**

- **Taking the handle `dispatch` is given for the running connection**: a route dispatching on
  a kept handle would write its caller's row to that handle's peer.
- **Removing `Clone` or `new`**: both are API, and `main` lends the handle for its unit instead.

**Held by** `nest-rs-ws`'s unit suites (`server.rs`, `namespace.rs`, `gateway.rs`) and its
`tests/integration/server.rs` on served gateways and a headless boot, and by `nest-rs-authz`'s
`judged` suite for the rows.

**Residuals**, accepted:

- Two gateways identifying their callers by different guards share the default registry, and
  the boot says nothing; giving each its `namespace` is the app's to do.
- A value a body serialized by hand, and `Registry`'s `*_value` pushes, go as built, checked
  for no recipient.
- A number means something in its own process alone: another replica, or the next boot, gives it
  to another connection. A marker linked by a module the app never imports still takes its turn.
- A gateway a module registers by hand in an app importing no `WsModule` has no registry, so it
  is held against none; mounted, it panics naming the import.

The next major replaces all three with a registry per gateway, keyed by its type and shared by
none.
