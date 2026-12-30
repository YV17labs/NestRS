//! [`UnitContext`], what a layer knows about the unit it runs around, with the
//! edge's [`UnitView`] of it and the [`Peer`] on its other end.

use std::any::{Any, TypeId};
use std::fmt;
use std::marker::PhantomData;
use std::net::IpAddr;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use ref_cast::RefCast;
use tokio::time::Instant;

use crate::ambient::{AmbientValue, Pending, ReadsWithheld, carries_ambient};
use crate::edge::Edge;
use crate::error::MissingAmbientError;
use crate::handler::{Handler, Reflector};
use crate::operation_log::Unit;
use crate::outcome::Failure;
use crate::served_address::ServedAddress;

/// Everything a layer knows about the unit it runs around: which unit, on which
/// edge, dispatched to which [`Handler`], for which [`Peer`], by when, and the
/// edge's own view of it.
///
/// The edge builds it on its stack for each unit; it is never boxed nor
/// stored. It is `Send` and not `Sync`: what reads the view mutably takes it
/// by `&mut`.
///
/// A layer written for one edge names its view, `UnitContext<'_, HttpView>`,
/// and reads it through [`view`](UnitContext::view); one running on every edge
/// names none.
#[derive(RefCast)]
#[repr(transparent)]
pub struct UnitContext<'a, V: ?Sized = EveryEdge> {
    unit: Dispatched<'a>,
    seen_as: PhantomData<fn(&V)>,
}

/// The unit as its edge dispatched it, whichever view a layer reads it
/// through: reached by no other crate, whose `UnitContext` is the edge's to
/// build.
pub struct Dispatched<'a> {
    handler: &'a Handler,
    view: &'a mut (dyn UnitView + 'static),
    peer: Option<Peer>,
    deadline: Option<Instant>,
    /// What the running stage attached, made ambient once it has passed.
    pending: Pending,
    /// The failure the rest of the unit came to, recorded by `Next::run` for
    /// the interceptor that called it.
    failed_inner: Option<Failure>,
}

impl<V: ?Sized> UnitContext<'_, V> {
    /// The edge's view of the unit.
    pub fn view(&self) -> &V
    where
        Self: NamesAView<View = V>,
    {
        self.named_view()
    }

    /// The edge's view of the unit, mutably: to rewrite the answer, or give one
    /// instead of the rest of the unit.
    pub fn view_mut(&mut self) -> &mut V
    where
        Self: NamesAView<View = V>,
    {
        self.named_view_mut()
    }
}

/// A context naming its edge's view. Asked by the two methods, never by their
/// `impl`, so a context naming none is told what to write.
#[diagnostic::on_unimplemented(
    message = "this layer names no edge's view, so its context has none to read",
    label = "this context names no edge's view",
    note = "name the view in the `impl` and in the context: `impl Interceptor<HttpView> for …`, \
            or `impl ExceptionFilter<HttpView> for …`, handed `cx: &mut UnitContext<'_, \
            HttpView>`",
    note = "a guard, or a layer running on several edges, reads `cx.switch_to::<HttpView>()`, \
            `None` on another edge"
)]
pub trait NamesAView {
    /// The view it names.
    type View: ?Sized;

    #[doc(hidden)]
    fn named_view(&self) -> &Self::View;

    #[doc(hidden)]
    fn named_view_mut(&mut self) -> &mut Self::View;
}

#[diagnostic::do_not_recommend]
impl<V: UnitView> NamesAView for UnitContext<'_, V> {
    type View = V;

    fn named_view(&self) -> &V {
        match self.switch_to::<V>() {
            Some(view) => view,
            None => unreachable!("a context names the view of the unit it was made of"),
        }
    }

    fn named_view_mut(&mut self) -> &mut V {
        match self.switch_to_mut::<V>() {
            Some(view) => view,
            None => unreachable!("a context names the view of the unit it was made of"),
        }
    }
}

/// A layer written for one edge reads what every layer does.
impl<'a, V: UnitView> Deref for UnitContext<'a, V> {
    type Target = UnitContext<'a>;

    fn deref(&self) -> &Self::Target {
        UnitContext::ref_cast(&self.unit)
    }
}

impl<V: UnitView> DerefMut for UnitContext<'_, V> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        UnitContext::ref_cast_mut(&mut self.unit)
    }
}

impl<'a> UnitContext<'a> {
    /// This context naming the edge's view, when that view is a `V`.
    pub(crate) fn naming<V: UnitView>(&mut self) -> Option<&mut UnitContext<'a, V>> {
        self.switch_to::<V>()?;
        Some(UnitContext::ref_cast_mut(&mut self.unit))
    }

    /// The unit of work running.
    pub fn unit(&self) -> Unit {
        self.unit.handler.unit()
    }

    /// The framework edge dispatching the unit; `None` off the framework
    /// edges.
    pub fn edge(&self) -> Option<Edge> {
        self.unit().edge()
    }

    /// The dispatch site the unit runs: its method and its host.
    pub fn handler(&self) -> &'a Handler {
        self.unit.handler
    }

    /// Reads what the site declared.
    pub fn reflector(&self) -> Reflector<'a> {
        self.unit.handler.reflector()
    }

    /// Where the unit is served, as its edge's view states it.
    pub fn served_address(&self) -> Option<ServedAddress<'_>> {
        self.unit.view.served_address()
    }

    /// Who is on the other end, as far as the edge can tell.
    pub fn peer(&self) -> Option<Peer> {
        self.unit.peer
    }

    /// When the unit must end by, when its edge bounds it.
    pub fn deadline(&self) -> Option<Instant> {
        self.unit.deadline
    }

    /// The edge's view of the unit, when it is a `V`; `None` for another
    /// edge's view. A layer running on one edge alone names its view instead,
    /// and reads it with [`view`](UnitContext::view).
    ///
    /// ```
    /// use nest_rs_core::{UnitContext, UnitView};
    ///
    /// struct SocketView {
    ///     event: &'static str,
    /// }
    /// impl UnitView for SocketView {}
    ///
    /// struct JobView;
    /// impl UnitView for JobView {}
    ///
    /// fn event(cx: &UnitContext<'_>) -> Option<&'static str> {
    ///     cx.switch_to::<SocketView>().map(|view| view.event)
    /// }
    /// # use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler, declare_unit, new_unit_context};
    /// # use nest_rs_core::{Handler, Posture, operation_log::Kind};
    /// # struct ChatGateway;
    /// # static SEND: Handler = declare_handler::<ChatGateway>(HandlerDeclaration {
    /// #     unit: declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message"),
    /// #     host_name: "ChatGateway",
    /// #     method: "send",
    /// #     address: "send",
    /// #     posture: Posture::Gated,
    /// #     meta: MetaLevels::default,
    /// # });
    /// # let mut view = SocketView { event: "send" };
    /// # let cx = new_unit_context(&SEND, &mut view, None, None);
    ///
    /// assert_eq!(event(&cx), Some("send"));
    /// assert!(cx.switch_to::<JobView>().is_none());
    /// ```
    pub fn switch_to<V: UnitView>(&self) -> Option<&V> {
        let view: &dyn Any = &*self.unit.view;
        view.downcast_ref()
    }

    /// The edge's view of the unit, mutably, when it is a `V`.
    pub fn switch_to_mut<V: UnitView>(&mut self) -> Option<&mut V> {
        let view: &mut dyn Any = &mut *self.unit.view;
        view.downcast_mut()
    }

    /// Make `value` ambient for the rest of this unit and every continuation
    /// its type lets it cross: recorded now, installed once the running stage
    /// has passed, so a denied unit installs nothing.
    pub fn attach<T: AmbientValue>(&mut self, value: T) {
        self.unit.pending.attach(Arc::new(value));
    }

    /// [`attach`](Self::attach) of a value several units share: each captures the very same
    /// one, so what one of them judged reads as judged by all.
    #[doc(hidden)]
    pub fn __attach_shared<T: AmbientValue>(&mut self, value: Arc<T>) {
        self.unit.pending.attach(value);
    }

    /// The `T` this unit carries: attached earlier in this stage, else
    /// ambient.
    pub fn ambient<T: AmbientValue>(&self) -> Option<Arc<T>> {
        self.unit
            .pending
            .get::<T>()
            .or_else(crate::ambient::ambient::<T>)
    }

    /// The `T` this unit carries, for a layer that cannot run without it — a
    /// guard whose precondition is an earlier guard's work. Absent, the unit
    /// fails, never passes: a guard's `?` answers the error as a `500` denial
    /// that its edge files once at `error`, naming the guard and the value —
    /// unless `T` is the principal the guard declares expecting, whose absence
    /// the boot proved a caller admitted without one: a `401`, on every edge.
    ///
    /// A value whose absence the layer decides itself is read with
    /// [`ambient`](Self::ambient).
    pub fn require<T: AmbientValue>(&self) -> Result<Arc<T>, MissingAmbientError> {
        self.ambient::<T>().ok_or_else(MissingAmbientError::of::<T>)
    }

    /// Record what the rest of the unit came to, for the interceptor whose
    /// `next` ran it.
    pub(crate) fn set_failed_inner(&mut self, failed: Option<&Failure>) {
        self.unit.failed_inner = failed.map(Failure::shared);
    }

    /// The failure recorded since the last [`set_failed_inner`](Self::set_failed_inner).
    pub(crate) fn take_failed_inner(&mut self) -> Option<Failure> {
        self.unit.failed_inner.take()
    }
}

impl<V: ?Sized> fmt::Debug for UnitContext<'_, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnitContext")
            .field("handler", self.unit.handler)
            .field("peer", &self.unit.peer)
            .field("deadline", &self.unit.deadline)
            .field("pending", &self.unit.pending)
            .finish_non_exhaustive()
    }
}

/// An edge's typed view of the unit it dispatches, reached through
/// [`UnitContext::switch_to`]; each edge crate implements it on its own view.
pub trait UnitView: Any + Send {
    /// Where the unit is served, in the fields the edge's `mounted` line names
    /// it by; `None`, the default, has a guard's denial say the handler's
    /// [`address`](Handler::address) instead.
    fn served_address(&self) -> Option<ServedAddress<'_>> {
        None
    }
}

/// The units of every edge: what a layer naming no view runs on, and what
/// [`UnitContext<'_>`](UnitContext) reads a unit as.
pub struct EveryEdge {
    /// Unsized, so the compiler holds it apart from every edge's view and a
    /// layer naming none is one of each.
    _units: [()],
}

/// The view of the units one framework edge dispatches: what a layer written for
/// that edge alone names.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an edge's view",
    label = "expected an edge's view, such as `HttpView`"
)]
pub trait EdgeView: UnitView {
    /// The edge whose units it is the view of.
    const EDGE: Edge;
}

/// Who is on the other end of a unit, as far as its edge can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Peer {
    /// The client's address, as the edge resolved it through its trusted
    /// proxies, never a proxy's own; personal data, which a guard's denial says
    /// as `client_ip`.
    pub address: Option<IpAddr>,
    /// The trusted proxy the unit came through, where it named no client:
    /// `address` is then `None`, so a guard admitting an address never admits a
    /// caller for its proxy's.
    pub proxy: Option<IpAddr>,
    /// The connection the unit arrived on, on an edge that holds one (a
    /// socket's id): the number its registry gives this connection and no other,
    /// never handed out again once the connection closed, so a key that leaves
    /// the process or spans registries joins it with both.
    pub connection: Option<u64>,
}

impl Peer {
    /// A peer an edge resolved.
    pub const fn new(address: Option<IpAddr>, connection: Option<u64>) -> Self {
        Self {
            address,
            proxy: None,
            connection,
        }
    }

    /// The client a trusted `proxy` forwarded for and named no address of.
    pub const fn behind(proxy: IpAddr) -> Self {
        Self {
            address: None,
            proxy: Some(proxy),
            connection: None,
        }
    }
}

/// The context of one unit, built by the edge dispatching it.
pub fn new_unit_context<'a>(
    handler: &'a Handler,
    view: &'a mut (dyn UnitView + 'static),
    peer: Option<Peer>,
    deadline: Option<Instant>,
) -> UnitContext<'a> {
    UnitContext {
        unit: Dispatched {
            handler,
            view,
            peer,
            deadline,
            pending: Pending::default(),
            failed_inner: None,
        },
        seen_as: PhantomData,
    }
}

/// What the running stage attached, taken for its install once the stage has
/// passed.
pub fn take_pending(cx: &mut UnitContext<'_>) -> Pending {
    std::mem::take(&mut cx.unit.pending)
}

/// What the running stage attached so far, left for its install: what an
/// edge's stage records for work its unit runs off its task.
pub fn pending_of<'c>(cx: &'c UnitContext<'_>) -> &'c Pending {
    &cx.unit.pending
}

/// Whether the unit `cx` describes carries a value of the type `type_id` names,
/// attached by its running stage or ambient: what an edge reads of a type a
/// declaration named, with no `T` in hand.
pub fn carries(cx: &UnitContext<'_>, type_id: TypeId) -> bool {
    cx.unit.pending.holds_type(type_id) || crate::ambient::carries(type_id)
}

/// Withhold from the reads of the unit `cx` describes what its guards attached
/// and its request carried: its posture names nothing. With nothing attached
/// and nothing carried it reads none anyway, and nothing is marked.
pub fn withhold_from_reads(cx: &mut UnitContext<'_>) {
    if !cx.unit.pending.is_empty() || carries_ambient() {
        cx.attach(ReadsWithheld);
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;
    use crate::edge::Edge;
    use crate::handler::{HandlerDeclaration, MetaLevels, Posture, declare_handler};
    use crate::operation_log::{Kind, Unit};

    const MESSAGE: Unit = crate::operation_log::__private::declare_unit(
        "nest-rs-ws",
        "nest_rs::ws",
        Kind::Server,
        "ws.message",
    );

    struct ChatGateway;

    static SEND: Handler = declare_handler::<ChatGateway>(HandlerDeclaration {
        unit: MESSAGE,
        host_name: "ChatGateway",
        method: "send",
        address: "send",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    struct SocketView {
        event: &'static str,
    }

    impl UnitView for SocketView {}

    struct JobView;

    impl UnitView for JobView {}

    #[test]
    fn a_context_answers_its_unit_edge_handler_peer_and_deadline() {
        let mut view = SocketView { event: "send" };
        let peer = Peer::new(Some(IpAddr::V4(Ipv4Addr::LOCALHOST)), Some(7));
        let deadline = tokio::time::Instant::now();
        let cx = new_unit_context(&SEND, &mut view, Some(peer), Some(deadline));

        assert_eq!(cx.unit(), MESSAGE);
        assert_eq!(cx.edge(), Some(Edge::Ws));
        assert!(std::ptr::eq(cx.handler(), &SEND));
        assert_eq!(cx.reflector().posture(), Posture::Gated);
        assert_eq!(cx.peer(), Some(peer));
        assert_eq!(cx.deadline(), Some(deadline));
        assert_eq!(
            cx.peer().and_then(|peer| peer.address),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(cx.peer().and_then(|peer| peer.connection), Some(7));
    }

    #[test]
    fn switching_reaches_the_units_own_view_and_no_other() {
        let mut view = SocketView { event: "send" };
        let mut cx = new_unit_context(&SEND, &mut view, None, None);

        assert_eq!(
            cx.switch_to::<SocketView>().map(|view| view.event),
            Some("send")
        );
        assert!(cx.switch_to::<JobView>().is_none());

        if let Some(view) = cx.switch_to_mut::<SocketView>() {
            view.event = "edited";
        }
        assert!(cx.switch_to_mut::<JobView>().is_none());
        assert_eq!(
            cx.switch_to::<SocketView>().map(|view| view.event),
            Some("edited")
        );
        assert_eq!((cx.peer(), cx.deadline()), (None, None));
    }

    #[test]
    fn a_context_naming_its_units_view_reads_it_and_what_every_layer_does() {
        let mut view = SocketView { event: "send" };
        let mut cx = new_unit_context(&SEND, &mut view, None, None);
        assert!(cx.naming::<JobView>().is_none(), "another edge's view");

        let named = cx.naming::<SocketView>().expect("the unit's own view");
        assert_eq!(named.view().event, "send");
        named.view_mut().event = "edited";
        named.attach(Author("dave"));
        assert_eq!(named.unit(), MESSAGE);
        assert_eq!(
            cx.ambient::<Author>().as_deref(),
            Some(&Author("dave")),
            "one unit, whichever view reads it",
        );
        assert_eq!(view.event, "edited");
    }

    #[derive(Debug, PartialEq)]
    struct Author(&'static str);

    impl crate::AmbientValue for Author {}

    #[tokio::test]
    async fn an_attachment_is_read_at_once_and_ambient_only_once_installed() {
        let mut view = SocketView { event: "send" };
        let mut cx = new_unit_context(&SEND, &mut view, None, None);
        assert!(cx.ambient::<Author>().is_none());

        cx.attach(Author("alice"));
        assert_eq!(
            cx.ambient::<Author>().as_deref(),
            Some(&Author("alice")),
            "the stage reads what it attached",
        );
        assert!(crate::ambient::<Author>().is_none(), "not ambient yet");

        let pending = take_pending(&mut cx);
        let installed =
            crate::ambient::install_pending(pending, async { crate::ambient::<Author>() }).await;
        assert_eq!(installed.as_deref(), Some(&Author("alice")));
        assert!(cx.ambient::<Author>().is_none(), "taken, so installed once");
    }

    #[test]
    fn a_required_value_no_layer_attached_names_its_type() {
        let mut view = SocketView { event: "send" };
        let mut cx = new_unit_context(&SEND, &mut view, None, None);

        let missing = cx
            .require::<Author>()
            .expect_err("nothing attached an author");
        assert_eq!(missing.value, std::any::type_name::<Author>());
        assert!(
            missing
                .to_string()
                .starts_with("no `Author` is ambient on this unit"),
            "{missing}",
        );

        cx.attach(Author("carol"));
        assert_eq!(
            cx.require::<Author>().ok().as_deref(),
            Some(&Author("carol"))
        );
    }

    #[tokio::test]
    async fn the_context_reads_what_the_unit_already_carries() {
        let mut view = SocketView { event: "send" };
        let seen = crate::with_ambient(Arc::new(Author("bob")), async {
            new_unit_context(&SEND, &mut view, None, None).ambient::<Author>()
        })
        .await;
        assert_eq!(seen.as_deref(), Some(&Author("bob")));
    }

    #[test]
    fn a_context_held_across_an_await_keeps_the_future_send() {
        fn send<T: Send>(_: &T) {}

        let mut view = SocketView { event: "send" };
        let mut cx = new_unit_context(&SEND, &mut view, None, None);
        send(&cx);

        let held = async {
            let cx: &mut UnitContext<'_> = &mut cx;
            tokio::task::yield_now().await;
            cx.switch_to_mut::<SocketView>().map(|view| view.event)
        };
        send(&held);
    }
}
