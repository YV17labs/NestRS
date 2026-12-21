//! Connection registry and the two handles that read it: [`WsServer`], an
//! injectable singleton per gateway tracking every live connection, and
//! [`WsClient`], handed to a handler.

use std::any::TypeId;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nest_rs_http::__private::websocket::Utf8Bytes;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::mpsc::Sender;

use crate::envelope::WsEnvelope;

/// Identifies one live connection of a [`WsServer`]: issued on connect, never
/// handed out again, and answered by the registry that issued it alone — any
/// other finds no connection under it. No number makes one.
///
/// ```compile_fail
/// let id = nest_rs_ws::ConnId::from(7_u64);
/// ```
///
/// ```compile_fail
/// let id = nest_rs_ws::ConnId { registry: 0, number: 7 };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnId {
    registry: u64,
    number: u64,
}

impl ConnId {
    /// The number its registry gave this connection and no other, counted from
    /// `0`: what a log line, a span or a client is shown.
    pub fn number(self) -> u64 {
        self.number
    }
}

impl fmt::Display for ConnId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.number, f)
    }
}

// Each registry's half of the ids it issues, so an id answers in no other.
static REGISTRIES: AtomicU64 = AtomicU64::new(0);

/// Bounded per-connection outbox capacity: a slow consumer sheds further pushes
/// rather than growing memory without bound.
pub(crate) const OUTBOX_CAPACITY: usize = 256;

/// The gateway of a registry no gateway is mounted on: [`WsClient::for_test`]'s,
/// and this crate's unit tests'.
pub(crate) struct Detached;

/// An encoded outbound frame, shared so a broadcast hands the same bytes to
/// every recipient and on to the wire.
pub(crate) type Frame = Utf8Bytes;

struct Conn {
    outbox: Sender<Frame>,
    rooms: HashSet<String>,
}

/// The connection registry of the gateway `G`, provided by [`WsModule`]; a
/// provider pushes to that gateway's sockets through `#[inject] Arc<WsServer<G>>`.
///
/// [`WsModule`]: crate::WsModule
pub struct WsServer<G: 'static> {
    conns: Mutex<HashMap<ConnId, Conn>>,
    serial: u64,
    next: AtomicU64,
    // `fn() -> G` keeps `WsServer<G>: Send + Sync` without bounding `G`.
    _gateway: PhantomData<fn() -> G>,
}

// Manual `Default` so `G: Default` is not required.
impl<G: 'static> Default for WsServer<G> {
    fn default() -> Self {
        Self {
            conns: Mutex::new(HashMap::new()),
            serial: REGISTRIES.fetch_add(1, Ordering::Relaxed),
            next: AtomicU64::new(0),
            _gateway: PhantomData,
        }
    }
}

impl<G: 'static> nest_rs_core::CarriesRemedy for WsServer<G> {
    /// Says the one cause it reads: `G` links no registry, or `WsModule`, which
    /// installs each linked one, is not imported.
    fn remedy() -> Cow<'static, str> {
        let g = nest_rs_core::__private::short_type_name::<G>();
        if crate::registries::is_linked(TypeId::of::<Self>()) {
            format!(
                "Import `nest_rs::ws::WsModule`, which provides each gateway's registry, \
                 `WsServer<{g}>` among them."
            )
        } else {
            format!(
                "`WsServer<{g}>` is no gateway's registry: `{g}` is no `#[gateway]` struct \
                 carrying a `#[messages]` block — name the gateway whose sockets the provider \
                 pushes to."
            )
        }
        .into()
    }
}

impl<G: 'static> WsServer<G> {
    pub(crate) fn connect(&self, outbox: Sender<Frame>) -> ConnId {
        let id = ConnId {
            registry: self.serial,
            number: self.next.fetch_add(1, Ordering::Relaxed),
        };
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
    /// connection is gone or its outbox refused the frame.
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
/// needs without naming the gateway's type. Payloads cross it pre-encoded as
/// [`serde_json::Value`] so the trait stays object-safe.
///
/// A `*_value` push sends its value as built. The refusal of a wire row judged
/// for the caller pushing it is the typed pushes' ([`WsServer::broadcast`],
/// [`WsClient::to`]), which read the row as they serialize it: a value a body
/// built from such a row reaches every recipient with the caller's columns.
pub trait Registry: Send + Sync + 'static {
    /// Add a connection to a room (idempotent; no-op if the id is gone).
    fn join(&self, id: ConnId, room: &str);
    /// Remove a connection from a room (no-op if absent).
    fn leave(&self, id: ConnId, room: &str);
    /// Send a pre-encoded frame to every connection; returns the count reached.
    fn broadcast_value(&self, event: &str, data: serde_json::Value) -> usize;
    /// Send a pre-encoded frame to every connection in `room`; returns the count
    /// reached.
    fn emit_to_value(&self, room: &str, event: &str, data: serde_json::Value) -> usize;
    /// Send a pre-encoded frame to one connection; `false` if it is gone or its
    /// outbox refused the frame.
    fn emit_value(&self, id: ConnId, event: &str, data: serde_json::Value) -> bool;
}

impl<G: 'static> Registry for WsServer<G> {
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

/// Per-connection handle a connection hook or a `#[subscribe_message]` handler
/// receives by declaring a `&WsClient` parameter: lent for the unit its own
/// connection runs, neither cloned nor built, so [`emit`](Self::emit) writes for
/// that unit's caller and no other. What outlives the unit is [`id`](Self::id),
/// which [`WsServer::emit`] takes. Holds its gateway's registry as a type-erased
/// [`Registry`], free of the gateway's type.
///
/// ```compile_fail
/// fn kept(client: &nest_rs_ws::WsClient) -> nest_rs_ws::WsClient {
///     client.clone()
/// }
/// ```
///
/// ```compile_fail
/// fn rebuilt(client: &nest_rs_ws::WsClient) -> nest_rs_ws::WsClient {
///     nest_rs_ws::WsClient::new(client.id(), client.registry().clone())
/// }
/// ```
pub struct WsClient {
    id: ConnId,
    registry: Arc<dyn Registry>,
}

impl WsClient {
    /// The handle of connection `id` of `registry`, built where its connection is served.
    pub(crate) fn new(id: ConnId, registry: Arc<dyn Registry>) -> Self {
        Self { id, registry }
    }

    /// This handle again, for the view of a unit its connection runs.
    // No `Clone`: a handle kept past its unit would `emit` for whoever calls then.
    pub(crate) fn for_view(&self) -> Self {
        Self {
            id: self.id,
            registry: Arc::clone(&self.registry),
        }
    }

    /// Throwaway client backed by a fresh [`WsServer`] and a closed outbox, for
    /// unit-testing `Gateway::dispatch`. Sends drop (return `0` / `false`).
    pub fn for_test() -> Self {
        let server: Arc<WsServer<Detached>> = Arc::new(WsServer::default());
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let id = server.connect(tx);
        let registry: Arc<dyn Registry> = server;
        Self { id, registry }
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

    /// Send `data` under `event` to this connection only, written for the
    /// caller, who is this connection's since the handle never leaves its unit:
    /// a wire row judged for the caller passes, and one that refuses is an `Err`
    /// whose line names the event.
    pub fn emit<T: Serialize>(&self, event: &str, data: &T) -> Result<bool, serde_json::Error> {
        Ok(self.registry.emit_value(
            self.id,
            event,
            written_for(event, || serde_json::to_value(data))?,
        ))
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
        let server = WsServer::<Detached>::default();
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
        let server = WsServer::<Detached>::default();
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

    struct Other;

    #[test]
    fn two_gateways_registries_are_independent() {
        let global = WsServer::<Detached>::default();
        let other = WsServer::<Other>::default();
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
    fn emit_to_a_specific_connection_lands_on_that_inbox_only() {
        let server = WsServer::<Detached>::default();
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
        let server = WsServer::<Detached>::default();
        let id = server.connect(unbounded_channel().0);
        server.disconnect(id);
        assert!(!server.emit(id, "x", &"y").expect("serializes"));
    }

    #[test]
    fn an_id_reaches_no_connection_of_another_registry() {
        let first = WsServer::<Detached>::default();
        let other = WsServer::<Detached>::default();
        let (tx_first, _rx_first) = unbounded_channel();
        let (tx_other, mut rx_other) = unbounded_channel();
        let first_id = first.connect(tx_first);
        let other_id = other.connect(tx_other);

        assert_eq!(
            first_id.number(),
            other_id.number(),
            "each registry counts from 0, which is what made the ids collide",
        );
        assert!(!other.emit(first_id, "x", &1).expect("serializes"));
        assert!(recv_all(&mut rx_other).is_empty());

        Registry::join(&other, first_id, "room");
        assert_eq!(other.emit_to("room", "x", &1).expect("serializes"), 0);
        assert!(recv_all(&mut rx_other).is_empty());
    }

    #[test]
    fn emit_to_an_empty_room_sends_zero_frames() {
        let server = WsServer::<Detached>::default();
        let (tx, mut rx) = unbounded_channel();
        let _ = server.connect(tx);
        assert_eq!(server.emit_to("ghost", "x", &"y").expect("serializes"), 0);
        assert!(recv_all(&mut rx).is_empty());
    }

    #[test]
    fn connection_count_tracks_connects_and_disconnects() {
        let server = WsServer::<Detached>::default();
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
        let server = WsServer::<Detached>::default();
        let open = || server.connect(unbounded_channel().0);

        let first = open();
        server.disconnect(first);
        let second = open();
        let third = open();
        server.disconnect(second);
        let fourth = open();

        let handed = [first, second, third, fourth].map(ConnId::number);
        let distinct: HashSet<u64> = handed.into_iter().collect();
        assert_eq!(
            distinct.len(),
            handed.len(),
            "a registry hands a number out once: {handed:?}",
        );
        assert_eq!(handed, [0, 1, 2, 3], "and counts them from 0");
    }

    #[test]
    fn ws_client_join_leave_routes_through_the_registry() {
        let server = Arc::new(WsServer::<Detached>::default());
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

    #[test]
    fn ws_client_emit_sends_to_its_own_connection_only() {
        let server = Arc::new(WsServer::<Detached>::default());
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
        let server = Arc::new(WsServer::<Detached>::default());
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
        let server = Arc::new(WsServer::<Detached>::default());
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
        let server = Arc::new(WsServer::<Detached>::default());
        let (tx, _rx) = unbounded_channel();
        let id = server.connect(tx);
        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(id, registry);
        assert_eq!(client.to("ghost", "msg", &"hi").expect("serializes"), 0);
    }

    #[test]
    fn ws_client_id_returns_the_allocated_connection_id() {
        let server = Arc::new(WsServer::<Detached>::default());
        let (tx, _rx) = unbounded_channel();
        let assigned = server.connect(tx);
        let registry: Arc<dyn Registry> = server;
        let client = WsClient::new(assigned, registry);
        assert_eq!(client.id(), assigned);
    }

    #[test]
    fn ws_client_registry_accessor_returns_the_underlying_registry() {
        let server = Arc::new(WsServer::<Detached>::default());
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
    fn registry_dyn_dispatch_routes_join_and_leave_through_the_registry() {
        let server: Arc<dyn Registry> = Arc::new(WsServer::<Detached>::default());
        let unknown = WsServer::<Detached>::default().connect(unbounded_channel().0);
        Registry::join(&*server, unknown, "room");
        Registry::leave(&*server, unknown, "room");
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
            !Registry::emit_value(&*server, unknown, "x", serde_json::json!(1)),
            "unknown connection ⇒ false",
        );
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

    #[test]
    fn an_emit_whose_row_refuses_files_its_line_naming_the_event() {
        let server = Arc::new(WsServer::<Detached>::default());
        let (tx, mut rx) = unbounded_channel();
        let id = server.connect(tx);
        let client = WsClient::new(id, server);

        assert!(client.emit("tick", &Refusing).is_err());
        assert!(recv_all(&mut rx).is_empty(), "a refused row sends no frame");
        assert_eq!(*RECORDED.lock(), [Some("tick".to_owned())]);
    }

    #[test]
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the test proves an emit into a dropped outbox does not panic; its result is not the point"
    )]
    fn ws_client_for_test_yields_a_dropable_outbox() {
        let client = WsClient::for_test();
        let _ = client.emit("hello", &"world");
        let _ = client.id();
        let _ = client.registry();
    }

    #[test]
    fn a_full_outbox_reports_the_frames_it_dropped_rather_than_losing_them_silently() {
        let logs = nest_rs_testing::LogCapture::install();
        let server = WsServer::<Detached>::default();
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
