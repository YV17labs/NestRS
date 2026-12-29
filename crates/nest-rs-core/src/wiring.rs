//! The kernel's **wire** step: each registry a module fills from the assembled
//! container is filled once, after the seal and before any transport is built
//! or any lifecycle hook runs.
//!
//! A module attaches its wiring with
//! [`ContainerBuilder::provide_wiring`](crate::ContainerBuilder::provide_wiring);
//! the boot drains every one, in registration order, as its last step, after
//! checking each app-wide layer pool the root module declares, so a pool every
//! site composes from is refused before a site reads it. A registry the app's
//! code reads is filled here, never by a lifecycle hook: a hook that ran first
//! would read it empty.

use crate::container::Container;
use crate::discovery::Discovery;
use crate::error::WiringFailedError;
use crate::layer_chain::__private::GlobalPoolCheck;

/// The function a wiring runs: synchronous, so no I/O slows the boot from here.
pub(crate) type Wire = fn(&Container) -> anyhow::Result<()>;

/// A wiring a module attached with
/// [`ContainerBuilder::provide_wiring`](crate::ContainerBuilder::provide_wiring)
/// — readable through [`Discovery::meta`], built only by the kernel.
pub struct WiringContribution {
    name: &'static str,
    wire: Wire,
}

impl WiringContribution {
    pub(crate) fn new(name: &'static str, wire: Wire) -> Self {
        Self { name, wire }
    }

    /// The registry this wiring fills, as a boot failure names it
    /// (`"nest_rs::events::listeners"`).
    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// The type name of a trait object the app bound, attached to its key.
pub struct BoundTrait(pub &'static str);

/// What a crate says of a boot whether or not the app imports its module, read once every
/// wiring ran: it names what is inert, and mounts nothing.
pub struct LinkedReport(pub fn(&Container));

inventory::collect!(LinkedReport);

/// Check every app-wide layer pool, then run every attached wiring against the
/// sealed `container`, in registration order; the first that fails ends the
/// boot naming its registry.
pub(crate) fn wire(container: &Container) -> Result<(), WiringFailedError> {
    for pool in Discovery::new(container).meta::<GlobalPoolCheck>() {
        (pool.meta.check)(container).map_err(|source| WiringFailedError {
            registry: pool.meta.pool,
            source,
        })?;
    }
    for contribution in Discovery::new(container).meta::<WiringContribution>() {
        let registry = contribution.meta.name;
        (contribution.meta.wire)(container)
            .map_err(|source| WiringFailedError { registry, source })?;
        tracing::debug!(
            target: crate::target::CONTAINER,
            registry,
            "registry wired",
        );
    }
    for report in inventory::iter::<LinkedReport>() {
        (report.0)(container);
    }
    Ok(())
}
