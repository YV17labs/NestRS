//! Connection registry and the two handles that read it: [`WsServer`], an
//! injectable singleton per namespace marker tracking every live connection, and
//! [`WsClient`], handed to a handler.

use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nest_rs_core::injectable;
use nest_rs_http::__private::normalize_mount_path;
use nest_rs_http::__private::websocket::Utf8Bytes;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::mpsc::Sender;

use crate::envelope::WsEnvelope;
use crate::error::GatewayPostureError;

/// Identifies one live connection of an app, given when it connects by the registry
/// its socket sits in: no number is given twice within a process run, by one registry
/// or by two, so one kept from a registry's connection names none of another's.
pub type ConnId = u64;

/// Bounded per-connection outbox capacity: a slow consumer sheds further pushes
/// rather than growing memory without bound.
pub(crate) const OUTBOX_CAPACITY: usize = 256;

/// Default namespace marker for [`WsServer`]: the registry of every gateway naming no
/// `namespace`, or naming this one, which sets no gateway apart. A push reaches every
/// socket of the registry it goes through, so the boot refuses one holding both a gateway
/// open to visitors and one whose upgrade runs a guard identifying a caller. Give the
/// open one a registry of its own: `#[gateway(path = "/feed", namespace = FeedNs)]`,
/// `FeedNs` a unit struct every gateway open to the same visitors may name, and
/// `Arc<WsServer<FeedNs>>` where a provider pushes to its sockets. A number kept from one
/// of them answers in that marker's registry alone.
pub struct Global;

/// An encoded outbound frame, shared so a broadcast hands the same bytes to
/// every recipient and on to the wire.
pub(crate) type Frame = Utf8Bytes;

struct Conn {
    outbox: Sender<Frame>,
    rooms: HashSet<String>,
}

/// A gateway whose sockets a registry holds, and the guard its upgrade identifies a
/// caller by: `None` for one open to visitors.
struct WiredGateway {
    host: &'static str,
    path: String,
    guard: Option<String>,
}

/// Connection registry shared across every connection of a gateway, provided
/// by [`WsModule`]; any service can `#[inject] Arc<WsServer>` to push to clients.
///
/// [`WsModule`]: crate::WsModule
#[injectable]
pub struct WsServer<N: 'static = Global> {
    conns: Mutex<HashMap<ConnId, Conn>>,
    next: AtomicU64,
    /// How many registries the binary links: each numbers in steps of it, from a start
    /// of its own.
    step: ConnId,
    /// Every gateway wired onto this registry, which each later one is held against.
    gateways: Mutex<Vec<WiredGateway>>,
    // `fn() -> N` keeps `WsServer<N>: Send + Sync` without bounding `N`.
    _ns: PhantomData<fn() -> N>,
}

// Manual `Default` so `N: Default` is not required.
impl<N: 'static> Default for WsServer<N> {
    fn default() -> Self {
        let (start, step) = crate::namespace::numbering(TypeId::of::<Self>());
        Self::numbered(start, step)
    }
}

impl<N: 'static> WsServer<N> {
    fn numbered(start: ConnId, step: ConnId) -> Self {
        Self {
            conns: Mutex::new(HashMap::new()),
            next: AtomicU64::new(start),
            step,
            gateways: Mutex::default(),
            _ns: PhantomData,
        }
    }

    /// Take the gateway `host` at `path` onto this registry, `guard` the one its upgrade
    /// identifies a caller by, `None` where it is open to visitors. A push reaches
    /// every socket held here, so an open gateway and a guarded one never share it.
    pub(crate) fn wire(
        &self,
        host: &'static str,
        path: &str,
        guard: Option<String>,
    ) -> Result<(), GatewayPostureError> {
        let wired = WiredGateway {
            host,
            path: normalize_mount_path(path),
            guard,
        };
        let mut gateways = self.gateways.lock();
        for held in gateways.iter() {
            // Two gateways at one address are the transport's to refuse: no `namespace` parts them.
            if held.path == wired.path {
                continue;
            }
            let (open, guarded, guard) = match (&held.guard, &wired.guard) {
                (None, Some(guard)) => (held, &wired, guard),
                (Some(guard), None) => (&wired, held, guard),
                (None, None) | (Some(_), Some(_)) => continue,
            };
            return Err(GatewayPostureError::SharedRegistry {
                open: open.host,
                open_path: open.path.clone(),
                guarded: guarded.host,
                guarded_path: guarded.path.clone(),
                guard: guard.clone(),
            });
        }
        gateways.push(wired);
        Ok(())
    }

    pub(crate) fn connect(&self, outbox: Sender<Frame>) -> ConnId {
        let id = self.next.fetch_add(self.step, Ordering::Relaxed);
        self.conns.lock().insert(
            id,
            Conn {
                outbox,
                rooms: HashSet::new(),
            },
        );
        id
    }

    pub(crate) fn disconnect(&self, id: ConnId) {
        self.conns.lock().remove(&id);
    }

    /// Snapshot the outboxes of the connections matching `select`, releasing
    /// the registry lock before anything is pushed — see [`fan_out`].
    fn recipients(&self, select: impl Fn(&Conn) -> bool) -> Vec<Sender<Frame>> {
        let conns = self.conns.lock();
        let mut out = Vec::with_capacity(conns.len());
        out.extend(
            conns
                .values()
                .filter(|conn| select(conn))
                .map(|conn| conn.outbox.clone()),
        );
        out
    }

    /// Send `data` under `event` to every live connection. Returns the number
    /// of outboxes that accepted the frame.
    pub fn broadcast<T: Serialize>(
        &self,
        event: &str,
        data: &T,
    ) -> Result<usize, serde_json::Error> {
        Ok(self.broadcast_value(event, for_others(event, data)?))
    }

    /// Send `data` under `event` to connections in `room`.
    pub fn emit_to<T: Serialize>(
        &self,
        room: &str,
        event: &str,
        data: &T,
    ) -> Result<usize, serde_json::Error> {
        Ok(self.emit_to_value(room, event, for_others(event, data)?))
    }

    /// Send `data` under `event` to a single connection. `Ok(false)` if the
    /// connection is gone, sits in another registry, or took no frame.
    pub fn emit<T: Serialize>(
        &self,
        id: ConnId,
        event: &str,
        data: &T,
    ) -> Result<bool, serde_json::Error> {
        Ok(self.emit_value(id, event, for_others(event, data)?))
    }

    /// Number of live connections currently registered — for health/metrics.
    pub fn connection_count(&self) -> usize {
        self.conns.lock().len()
    }
}

/// Object-safe face of a [`WsServer`] — the push/room surface a [`WsClient`]
/// needs without naming the namespace. Payloads cross it pre-encoded as
/// [`serde_json::Value`] so the trait stays object-safe. A value crosses it as
/// built: a wire row encoded by hand was judged for whoever encoded it, and is
/// checked for no recipient.
pub trait Registry: Send + Sync + 'static {
    /// Add a connection to a room (idempotent; no-op if the id is gone or
    /// another registry's).
    fn join(&self, id: ConnId, room: &str);
    /// Remove a connection from a room (no-op if the id is gone or another
    /// registry's, or the room was not joined).
    fn leave(&self, id: ConnId, room: &str);
    /// Send a pre-encoded frame to every connection; returns the count reached.
    fn broadcast_value(&self, event: &str, data: serde_json::Value) -> usize;
    /// Send a pre-encoded frame to every connection in `room`; returns the count
    /// reached.
    fn emit_to_value(&self, room: &str, event: &str, data: serde_json::Value) -> usize;
    /// Send a pre-encoded frame to one connection; `false` if it is gone or
    /// another registry's.
    fn emit_value(&self, id: ConnId, event: &str, data: serde_json::Value) -> bool;
}

impl<N: 'static> Registry for WsServer<N> {
    fn join(&self, id: ConnId, room: &str) {
        if let Some(conn) = self.conns.lock().get_mut(&id) {
            conn.rooms.insert(room.to_owned());
        }
    }

    fn leave(&self, id: ConnId, room: &str) {
        if let Some(conn) = self.conns.lock().get_mut(&id) {
            conn.rooms.remove(room);
        }
    }

    fn broadcast_value(&self, event: &str, data: serde_json::Value) -> usize {
        let Ok(frame) = WsEnvelope::encode(event, &data) else {
            return 0;
        };
        let (sent, shed) = fan_out(self.recipients(|_| true), frame.into());
        warn_if_shed(event, "broadcast", sent, shed);
        sent
    }

    fn emit_to_value(&self, room: &str, event: &str, data: serde_json::Value) -> usize {
        let Ok(frame) = WsEnvelope::encode(event, &data) else {
            return 0;
        };
        let recipients = self.recipients(|conn| conn.rooms.contains(room));
        let (sent, shed) = fan_out(recipients, frame.into());
        warn_if_shed(event, "room", sent, shed);
        sent
    }

    fn emit_value(&self, id: ConnId, event: &str, data: serde_json::Value) -> bool {
        let Ok(frame) = WsEnvelope::encode(event, &data) else {
            return false;
        };
        let conns = self.conns.lock();
        let sent = conns
            .get(&id)
            .is_some_and(|conn| conn.outbox.try_send(frame.into()).is_ok());
        // A registered connection that couldn't take the frame has a full outbox.
        if conns.contains_key(&id) && !sent {
            warn_if_shed(event, "direct", 0, 1);
        }
        sent
    }
}

/// Push one frame to each recipient, returning `(sent, shed)`. Takes a snapshot
/// so the registry lock is never held across the push loop.
fn fan_out(recipients: Vec<Sender<Frame>>, frame: Frame) -> (usize, usize) {
    let (mut sent, mut shed) = (0usize, 0usize);
    for outbox in recipients {
        if outbox.try_send(frame.clone()).is_ok() {
            sent += 1;
        } else {
            shed += 1;
        }
    }
    (sent, shed)
}

/// Surface shed frames at `warn`, one aggregated event per send call. A shed
/// frame is dropped, not retried.
fn warn_if_shed(event: &str, kind: &'static str, sent: usize, shed: usize) {
    if shed > 0 {
        tracing::warn!(
            target: crate::TARGET,
            event,
            kind,
            sent,
            shed,
            "server→client frames shed: recipient outbox full (slow/dead client)",
        );
    }
}

/// Per-connection handle a `#[subscribe_message]` handler receives by
/// declaring a `&WsClient` parameter. Holds its gateway's registry as a
/// type-erased [`Registry`], free of the namespace parameter. A clone kept past
/// its unit still reaches its connection; [`emit`](Self::emit) says whom it writes for.
#[derive(Clone)]
pub struct WsClient {
    id: ConnId,
    registry: Arc<dyn Registry>,
    /// Built by [`for_test`](Self::for_test): no connection sits in its registry, so what it
    /// is sent reaches no one.
    throwaway: bool,
}

impl WsClient {
    /// Build a client handle over a connection id and its gateway's registry.
    pub fn new(id: ConnId, registry: Arc<dyn Registry>) -> Self {
        Self {
            id,
            registry,
            throwaway: false,
        }
    }

    /// Throwaway client for unit-testing `Gateway::dispatch` or a hook, over a fresh
    /// [`WsServer`] no connection sits in: what it sends reaches no one (`0` / `false`). Off
    /// every socket it stands for the running connection, so [`emit`](Self::emit) writes for
    /// the caller, as that connection's own unit would.
    pub fn for_test() -> Self {
        Self {
            id: 0,
            registry: Arc::new(WsServer::<Global>::default()),
            throwaway: true,
        }
    }

    /// Whether `other` reaches the connection this handle does.
    pub(crate) fn same_connection(&self, other: &Self) -> bool {
        self.id == other.id && Arc::ptr_eq(&self.registry, &other.registry)
    }

    /// Whether [`for_test`](Self::for_test) built this client, which reaches no one.
    pub(crate) fn is_throwaway(&self) -> bool {
        self.throwaway
    }

    /// This connection's stable id, for addressing it later via the registry.
    pub fn id(&self) -> ConnId {
        self.id
    }

    /// The type-erased [`Registry`] backing this client — for broadcasts or
    /// room fan-out beyond this single connection.
    pub fn registry(&self) -> &Arc<dyn Registry> {
        &self.registry
    }

    /// Add this connection to `room`, so a later `emit_to`/`to` reaches it.
    pub fn join(&self, room: impl AsRef<str>) {
        self.registry.join(self.id, room.as_ref());
    }

    /// Remove this connection from `room`.
    pub fn leave(&self, room: &str) {
        self.registry.leave(self.id, room);
    }

    /// Send `data` under `event` to this connection only.
    ///
    /// Written for the caller in this connection's own units: a message, a hook,
    /// what either carried on. Anywhere else, another connection's unit and a handler
    /// [`Gateway::dispatch`](crate::Gateway::dispatch) runs off this socket included, it is
    /// written as [`WsServer::emit`] writes, so a row judged for a caller refuses; off every
    /// socket, [`for_test`](Self::for_test)'s client alone is written for the caller. A row
    /// that refuses is an `Err`, sends no frame and files one line naming the event.
    pub fn emit<T: Serialize>(&self, event: &str, data: &T) -> Result<bool, serde_json::Error> {
        let written = if crate::gateway::runs_on(self) {
            written_for(event, || serde_json::to_value(data))?
        } else {
            for_others(event, data)?
        };
        Ok(self.registry.emit_value(self.id, event, written))
    }

    /// Send `data` under `event` to a room.
    pub fn to<T: Serialize>(
        &self,
        room: &str,
        event: &str,
        data: &T,
    ) -> Result<usize, serde_json::Error> {
        Ok(self
            .registry
            .emit_to_value(room, event, for_others(event, data)?))
    }

    /// Send `data` under `event` to every connection (including this one).
    pub fn broadcast<T: Serialize>(
        &self,
        event: &str,
        data: &T,
    ) -> Result<usize, serde_json::Error> {
        Ok(self
            .registry
            .broadcast_value(event, for_others(event, data)?))
    }
}

/// What `write` serialized for a push of `event`: a wire row that refuses is
/// claimed here and files its line naming the event, never at once with no unit
/// named.
fn written_for<T>(
    event: &str,
    write: impl FnOnce() -> Result<T, serde_json::Error>,
) -> Result<T, serde_json::Error> {
    let (written, refused) = nest_rs_core::__private::answering(write);
    if let Some(refused) = refused {
        refused.file_at(None, nest_rs_core::ServedAddress::event(event));
    }
    written
}

/// `data` as a push of `event` to other connections writes it: a wire row judged
/// for the caller pushing it refuses, since no recipient's ability judged it,
/// and files its line through [`written_for`].
fn for_others<T: Serialize>(event: &str, data: &T) -> Result<serde_json::Value, serde_json::Error> {
    written_for(event, || {
        nest_rs_core::__private::for_others(|| serde_json::to_value(data))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::Receiver;

    /// Test outbox: matches the production bounded channel.
    fn unbounded_channel() -> (Sender<Frame>, Receiver<Frame>) {
        tokio::sync::mpsc::channel(OUTBOX_CAPACITY)
    }

    fn recv_all(rx: &mut Receiver<Frame>) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(frame) = rx.try_recv() {
            out.push(frame.to_string());
        }
        out
    }

    #[test]
    fn broadcast_reaches_every_connection() {
        let server = WsServer::<Global>::default();
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        server.connect(tx_a);
        server.connect(tx_b);

        let sent = server.broadcast("ping", &"hi").expect("serializes");

        assert_eq!(sent, 2);
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert_eq!(recv_all(&mut rx_b).len(), 1);
    }

    #[test]
    fn emit_to_scopes_by_room_and_disconnect_clears_membership() {
        let server = WsServer::<Global>::default();
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let b = server.connect(tx_b);
        server.join(a, "lobby");

        assert_eq!(server.emit_to("lobby", "msg", &1).expect("ok"), 1);
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert_eq!(recv_all(&mut rx_b).len(), 0);

        server.disconnect(b);
        assert_eq!(server.connection_count(), 1);
    }

    struct OtherNs;

    #[test]
    fn distinct_namespaces_are_independent_registries() {
        let global = WsServer::<Global>::default();
        let other = WsServer::<OtherNs>::default();
        let (tx, mut rx) = unbounded_channel();
        global.connect(tx);

        assert_eq!(
            Registry::broadcast_value(&other, "ping", serde_json::json!(1)),
            0
        );
        assert_eq!(recv_all(&mut rx).len(), 0);
        assert_eq!(global.broadcast("ping", &1).expect("ok"), 1);
    }

    #[test]
    fn a_registry_takes_gateways_of_one_posture_and_refuses_the_other_whichever_comes_first() {
        let guard = || Some("AuthnGuard".to_owned());

        let guarded = WsServer::<Global>::default();
        guarded
            .wire("ChatGateway", "/ws", guard())
            .expect("the first is taken");
        guarded
            .wire(
                "PartnersGateway",
                "/partners",
                Some("ApiKeyGuard".to_owned()),
            )
            .expect("one posture, whatever the guard");
        let open_after = guarded
            .wire("FeedGateway", "/feed", None)
            .expect_err("two postures");

        let open = WsServer::<Global>::default();
        open.wire("FeedGateway", "/feed", None)
            .expect("the first is taken");
        open.wire("TickerGateway", "/ticker", None)
            .expect("one posture");
        let guarded_after = open
            .wire("ChatGateway", "/ws", guard())
            .expect_err("two postures");

        let refused = open_after.to_string();
        assert_eq!(refused, guarded_after.to_string());
        assert!(
            refused.starts_with(
                "the gateways `FeedGateway` at /feed and `ChatGateway` at /ws share one \
                 connection registry, and only `ChatGateway` runs a guard identifying a caller \
                 at its upgrade, `AuthnGuard`"
            ),
            "{refused}",
        );
        assert!(
            refused.contains("give `FeedGateway` another registry, `namespace = TheMarker`"),
            "{refused}",
        );
    }

    #[test]
    fn two_gateways_at_one_address_are_left_to_the_transport() {
        let guard = || Some("AuthnGuard".to_owned());
        for path in ["/ws", "/ws/"] {
            for (first, second) in [(guard(), None), (None, guard())] {
                let server = WsServer::<Global>::default();
                server
                    .wire("ChatGateway", "/ws", first)
                    .expect("the first is taken");
                server
                    .wire("FeedGateway", path, second)
                    .expect("the transport's to refuse");
            }
        }
    }

    /// Sharing an address with the first hides no gateway from the others.
    #[test]
    fn two_postures_at_two_addresses_are_refused_whatever_order_wires_them() {
        let gateways = [
            ("MembersGateway", "/members", Some("MembersOnly")),
            ("VisitorsGateway", "/members", None),
            ("StaffGateway", "/staff", Some("StaffOnly")),
        ];
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let server = WsServer::<Global>::default();
            let refused = order
                .into_iter()
                .map(|at| gateways[at])
                .find_map(|(host, path, guard)| {
                    server.wire(host, path, guard.map(str::to_owned)).err()
                })
                .unwrap_or_else(|| panic!("{order:?} boots two postures at two addresses"))
                .to_string();
            assert!(
                refused.starts_with(
                    "the gateways `VisitorsGateway` at /members and `StaffGateway` at /staff"
                ),
                "{order:?}: {refused}",
            );
        }
    }

    #[test]
    fn emit_to_a_specific_connection_lands_on_that_inbox_only() {
        let server = WsServer::<Global>::default();
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let _b = server.connect(tx_b);

        assert!(server.emit(a, "hello", &"hi").expect("serializes"));
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert_eq!(recv_all(&mut rx_b).len(), 0);
    }

    #[test]
    fn emit_to_an_unknown_connection_returns_false() {
        let server = WsServer::<Global>::default();
        let id: ConnId = 99;
        assert!(!server.emit(id, "x", &"y").expect("serializes"));
    }

    #[test]
    fn emit_to_an_empty_room_sends_zero_frames() {
        let server = WsServer::<Global>::default();
        let (tx, mut rx) = unbounded_channel();
        let _ = server.connect(tx);
        assert_eq!(server.emit_to("ghost", "x", &"y").expect("serializes"), 0);
        assert!(recv_all(&mut rx).is_empty());
    }

    #[test]
    fn connection_count_tracks_connects_and_disconnects() {
        let server = WsServer::<Global>::default();
        assert_eq!(server.connection_count(), 0);

        let (tx_a, _rx_a) = unbounded_channel();
        let a = server.connect(tx_a);
        assert_eq!(server.connection_count(), 1);

        let (tx_b, _rx_b) = unbounded_channel();
        let _b = server.connect(tx_b);
        assert_eq!(server.connection_count(), 2);

        server.disconnect(a);
        assert_eq!(server.connection_count(), 1);
    }

    #[test]
    fn a_number_is_handed_out_once_whether_its_connection_closed_or_not() {
        let server = WsServer::<Global>::default();
        let open = || server.connect(unbounded_channel().0);

        let first = open();
        server.disconnect(first);
        let second = open();
        let third = open();
        server.disconnect(second);
        let fourth = open();

        let handed = [first, second, third, fourth];
        let distinct: HashSet<ConnId> = handed.into_iter().collect();
        assert_eq!(
            distinct.len(),
            handed.len(),
            "a registry hands a number out once: {handed:?}",
        );
    }

    #[test]
    fn two_registries_never_give_one_number() {
        let global = WsServer::<Global>::numbered(0, 2);
        let other = WsServer::<OtherNs>::numbered(1, 2);
        let given: Vec<ConnId> = (0..3)
            .flat_map(|_| {
                [
                    global.connect(unbounded_channel().0),
                    other.connect(unbounded_channel().0),
                ]
            })
            .collect();
        let distinct: HashSet<ConnId> = given.iter().copied().collect();
        assert_eq!(
            distinct.len(),
            given.len(),
            "a number is given once: {given:?}"
        );
    }

    #[test]
    fn ws_client_join_leave_routes_through_the_registry() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let _b = server.connect(tx_b);

        let registry: Arc<dyn Registry> = server.clone();
        let client = WsClient::new(a, registry);
        client.join("lobby");

        assert_eq!(server.emit_to("lobby", "msg", &1).expect("ok"), 1);
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert_eq!(recv_all(&mut rx_b).len(), 0);

        client.leave("lobby");
        assert_eq!(server.emit_to("lobby", "msg", &2).expect("ok"), 0);
    }

    /// The address each refusal [`Refusing`] meets is filed at.
    static RECORDED: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());

    fn recorded(
        _: &nest_rs_core::__private::RefusedAnswer,
        _: Option<&nest_rs_core::Handler>,
        served: nest_rs_core::ServedAddress<'_>,
    ) {
        RECORDED.lock().push(served.event.map(str::to_owned));
    }

    /// A wire row the caller's grants refuse, as one refuses while it is written.
    struct Refusing;

    impl Serialize for Refusing {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            nest_rs_core::__private::refuse_answer(nest_rs_core::__private::RefusedAnswer::new(
                nest_rs_core::__private::AnswerRefusal::Withheld,
                "widgets",
                "row_not_granted",
                recorded,
            ));
            Err(serde::ser::Error::custom("refused"))
        }
    }

    #[tokio::test]
    async fn an_emit_whose_row_refuses_files_its_line_naming_the_event() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx, mut rx) = unbounded_channel();
        let id = server.connect(tx);
        let client = WsClient::new(id, server);

        assert!(client.emit("tick", &Refusing).is_err());
        let in_its_own_unit = async { client.emit("tick", &Refusing) };
        let socket = crate::gateway::ServedSocket::for_test(&client);
        assert!(
            nest_rs_core::with_ambient(socket, in_its_own_unit)
                .await
                .is_err()
        );
        assert!(recv_all(&mut rx).is_empty(), "a refused row sends no frame");
        let tick = Some("tick".to_owned());
        assert_eq!(*RECORDED.lock(), [tick.clone(), tick]);
    }

    #[test]
    fn ws_client_emit_sends_to_its_own_connection_only() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let _b = server.connect(tx_b);

        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(a, registry);
        assert!(client.emit("ping", &"hi").expect("serializes"));
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert!(recv_all(&mut rx_b).is_empty());
    }

    #[test]
    fn ws_client_broadcast_reaches_every_connection_including_self() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let _b = server.connect(tx_b);

        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(a, registry);
        assert_eq!(client.broadcast("hi", &"all").expect("serializes"), 2);
        assert_eq!(recv_all(&mut rx_a).len(), 1);
        assert_eq!(recv_all(&mut rx_b).len(), 1);
    }

    #[test]
    fn ws_client_to_emits_into_the_named_room_only() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx_a, mut rx_a) = unbounded_channel();
        let (tx_b, mut rx_b) = unbounded_channel();
        let a = server.connect(tx_a);
        let b = server.connect(tx_b);
        server.join(b, "lobby");

        let registry: Arc<dyn Registry> = server.clone();
        let client = WsClient::new(a, registry);
        let count = client.to("lobby", "msg", &"hi").expect("serializes");

        assert_eq!(count, 1, "only the room member receives the frame");
        assert!(recv_all(&mut rx_a).is_empty());
        assert_eq!(recv_all(&mut rx_b).len(), 1);
    }

    #[test]
    fn ws_client_to_an_empty_room_returns_zero() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx, _rx) = unbounded_channel();
        let id = server.connect(tx);
        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(id, registry);
        assert_eq!(client.to("ghost", "msg", &"hi").expect("serializes"), 0);
    }

    #[test]
    fn ws_client_id_returns_the_allocated_connection_id() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx, _rx) = unbounded_channel();
        let assigned = server.connect(tx);
        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(assigned, registry);
        assert_eq!(client.id(), assigned);
    }

    #[test]
    fn ws_client_registry_accessor_returns_the_underlying_registry() {
        let server = Arc::new(WsServer::<Global>::default());
        let (tx, mut rx) = unbounded_channel();
        let id = server.connect(tx);
        let registry: Arc<dyn Registry> = server.clone();
        let client = WsClient::new(id, registry);

        let sent = client
            .registry()
            .broadcast_value("evt", serde_json::json!({"k": 1}));
        assert_eq!(sent, 1);
        assert_eq!(recv_all(&mut rx).len(), 1);
    }

    #[test]
    fn registry_dyn_dispatch_routes_join_and_leave_through_the_namespace() {
        let server: Arc<dyn Registry> = Arc::new(WsServer::<Global>::default());
        Registry::join(&*server, 999, "room");
        Registry::leave(&*server, 999, "room");
        assert_eq!(
            Registry::broadcast_value(&*server, "x", serde_json::json!(1)),
            0,
            "no connections ⇒ zero frames",
        );
        assert_eq!(
            Registry::emit_to_value(&*server, "room", "x", serde_json::json!(1)),
            0,
            "empty room ⇒ zero frames",
        );
        assert!(
            !Registry::emit_value(&*server, 999, "x", serde_json::json!(1)),
            "unknown connection ⇒ false",
        );
    }

    #[test]
    fn ws_server_with_a_custom_namespace_carries_its_own_connections() {
        // A non-`Default` marker covers the manual `Default` impl.
        struct MyNs;
        let server = WsServer::<MyNs>::default();
        let (tx, mut rx) = unbounded_channel();
        let id = server.connect(tx);
        assert_eq!(server.connection_count(), 1);

        assert!(server.emit(id, "ping", &"hi").expect("serializes"));
        assert_eq!(recv_all(&mut rx).len(), 1);

        server.disconnect(id);
        assert_eq!(server.connection_count(), 0);
    }

    #[test]
    fn what_a_tests_client_sends_reaches_no_one_and_files_no_line() {
        let logs = nest_rs_testing::LogCapture::install();
        let client = WsClient::for_test();
        client.join("lobby");

        let sent = "for no one";
        assert!(!client.emit("hello", &sent).expect("serializes"));
        assert_eq!(client.to("lobby", "hello", &sent).expect("serializes"), 0);
        assert_eq!(client.broadcast("hello", &sent).expect("serializes"), 0);
        assert!(logs.events().is_empty(), "{:#?}", logs.events());
    }

    #[test]
    fn a_full_outbox_reports_the_frames_it_dropped_rather_than_losing_them_silently() {
        let logs = nest_rs_testing::LogCapture::install();
        let server = WsServer::<Global>::default();
        let (tx, _rx) = tokio::sync::mpsc::channel::<Frame>(1);
        let id = server.connect(tx.clone());
        tx.try_send(Frame::from("occupied"))
            .expect("the first frame fits");

        assert!(
            !server
                .emit(id, "tick", &"payload")
                .expect("the payload serializes"),
            "a full outbox sheds the frame",
        );

        let event = logs.expect_one(
            "nest_rs::ws",
            "server→client frames shed: recipient outbox full (slow/dead client)",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("event").as_deref(), Some("tick"));
        assert_eq!(event.field("kind").as_deref(), Some("direct"));
        assert_eq!(event.field("shed").as_deref(), Some("1"));
    }
}
