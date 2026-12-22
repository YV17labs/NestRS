# A WebSocket gateway's sockets sit in a registry of its own

## 2026-12-21 — one registry per gateway, keyed by its type, none shared

Every gateway without a `namespace` shared one connection registry,
`WsServer<Global>`. A `#[public]` gateway, whose upgrade runs no guard, sat in it
beside gateways whose upgrade authenticates, so a broadcast or a room emit from
one reached the other's sockets, both ways: a member's push reached anonymous
visitors, and a visitor's reached members. A `ConnId` was a bare `u64` every
registry counted from `0`, so an id one gateway issued addressed a live
connection of another. Decided by security, held by the first rung, the types.

**Built**: each gateway `G` carrying a `#[messages]` block has one registry,
`WsServer<G>`, which `#[messages]` submits and `WsModule` installs through
`WsRegistries`. `gateway_endpoint(Arc<G>, Arc<WsServer<G>>)` ties an endpoint to
its gateway's registry, and the handle is `WsClient<G>`, lent by `#[messages]`
for its unit, neither cloned nor built outside the crate, so a handler, a hook or
`Gateway::dispatch` of one gateway takes no connection of another. A provider
reaches a gateway's sockets only by naming it, `#[inject] Arc<WsServer<G>>`; one
naming no linked gateway refuses the boot with the type's remedy. A `ConnId`
carries its registry's serial beside its number, so an id answers only in the
registry that issued it, and its number still counts from `0` per registry, the
value `Peer::connection`, every `conn_id` field and the throttler's key read.
The view holds no connection, and no raw `serde_json::Value` push or registry
handle is public, so every push serializes under `written_for`.

**Refused:**

- **A registry per posture.** An admin gateway's broadcast would still reach a
  gateway behind any other authenticating guard, and two guard chains have no
  sound equality once `#[meta]` and a guard's own fields take part.
- **The shared default kept, the boot refusing mixed postures on it.** A boot
  check where a type holds the line. It is the shape the published 7.x line's
  patch takes, since a patch may break no API.
- **A key to share a registry between gateways**, `namespace` kept as explicit
  sharing. Sharing is the opening that leaked; no caller needs it, and two
  gateways on one marker already failed the boot as a duplicate provider. Two
  gateways' sockets are reached by two pushes, each naming its gateway.
- **A `G: Gateway` bound on `WsServer`.** The boot already refuses a `T` that is
  no gateway, with a remedy naming the cause, and the bound would force a gateway
  impl on every unit test's registry.
- **A process-wide connection counter.** It moves the per-registry numbering
  `bucket-is-its-unit-and-its-caller.md` rests on and the throttler's suites pin;
  the serial stamp separates ids without renumbering them.
- **A runtime check in `dispatch` that the handle is the gateway's.** A handler
  called as a plain function passes it by; the type argument cannot be passed by.
- **A `WsView::emit`.** An id on the view reached code that cannot name the
  registry answering it; a push is a handler's, a hook's or a provider's naming
  the gateway, until a use asks for it.

**Held by**: `gateway_endpoint`'s signature and `WsClient<G>` (the
`LentClient` bound `#[messages]` lends through), `ConnId`'s private fields and
its `compile_fail` doctests, the raw pushes' and the handle constructor's
`compile_fail` doctests, nest-rs-ws's `tests/integration/server.rs` on two
served gateways of two postures, and the hygiene snapshots of
`#[gateway(namespace = …)]` and a `&WsClient` naming no gateway, or another.

**Residuals**, accepted:

- A push stops at the sockets of the process holding the registry; a push across
  replicas is not built, and a binary linking a gateway it does not serve pushes
  to an empty registry, with no line.
- The published 7.x line still holds the shared default; its patch refuses mixed
  postures on one registry at boot, and leaves two guarded gateways of different
  guards sharing it, which only this major closes.
- A value a body serialized by hand from a row is pushed as built, as every value
  is (`mask-provenance.md`).

## 2026-12-22 — the 7.x line's patch lets gateways share a marker, still refused here

That patch lets several gateways name one marker, so that an app with two open
gateways can take the edit its boot refusal prescribes. One reason given above for
refusing a sharing key, that two gateways on one marker already failed the boot, no
longer holds on that line. The refusal stands here on its first, by security: sharing
is the opening that leaked, and a push to two gateways names each. The upgrading
guide's step carries such an app over.

**Not brought**, the line's two other checks, each held here by a type:

- **Connection numbers counted in turn across registries.** A `ConnId` here names its
  registry, so a number two gateways share addresses no connection of the other.
- **A push judged by the socket whose unit runs.** A handle here is lent for its unit,
  so none is kept from another connection.

**Residual**, accepted: in an app binding no unit of work, a handler or a hook whose unit
reads under no ability (`current_ability()` answers `None`: the unit holds none, or its
posture or the edge withholds the one it holds), and which re-enters a `TaskContext` kept
from another connection, keeps that connection's ability whole, so its `emit` writes that
caller's row to its own socket, where 7.x refuses it. It is the body's own visible line,
as a row it serializes by hand is (`mask-provenance.md`).
