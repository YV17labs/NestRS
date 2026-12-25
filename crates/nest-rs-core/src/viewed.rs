//! [`Viewed`], a layer as a chain holds it: called through the view its impl
//! names, on the units [`UnitsOf`] says have it.

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use crate::dispatch::BoxFuture;
use crate::exception_filter::__private::ErasedExceptionFilter;
use crate::exception_filter::{Catch, Caught, ExceptionFilter};
use crate::interceptor::{Interceptor, Next};
use crate::layer::Layer;
use crate::operation_log::Unit;
use crate::outcome::{Failure, Outcome};
use crate::unit_context::{EdgeView, EveryEdge, UnitContext};

/// The units a layer runs on, by the view its impl names: one edge's, or, when
/// it names none, every edge's ([`EveryEdge`]). Sealed.
// The words of [`EdgeView`], which rustc says in place of these where the bound
// is a struct's.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an edge's view",
    label = "expected an edge's view, such as `HttpView`"
)]
pub trait UnitsOf: sealed::Sealed + 'static {
    /// Whether `unit`'s view is this one.
    #[doc(hidden)]
    fn holds(unit: Unit) -> bool;

    /// `cx` naming this view, when it is its unit's.
    #[doc(hidden)]
    fn named<'c, 'a>(cx: &'c mut UnitContext<'a>) -> Option<&'c mut UnitContext<'a, Self>>;
}

impl UnitsOf for EveryEdge {
    fn holds(_: Unit) -> bool {
        true
    }

    fn named<'c, 'a>(cx: &'c mut UnitContext<'a>) -> Option<&'c mut UnitContext<'a>> {
        Some(cx)
    }
}

impl<V: EdgeView> UnitsOf for V {
    fn holds(unit: Unit) -> bool {
        unit.edge() == Some(V::EDGE)
    }

    fn named<'c, 'a>(cx: &'c mut UnitContext<'a>) -> Option<&'c mut UnitContext<'a, V>> {
        cx.naming()
    }
}

mod sealed {
    use crate::unit_context::{EdgeView, EveryEdge};

    pub trait Sealed {}
    impl Sealed for EveryEdge {}
    impl<V: EdgeView> Sealed for V {}
}

/// The provider `L`, called through the view `V` its impl names.
pub(crate) struct Viewed<V: ?Sized, L> {
    layer: Arc<L>,
    view: PhantomData<fn(&V)>,
}

impl<V: ?Sized, L> Viewed<V, L> {
    pub(crate) fn new(layer: Arc<L>) -> Self {
        Self {
            layer,
            view: PhantomData,
        }
    }
}

/// A layer ran on a unit another edge dispatched: its site bound it for a view
/// its units do not have. The unit fails, never passes.
#[derive(Debug, thiserror::Error)]
#[error("`{layer}` is bound for `{view}`, which is not the view of a `{unit}` unit")]
struct OtherView {
    layer: &'static str,
    view: &'static str,
    unit: &'static str,
}

impl<V: UnitsOf + ?Sized, L: Layer> Viewed<V, L> {
    fn other_view(&self, unit: Unit) -> OtherView {
        OtherView {
            layer: self.layer.name(),
            view: std::any::type_name::<V>(),
            unit: unit.name(),
        }
    }
}

impl<V: UnitsOf + ?Sized, L: Layer> Layer for Viewed<V, L> {
    fn priority(&self) -> i8 {
        self.layer.priority()
    }

    fn name(&self) -> &'static str {
        self.layer.name()
    }
}

// Hand-written to match what `#[async_trait]` generates: the macro would box
// the already boxed future a second time on every call.
impl<V: UnitsOf + ?Sized, I: Interceptor<V>> Interceptor for Viewed<V, I> {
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
        let unit = cx.unit();
        match V::named(cx) {
            Some(cx) => self.layer.intercept(cx, next),
            None => {
                let refused = self.other_view(unit);
                Box::pin(async move { Err(refused.into()) })
            }
        }
    }
}

impl<V: UnitsOf + ?Sized, F: ExceptionFilter<V>> ErasedExceptionFilter for Viewed<V, F> {
    fn try_catch<'a>(
        &'a self,
        failure: &'a Failure,
        cx: &'a mut UnitContext<'_>,
    ) -> Option<BoxFuture<'a, Caught>> {
        let exception = F::Exception::__find(failure)?;
        let unit = cx.unit();
        let Some(cx) = V::named(cx) else {
            tracing::error!(
                target: crate::target::LAYERS,
                error = %self.other_view(unit),
                "an exception filter declined a unit it is not bound for",
            );
            return None;
        };
        Some(self.layer.catch(exception, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::{Tail, dispatch};
    use crate::outcome::__private::settled;
    use crate::site::{GlobalLayers, SiteDeclaration, SiteLayers, UnitChains};
    use crate::testing::{HandlerFailed, JobView, RecordingTail, SEND, TrailView};
    use crate::unit_context::new_unit_context;
    use crate::{Container, ContainerBuilder, Layer, async_trait};

    /// Written for the other edge's units, whose site a message's is not.
    #[derive(Layer)]
    struct OnJobs;

    #[async_trait]
    impl Interceptor<JobView> for OnJobs {
        async fn intercept(&self, cx: &mut UnitContext<'_, JobView>, next: Next<'_>) -> Outcome {
            next.run(cx).await
        }
    }

    #[async_trait]
    impl ExceptionFilter<JobView> for OnJobs {
        type Exception = HandlerFailed;

        async fn catch(&self, _: &HandlerFailed, _: &mut UnitContext<'_, JobView>) -> Caught {
            Caught::Answered(settled())
        }
    }

    fn container() -> Container {
        ContainerBuilder::default()
            .provide(OnJobs)
            .build()
            .expect("the container builds")
    }

    async fn message(layers: fn() -> SiteLayers, tail: &mut impl Tail) -> (Outcome, Vec<String>) {
        let declared = SiteDeclaration {
            layers,
            global: GlobalLayers::NONE,
            guard_stage: None,
            class_gate: None,
        };
        let chains = UnitChains::compose(&container(), &SEND, &declared)
            .unwrap_or_else(|unresolved| panic!("the site composes: {unresolved}"));
        let mut view = TrailView::new();
        let mut cx = new_unit_context(&SEND, &mut view, None, None);
        let outcome = dispatch(&mut cx, &chains, tail).await;
        (outcome, view.steps())
    }

    #[tokio::test]
    async fn an_interceptor_reaching_another_edges_unit_fails_it_before_the_handler() {
        let bound = || SiteLayers {
            method_interceptors: vec![crate::interceptor::interceptor::<JobView, OnJobs>()],
            ..SiteLayers::default()
        };
        let (outcome, steps) = message(bound, &mut RecordingTail::ok()).await;
        let failure = outcome.expect_err("the unit fails, never passes");
        let refused = failure.find::<OtherView>().map(ToString::to_string);
        assert!(
            refused.is_some_and(|said| said.contains("OnJobs") && said.contains("ws.message")),
            "{failure:?}",
        );
        assert!(steps.is_empty(), "the handler never ran: {steps:?}");
    }

    #[tokio::test]
    async fn an_exception_filter_reaching_another_edges_unit_declines_it_and_says_so() {
        let logs = nest_rs_testing::LogCapture::install();
        let bound = || SiteLayers {
            method_exception_filters: vec![crate::exception_filter::exception_filter::<
                JobView,
                OnJobs,
            >()],
            ..SiteLayers::default()
        };
        let (outcome, steps) = message(bound, &mut RecordingTail::failing()).await;
        assert!(
            outcome.is_err_and(|failure| !failure.is_answered()),
            "left to the edge's own rule",
        );
        assert_eq!(steps, ["handler"]);
        let said = logs.expect_one(
            crate::target::LAYERS,
            "an exception filter declined a unit it is not bound for",
        );
        assert_eq!(said.level, "error");
    }
}
