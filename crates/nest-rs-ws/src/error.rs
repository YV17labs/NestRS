//! What the boot says of a gateway whose posture its messages, or another gateway
//! on its registry, contradict.

use nest_rs_http::__private::NO_GUARD_REMEDY;
use thiserror::Error;

/// A gateway's posture, refused at the kernel's wiring step: the boot can read
/// what the impl half cannot, the app's pool.
#[derive(Debug, Error)]
pub(crate) enum GatewayPostureError {
    /// Messages no guard identifying a caller covers and none opens, every one
    /// of them.
    #[error(
        "messages no guard identifying a caller covers and none marks `#[public]` on the gateway \
         at {path}: {messages} — a message runs such a guard or is open on purpose; \
         {NO_GUARD_REMEDY}"
    )]
    Uncovered { path: String, messages: String },
    /// A gateway with no guard identifying a caller at its upgrade and no
    /// `#[public]` message to say so.
    #[error(
        "the gateway at {path} runs no guard identifying a caller at its upgrade and no message \
         of it says `#[public]`: any caller connects, its connection hooks run and what the \
         server emits reaches the socket, and no line says so — {NO_GUARD_REMEDY}"
    )]
    Unopened { path: String },
    /// `#[public]` messages no caller without a credential reaches, past a guard
    /// the gateway binds.
    #[error(
        "`#[public]` on {messages} of the gateway at {path} can open nothing: its upgrade runs \
         `{guard}`, so a caller with no credential never reaches a message — drop `#[public]`, \
         the guards covering a message deciding it (`#[authorize(Action, Subject)]` adds a gate), \
         or take that guard off the upgrade to open the gateway"
    )]
    PublicBehindGuard {
        path: String,
        messages: String,
        guard: String,
    },
    /// The same, past a guard of the app's pool, which runs at every upgrade.
    #[error(
        "`#[public]` on {messages} of the gateway at {path} can open nothing: the app's pool \
         runs `{guard}` at its upgrade, so a caller with no credential never reaches a message — \
         drop `#[public]`, the guards covering a message deciding it \
         (`#[authorize(Action, Subject)]` adds a gate); no gateway opens under the pool, so \
         opening this one means moving `{guard}` from the pool onto the hosts it should cover"
    )]
    PublicBehindPool {
        path: String,
        messages: String,
        guard: String,
    },
    /// A gateway open to visitors and one whose upgrade identifies a caller, held by
    /// one registry: a push from either reaches the other's sockets.
    #[error(
        "the gateways `{open}` at {open_path} and `{guarded}` at {guarded_path} share one \
         connection registry, and only `{guarded}` runs a guard identifying a caller at its \
         upgrade, `{guard}`: a broadcast or a room emit from either reaches the sockets of both, \
         so a caller with no credential reads what `{guarded}` pushes — give `{open}` another \
         registry, `namespace = TheMarker` in its `#[gateway]`, `TheMarker` a unit struct of \
         yours that every gateway open to the same visitors may name, and inject \
         `Arc<WsServer<TheMarker>>` where a provider pushes to its sockets"
    )]
    SharedRegistry {
        open: &'static str,
        open_path: String,
        guarded: &'static str,
        guarded_path: String,
        guard: String,
    },
}
