//! [`EventsView`] — what a layer reads of the listener call it runs around,
//! and how it skips one.

use nest_rs_core::{Edge, EdgeView, Settled, UnitView};

/// The events edge's view of one listener call, which a layer written for them
/// names: the event it was emitted for and the listener it calls.
///
/// A layer settles the call without running it through [`skip`](Self::skip):
///
/// ```
/// use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
/// use nest_rs_events::EventsView;
///
/// /// Keeps the audit listeners quiet while a backfill replays history.
/// #[derive(Layer)]
/// struct BackfillingInterceptor;
///
/// #[async_trait]
/// impl Interceptor<EventsView> for BackfillingInterceptor {
///     async fn intercept(&self, cx: &mut UnitContext<'_, EventsView>, next: Next<'_>) -> Outcome {
///         let call = cx.view_mut();
///         if call.listener().starts_with("AuditListener::") {
///             return Ok(call.skip());
///         }
///         next.run(cx).await
///     }
/// }
/// ```
#[derive(Debug)]
pub struct EventsView {
    event: &'static str,
    listener: &'static str,
}

impl EventsView {
    pub(crate) const fn new(event: &'static str, listener: &'static str) -> Self {
        Self { event, listener }
    }

    /// The event's type, as `std::any::type_name` spells it, for code comparing
    /// it; a line says the last segment.
    pub fn event(&self) -> &'static str {
        self.event
    }

    /// The listener called, as `Host::method`.
    pub fn listener(&self) -> &'static str {
        self.listener
    }

    /// Settle the call without running the listener; the dispatch goes on with
    /// the next one.
    ///
    /// From an exception filter, it answers a failed call: the failure is said
    /// at `warn` rather than `error`, and its unit of work still rolls back.
    pub fn skip(&mut self) -> Settled {
        nest_rs_core::__private::settled()
    }
}

impl EdgeView for EventsView {
    const EDGE: Edge = Edge::Events;
}

impl UnitView for EventsView {}
