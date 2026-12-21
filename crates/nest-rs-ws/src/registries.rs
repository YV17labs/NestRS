//! Ownership of each gateway's [`WsServer<G>`](crate::WsServer) registry: each
//! `#[messages]` gateway submits a link-time [`WsRegistryEntry`], and
//! [`WsRegistries`], a provider of [`WsModule`], installs each `WsServer<G>`.
//!
//! [`WsModule`]: crate::WsModule

use std::any::TypeId;

use nest_rs_core::{ContainerBuilder, Discoverable, inventory};

/// One registry a linked gateway needs.
pub struct WsRegistryEntry {
    /// `TypeId::of::<WsServer<G>>()`, the container key.
    pub key: fn() -> TypeId,
    /// How the key reads in a boot error — `"WsServer<ChatGateway>"`.
    pub label: &'static str,
    /// Install `WsServer<G>::default()` under [`key`](Self::key).
    pub provide: fn(ContainerBuilder) -> ContainerBuilder,
}

inventory::collect!(WsRegistryEntry);

/// Whether a linked gateway submitted the registry keyed `key`.
pub(crate) fn is_linked(key: TypeId) -> bool {
    inventory::iter::<WsRegistryEntry>().any(|entry| (entry.key)() == key)
}

/// Installs every linked gateway's [`WsServer<G>`](crate::WsServer), as a
/// provider of [`WsModule`](crate::WsModule).
///
/// Not module-gated: `ReachableProviders` is only known after this register
/// phase, and nothing is mounted or exposed, only an idle registry created.
pub struct WsRegistries;

impl Discoverable for WsRegistries {
    /// The keys this provider installs on `WsModule`'s behalf, so the access
    /// graph attributes `WsServer<ChatGateway>` to `WsModule`.
    fn also_provides() -> Vec<(TypeId, &'static str)> {
        inventory::iter::<WsRegistryEntry>()
            .map(|entry| ((entry.key)(), entry.label))
            .collect()
    }

    fn register(builder: ContainerBuilder) -> ContainerBuilder {
        inventory::iter::<WsRegistryEntry>().fold(builder, |builder, entry| {
            // A duplicate submission is reported by the container's duplicate-provider check.
            (entry.provide)(builder)
        })
    }
}
