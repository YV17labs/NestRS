//! [`IndicatorEntry`] — the check of a resource, attached by the module that opens it and run
//! by the probes of an app that serves them.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;

use serde::Serialize;

use crate::container::Container;
use crate::module::Module;

/// Which Kubernetes-style probe an indicator participates in.
///
/// Exhaustive on purpose: Kubernetes' container probes are these three, so a
/// caller matches each and never needs a `_` arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed by Kubernetes, whose container probes are these three"
)]
pub enum ProbeKind {
    /// Liveness — is the process healthy enough to keep running?
    Liveness,
    /// Readiness — can the process serve traffic right now?
    Readiness,
    /// Startup — has the process finished initializing?
    Startup,
}

impl ProbeKind {
    /// The word a line names this probe by.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Liveness => "liveness",
            Self::Readiness => "readiness",
            Self::Startup => "startup",
        }
    }
}

/// The boxed future one indicator's check resolves to, borrowing the [`Container`].
pub type IndicatorFuture<'a> = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send + 'a>>;

/// The check an indicator runs: a function pointer, because `#[indicators]` submits its own
/// to `inventory` from a `const` context.
pub type IndicatorRun = for<'a> fn(&'a Container) -> IndicatorFuture<'a>;

/// An indicator a module attaches to the container from its `register` — how a
/// resource the framework opens, once per instance, ships its check: the
/// module opening the resource attaches it, so no app imports a check of its
/// own, and an app importing `HealthModule` runs it; an `inventory` entry cannot
/// be generic, and metadata is gated by construction, since only an imported
/// module registers.
///
/// Its name is the probe body's key, read off the crate owning the resource
/// and the instance, never chosen: `seaorm`, `redis`, `redis:cache`,
/// `storage` — a package's rooted at its crate, `nestrs_acme`. An app's own
/// indicator keeps its method name through `#[indicators]`.
///
/// ```
/// use nest_rs_core::{
///     App, Container, ContainerBuilder, Discovery, IndicatorEntry, IndicatorFuture, Module,
///     ProbeKind, Registering, module,
/// };
///
/// fn ping(_container: &Container) -> IndicatorFuture<'_> {
///     Box::pin(async { Ok(()) })
/// }
///
/// struct PoolModule;
///
/// impl Module for PoolModule {
///     fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
///         builder.provide_meta(IndicatorEntry::new::<Self>("pool", ProbeKind::Readiness, ping))
///     }
/// }
///
/// #[module(imports = [PoolModule])]
/// struct AppModule;
/// # #[nest_rs_core::main]
/// # async fn main() -> anyhow::Result<()> {
/// let app = App::builder().module::<AppModule>().build().await?;
/// let attached = Discovery::new(app.container()).meta::<IndicatorEntry>();
/// assert_eq!(attached[0].meta.name(), "pool");
/// # Ok(())
/// # }
/// ```
pub struct IndicatorEntry {
    name: Cow<'static, str>,
    kind: ProbeKind,
    origin: &'static str,
    run: IndicatorRun,
}

impl IndicatorEntry {
    /// The indicator `name` on the `kind` probe, attached by the module `M`
    /// and answering through `run`.
    pub fn new<M: Module>(
        name: impl Into<Cow<'static, str>>,
        kind: ProbeKind,
        run: IndicatorRun,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            origin: std::any::type_name::<M>(),
            run,
        }
    }

    /// Its key in a probe's body.
    pub const fn name(&self) -> &Cow<'static, str> {
        &self.name
    }

    /// The probe it answers on.
    pub const fn kind(&self) -> ProbeKind {
        self.kind
    }

    /// The type path of the module that attached it, as a boot refusal names it.
    pub const fn origin(&self) -> &'static str {
        self.origin
    }

    /// Its check, run against the container of the app it is attached in.
    pub const fn run(&self) -> IndicatorRun {
        self.run
    }
}
