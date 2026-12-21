//! Ownership of the per-namespace [`WsServer<N>`](crate::WsServer) registries:
//! each gateway naming a marker submits a link-time [`WsNamespaceEntry`], and
//! [`WsNamespaces`], a provider of [`WsModule`], installs one `WsServer<N>` per
//! marker, however many gateways name it.
//!
//! [`WsModule`]: crate::WsModule

use std::any::TypeId;
use std::collections::HashSet;

use nest_rs_core::{ContainerBuilder, Discoverable, inventory};

use crate::server::{ConnId, WsServer};

/// The registry a linked `#[gateway(namespace = N)]` needs, submitted by each
/// gateway naming `N`.
pub struct WsNamespaceEntry {
    /// `TypeId::of::<WsServer<N>>()`, the container key.
    pub key: fn() -> TypeId,
    /// How the key reads in a boot error — `"WsServer<NotifyNs>"`.
    pub label: &'static str,
    /// Install `WsServer<N>::default()` under [`key`](Self::key).
    pub provide: fn(ContainerBuilder) -> ContainerBuilder,
}

inventory::collect!(WsNamespaceEntry);

/// The registries the binary links beside the default, each once whatever the number of
/// gateways naming its marker; `namespace = Global` names the default and adds none.
fn registries() -> impl Iterator<Item = &'static WsNamespaceEntry> {
    beside_the_default(inventory::iter::<WsNamespaceEntry>())
}

fn beside_the_default<'e>(
    entries: impl Iterator<Item = &'e WsNamespaceEntry>,
) -> impl Iterator<Item = &'e WsNamespaceEntry> {
    let mut seen = HashSet::from([TypeId::of::<WsServer>()]);
    entries.filter(move |entry| seen.insert((entry.key)()))
}

/// Where the registry `key` names starts counting its connections, and its step: the default
/// from 0, each marker's from its own place after it, in steps of how many registries the
/// binary links, so no two give one number.
pub(crate) fn numbering(key: TypeId) -> (ConnId, ConnId) {
    turn(key, registries())
}

fn turn<'e>(
    key: TypeId,
    registries: impl Iterator<Item = &'e WsNamespaceEntry>,
) -> (ConnId, ConnId) {
    let (mut start, mut step) = (0, 1);
    for entry in registries {
        if (entry.key)() == key {
            start = step;
        }
        step += 1;
    }
    (start, step)
}

/// Installs every linked namespace's [`WsServer<N>`](crate::WsServer), as a
/// provider of [`WsModule`](crate::WsModule).
///
/// Not module-gated: `ReachableProviders` is only known after this register
/// phase, and nothing is mounted or exposed, only an idle registry created.
pub struct WsNamespaces;

impl Discoverable for WsNamespaces {
    /// The keys this provider installs on `WsModule`'s behalf, so the access
    /// graph attributes `WsServer<NotifyNs>` to `WsModule`.
    fn also_provides() -> Vec<(TypeId, &'static str)> {
        registries()
            .map(|entry| ((entry.key)(), entry.label))
            .collect()
    }

    fn register(builder: ContainerBuilder) -> ContainerBuilder {
        registries().fold(builder, |builder, entry| (entry.provide)(builder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::Global;

    struct Feed;
    struct Rooms;

    fn entry<N: 'static>(label: &'static str) -> WsNamespaceEntry {
        WsNamespaceEntry {
            key: || TypeId::of::<WsServer<N>>(),
            label,
            provide: |builder| builder.provide(<WsServer<N>>::default()),
        }
    }

    #[test]
    fn a_marker_several_gateways_name_is_one_registry_and_global_is_the_default() {
        let entries = [
            entry::<Feed>("WsServer<Feed>"),
            entry::<Rooms>("WsServer<Rooms>"),
            entry::<Feed>("WsServer<Feed>"),
            entry::<Global>("WsServer<Global>"),
        ];
        let labels: Vec<_> = beside_the_default(entries.iter())
            .map(|entry| entry.label)
            .collect();
        assert_eq!(labels, ["WsServer<Feed>", "WsServer<Rooms>"]);
    }

    #[test]
    fn each_registry_starts_at_its_own_place_and_steps_over_the_others() {
        let entries = [
            entry::<Feed>("WsServer<Feed>"),
            entry::<Rooms>("WsServer<Rooms>"),
        ];
        let turn_of = |key| turn(key, entries.iter());
        assert_eq!(turn_of(TypeId::of::<WsServer>()), (0, 3));
        assert_eq!(turn_of(TypeId::of::<WsServer<Feed>>()), (1, 3));
        assert_eq!(turn_of(TypeId::of::<WsServer<Rooms>>()), (2, 3));
        assert_eq!(turn(TypeId::of::<WsServer>(), [].iter()), (0, 1));
    }
}
