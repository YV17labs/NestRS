//! [`Interceptor`], the layer around one unit on any edge, [`Next`], the rest
//! of the unit it runs around, the [`InterceptorSpec`] a site binds one with,
//! and [`GlobalInterceptors`], the app-wide pool a root module declares.

use std::any::{TypeId, type_name};
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;

use crate::access::ProviderOrder;
use crate::ambient::install_pending;
use crate::container::Container;
use crate::dispatch::{ErasedTail, after_unit_stage};
use crate::layer::Layer;
use crate::layer_chain::__private::{GlobalLayer, ResolvedLayer};
use crate::layer_chain::LayerSpec;
use crate::outcome::Outcome;
use crate::site::UnitChains;
use crate::unit_context::{EdgeView, EveryEdge, UnitContext, take_pending};
use crate::viewed::{UnitsOf, Viewed};

/// Around one unit on any edge: before the rest of it, after it, or instead of
/// it — answering through the edge's view when that view can hold a reply.
///
/// One written for a single edge names its view, `impl Interceptor<HttpView>`,
/// and reads it with [`cx.view()`](UnitContext::view): bound on another edge, it
/// does not compile. One naming none runs on every edge's units.
///
/// An interceptor runs at the handler stage, after the guards and the
/// posture's class gate, unless its module declares it at the unit stage
/// (`#[interceptor(stage = unit)]`), around the guards. App-wide at the handler
/// stage, it is the root's to list, in [`GlobalInterceptors`]. What it returns says
/// whether the unit ran or was answered ([`Settled`](crate::Settled)), so
/// returning neither does not compile; and once the rest of the unit failed,
/// answering success leaves it failed, with one `warn` naming the
/// interceptor.
///
/// ```
/// use std::error::Error;
/// use std::sync::Arc;
/// use nest_rs_core::{
///     Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
/// };
///
/// #[derive(Layer)]
/// struct AuditInterceptor;
///
/// #[async_trait]
/// impl Interceptor for AuditInterceptor {
///     async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
///         let outcome = next.run(cx).await;
///         nest_rs_core::tracing::info!(
///             target: "app::audit",
///             unit = cx.unit().name(),
///             ok = outcome.is_ok(),
///             "unit audited",
///         );
///         outcome
///     }
/// }
///
/// #[derive(Layer)]
/// struct OpaqueExceptionFilter;
///
/// #[async_trait]
/// impl ExceptionFilter for OpaqueExceptionFilter {
///     type Exception = dyn Error + Send + Sync;
///
///     async fn catch(&self, _: &Self::Exception, _: &mut UnitContext<'_>) -> Caught {
///         Caught::Declined
///     }
/// }
/// # use nest_rs_core::__private::{
/// #     GlobalLayers, HandlerDeclaration, MetaLevels, Site, SiteDeclaration, SiteLayers, Tail,
/// #     declare_handler, declare_site, declare_unit, dispatch, exception_filter, interceptor,
/// #     new_unit_context,
/// # };
/// # use nest_rs_core::{EveryEdge, Handler, Posture, UnitView, operation_log::Kind};
/// # struct Chat;
/// # struct ChatView;
/// # impl UnitView for ChatView {}
/// # struct Reply;
/// # impl Tail for Reply {
/// #     async fn call(&mut self, _: &mut UnitContext<'_>) -> Outcome {
/// #         Err(std::io::Error::other("the store is down").into())
/// #     }
/// # }
/// # static SEND: Handler = declare_handler::<Chat>(HandlerDeclaration {
/// #     unit: declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message"),
/// #     host_name: "Chat",
/// #     method: "send",
/// #     address: "send",
/// #     posture: Posture::Gated,
/// #     meta: MetaLevels::default,
/// # });
/// # fn layers() -> SiteLayers {
/// #     SiteLayers {
/// #         method_interceptors: vec![interceptor::<EveryEdge, AuditInterceptor>(), interceptor::<EveryEdge, Arc<AuditInterceptor>>(), interceptor::<EveryEdge, Arc<Arc<AuditInterceptor>>>()],
/// #         method_exception_filters: vec![exception_filter::<EveryEdge, OpaqueExceptionFilter>()],
/// #         ..SiteLayers::default()
/// #     }
/// # }
/// # static SITE: Site = declare_site(&SEND, SiteDeclaration {
/// #     layers,
/// #     global: GlobalLayers::ALL,
/// #     guard_stage: None,
/// #     class_gate: None,
/// # });
/// # #[nest_rs_core::main]
/// # async fn main() -> anyhow::Result<()> {
/// # let container = nest_rs_core::Container::builder()
/// #     .provide(AuditInterceptor)
/// #     .provide(Arc::new(AuditInterceptor))
/// #     .provide(Arc::new(Arc::new(AuditInterceptor)))
/// #     .provide(OpaqueExceptionFilter)
/// #     .build()?;
/// # let chains = SITE.chains(&container)?;
/// # let unit = tokio::spawn(async move {
/// #     let mut view = ChatView;
/// #     let mut cx = new_unit_context(&SEND, &mut view, None, None);
/// #     dispatch(&mut cx, &chains, &mut Reply).await.is_err()
/// # });
/// # assert!(unit.await?);
/// # Ok(())
/// # }
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an interceptor of `{V}` units",
    label = "bound at a site whose units are `{V}`",
    note = "write `impl Interceptor<{V}> for {Self}`, or `impl Interceptor for {Self}` to run on \
            every edge's units — `async fn intercept(&self, cx: &mut UnitContext<'_, {V}>, next: \
            Next<'_>) -> Outcome` — beside `Layer`",
    note = "one written for a single edge is bound to its units: on a host of that edge, in \
            `GlobalInterceptors<(…), HttpView>`, or by `#[interceptor(stage = unit, view = \
            HttpView)]`"
)]
#[async_trait]
pub trait Interceptor<V: UnitsOf + ?Sized = EveryEdge>: Layer {
    /// Run around one unit: call `next.run(cx)` once to run the rest of it,
    /// or answer instead of it.
    async fn intercept(&self, cx: &mut UnitContext<'_, V>, next: Next<'_>) -> Outcome;
}

/// An interceptor naming no view runs on every edge's units, so on each one's.
#[diagnostic::do_not_recommend]
impl<V: EdgeView, I: Interceptor> Interceptor<V> for I {
    fn intercept<'life0, 'life1, 'life2, 'life3, 'async_trait>(
        &'life0 self,
        cx: &'life1 mut UnitContext<'life2, V>,
        next: Next<'life3>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        Self: 'async_trait,
    {
        <I as Interceptor>::intercept(self, cx, next)
    }
}

// Hand-written to match what `#[async_trait]` generates: the macro would box
// the already boxed future a second time on every call.
impl<T: Interceptor + ?Sized> Interceptor for Arc<T> {
    fn intercept<'life0, 'life1, 'life2, 'life3, 'async_trait>(
        &'life0 self,
        cx: &'life1 mut UnitContext<'life2>,
        next: Next<'life3>,
    ) -> Pin<Box<dyn Future<Output = Outcome> + Send + 'async_trait>>
    where
        'life0: 'async_trait,
        'life1: 'async_trait,
        'life2: 'async_trait,
        'life3: 'async_trait,
        Self: 'async_trait,
    {
        (**self).intercept(cx, next)
    }
}

/// The rest of the unit an [`Interceptor`] runs around: the interceptors still
/// to run, then the stages after theirs, then the handler.
///
/// It runs once — [`run`](Self::run) consumes it:
///
/// ```compile_fail,E0382
/// use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
///
/// #[derive(Layer)]
/// struct RetryInterceptor;
///
/// #[async_trait]
/// impl Interceptor for RetryInterceptor {
///     async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
///         match next.run(cx).await {
///             Ok(settled) => Ok(settled),
///             Err(_) => next.run(cx).await,
///         }
///     }
/// }
/// ```
pub struct Next<'a> {
    links: &'a [ResolvedLayer<dyn Interceptor>],
    rest: Rest<'a>,
}

/// What follows the interceptors of a [`Next`].
pub(crate) enum Rest<'a> {
    /// The unit stage's: the guard stage, the class gate, the exception
    /// filters, the handler stage and the tail.
    Unit {
        chains: &'a UnitChains,
        tail: &'a mut (dyn ErasedTail + 'a),
    },
    /// The handler stage's: the tail.
    Tail(&'a mut (dyn ErasedTail + 'a)),
}

impl<'a> Next<'a> {
    pub(crate) fn new(links: &'a [ResolvedLayer<dyn Interceptor>], rest: Rest<'a>) -> Self {
        Self { links, rest }
    }

    /// Run the rest of the unit, once. What the stage running it attached
    /// becomes ambient inside it, and only there.
    pub async fn run(self, cx: &mut UnitContext<'_>) -> Outcome {
        let pending = take_pending(cx);
        let outcome = if pending.is_empty() {
            self.proceed(cx).await
        } else {
            install_pending(pending, self.proceed(cx)).await
        };
        cx.set_failed_inner(outcome.as_ref().err());
        outcome
    }

    async fn proceed(self, cx: &mut UnitContext<'_>) -> Outcome {
        match self.links.split_first() {
            Some((link, links)) => call_link(link, cx, Next::new(links, self.rest)).await,
            None => match self.rest {
                Rest::Unit { chains, tail } => after_unit_stage(cx, chains, tail).await,
                Rest::Tail(tail) => tail.call_boxed(cx).await,
            },
        }
    }
}

/// Run the handler stage: `links` outermost first, then the tail.
///
/// Not `Next::proceed`: the unit stage's future holds this one, so holding
/// that one here would make it infinitely sized (E0733).
pub(crate) async fn run_handler_stage(
    cx: &mut UnitContext<'_>,
    links: &[ResolvedLayer<dyn Interceptor>],
    tail: &mut (dyn ErasedTail + '_),
) -> Outcome {
    match links.split_first() {
        Some((link, links)) => call_link(link, cx, Next::new(links, Rest::Tail(tail))).await,
        None => tail.call_boxed(cx).await,
    }
}

/// Run one interceptor, keeping the unit failed when it answers success after
/// the rest of the unit failed.
async fn call_link(
    link: &ResolvedLayer<dyn Interceptor>,
    cx: &mut UnitContext<'_>,
    next: Next<'_>,
) -> Outcome {
    cx.set_failed_inner(None);
    // `as_ref()` dispatches on the erased interceptor: the `Arc<T>` forward
    // would nest a second boxed future around every link.
    let outcome = link.layer.as_ref().intercept(cx, next).await;
    match (outcome, cx.take_failed_inner()) {
        (Ok(settled), Some(inner)) => {
            tracing::warn!(
                target: crate::target::LAYERS,
                layer = crate::type_name::shorten(link.name),
                unit = cx.unit().name(),
                error = crate::error_message(inner.error()),
                "a layer answered success for a failed unit; the unit stays failed",
            );
            Err(inner.answered(settled))
        }
        (outcome, _) => outcome,
    }
}

/// One interceptor a site binds, resolved against the container when the site
/// composes its chains.
pub struct InterceptorSpec(pub(crate) LayerSpec<dyn Interceptor>);

impl fmt::Debug for InterceptorSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("InterceptorSpec")
            .field(&self.0.name)
            .finish()
    }
}

/// The [`InterceptorSpec`] of `I`, the provider of that type a module imports,
/// bound at a site whose units' view is `V`.
pub fn interceptor<V: UnitsOf + ?Sized, I: Interceptor<V>>() -> InterceptorSpec {
    InterceptorSpec(layer_spec::<V, I>())
}

fn layer_spec<V: UnitsOf + ?Sized, I: Interceptor<V>>() -> LayerSpec<dyn Interceptor> {
    LayerSpec::new(TypeId::of::<I>(), type_name::<I>(), |container| {
        container
            .get::<I>()
            .map(|interceptor| Arc::new(Viewed::<V, I>::new(interceptor)) as Arc<dyn Interceptor>)
    })
    .running_on(V::holds)
}

/// The interceptors every unit runs at the handler stage, after its guards and
/// its posture's class gate, first listed outermost — declared once, in the
/// providers of the module the app boots, so the binary and its test suites run
/// the same pool, and the one place an app-wide interceptor at that stage is
/// written. A module the app imports listing it fails the boot, as does a
/// second declaration. Each entry is a provider, registered here unless the app
/// already registers it, so what it injects is held to the root's imports.
///
/// An interceptor that must run around the guards — a timing, a challenge
/// stamped on a refusal — is declared `#[interceptor(stage = unit)]` by its
/// module instead.
///
/// It runs around every edge's units; one naming a view, `GlobalInterceptors<(…),
/// HttpView>`, around that edge's alone and beside this one, in the order the
/// root lists them.
///
/// ```
/// use nest_rs_core::{
///     App, GlobalInterceptors, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
///     injectable, module,
/// };
///
/// #[injectable]
/// #[derive(Layer)]
/// struct AuditInterceptor;
///
/// #[async_trait]
/// impl Interceptor for AuditInterceptor {
///     async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
///         next.run(cx).await
///     }
/// }
///
/// #[module(providers = [GlobalInterceptors<(AuditInterceptor,)>])]
/// struct AppModule;
/// # #[nest_rs_core::main]
/// # async fn main() -> anyhow::Result<()> {
///
/// let app = App::builder().module::<AppModule>().build().await?;
/// # Ok(())
/// # }
/// ```
pub struct GlobalInterceptors<I, V = EveryEdge>(PhantomData<fn(&V) -> I>)
where
    I: GlobalInterceptorList<V>,
    V: UnitsOf + ?Sized;

/// An interceptor of the units whose view is `V`, asked where it is declared for
/// more than one host: in the app's list, or by its module.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an interceptor of the units it is declared for",
    label = "declared for the units of the view named here, every edge's when none is",
    note = "written for one edge, it is declared with that edge's view: in the app's list, \
            `GlobalInterceptors<(…), HttpView>`; on the struct, `#[interceptor(stage = unit, \
            view = HttpView)]`",
    note = "written for every edge, it is `impl Interceptor for {Self}` — `async fn \
            intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome` — beside \
            `Layer`"
)]
pub trait DeclaredInterceptor<V: UnitsOf + ?Sized = EveryEdge>: Interceptor<V> {}

#[diagnostic::do_not_recommend]
impl<V: UnitsOf + ?Sized, I: Interceptor<V>> DeclaredInterceptor<V> for I {}

/// A tuple of interceptors — `(AuditInterceptor,)` to eight of them — run in the order
/// written. Sealed: only tuples are lists.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a list of interceptors",
    label = "expected a list, `(AuditInterceptor,)`",
    note = "the list first, the view second: `GlobalInterceptors<(AuditInterceptor,), HttpView>`",
    note = "a list is a tuple of one to eight interceptors, and one alone keeps its comma"
)]
pub trait GlobalInterceptorList<V: ?Sized = EveryEdge>: listed::Listed<V> + 'static {
    /// Each interceptor's spec, in order.
    #[doc(hidden)]
    fn __specs() -> Vec<LayerSpec<dyn Interceptor>>;

    /// Each entry, as the provider a pool registers where nothing else did.
    #[doc(hidden)]
    fn __providers() -> Vec<crate::layer_chain::__private::PooledProvider>;
}

mod listed {
    pub trait Listed<V: ?Sized> {}
}

crate::__global_layer_pool! {
    pool: GlobalInterceptors,
    view: V: UnitsOf,
    list: GlobalInterceptorList<V>,
    sealed: listed::Listed<V>,
    layer: dyn Interceptor,
    each: DeclaredInterceptor<V> => layer_spec,
}

impl GlobalLayer for dyn Interceptor {
    const KIND: &'static str = "interceptor";
    const POOL: &'static str = "GlobalInterceptors";
}

/// `interceptor` is private: its tier-2 items live here, reached only through
/// the crate's `__private`.
pub(crate) mod __private {
    use super::{DeclaredInterceptor, Interceptor, layer_spec};
    use crate::container::ContainerBuilder;
    use crate::layer_chain::LayerSpec;
    use crate::viewed::UnitsOf;

    /// An interceptor a module brings around every unit it serves, attached to
    /// its provider so only an imported module's reaches a site.
    pub struct InterceptorRegistration {
        pub(crate) spec: LayerSpec<dyn Interceptor>,
    }

    /// Register `I`, already provided, at the unit stage of the units whose
    /// view is `V` — what `#[interceptor(stage = unit)]` expands to.
    pub fn register_interceptor<V: UnitsOf + ?Sized, I: DeclaredInterceptor<V>>(
        builder: ContainerBuilder,
    ) -> ContainerBuilder {
        let spec = layer_spec::<V, I>();
        tracing::debug!(
            target: crate::target::LAYERS,
            layer = crate::type_name::shorten(spec.name),
            "interceptor registered",
        );
        builder.attach_meta::<I, InterceptorRegistration>(InterceptorRegistration { spec })
    }
}

/// The interceptors the app's modules brought, in import order.
pub(crate) fn module_interceptors(container: &Container) -> Vec<&LayerSpec<dyn Interceptor>> {
    let order = container.get::<ProviderOrder>();
    let mut found: Vec<&LayerSpec<dyn Interceptor>> = container
        .metadata_entries(TypeId::of::<__private::InterceptorRegistration>())
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .meta
                .downcast_ref::<__private::InterceptorRegistration>()
                .map(|registration| &registration.spec)
        })
        .collect();
    // Stable: registration order where the container records no declaration
    // order.
    found.sort_by_key(|spec| order.as_ref().map_or(0, |order| order.rank(spec.type_id)));
    found
}
