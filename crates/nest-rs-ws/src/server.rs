//! Connection registry and the two handles that read it: [`WsServer`], an
//! injectable singleton per gateway tracking every live connection, and
//! [`WsClient`], handed to a handler of its gateway.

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

/// Identifies one connection in the [`WsServer`] that issued it: never handed out
/// again, and answered by that registry alone — any other finds no connection
/// under it, as its own does once the connection closed, or for the id of a
/// [`WsClient::for_test`]. No number, text or decoded payload makes one.
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::ConnId::from(7);
/// ```
///
/// ```compile_fail,E0451
/// let id = nest_rs_ws::ConnId { registry: 0, number: 7 };
/// ```
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::ConnId::try_from(7);
/// ```
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::ConnId::try_from(7.0);
/// ```
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::ConnId::try_from("7");
/// ```
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::ConnId::try_from(String::from("7"));
/// ```
///
/// ```compile_fail,E0599
/// let id = nest_rs_ws::ConnId::default();
/// ```
///
/// ```compile_fail,E0277
/// let id: Result<nest_rs_ws::ConnId, _> = "7".parse();
/// ```
///
/// ```compile_fail,E0277
/// let id = nest_rs_ws::serde_json::from_str::<nest_rs_ws::ConnId>(r#"{"registry":0,"number":7}"#);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnId {
    registry: u64,
    number: u64,
}

impl ConnId {
    /// The number its registry gave this id and no other, counted from `0`:
    /// what a log line, a span or a client is shown.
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
///
/// Every push writes its payload itself, through `Serialize`, so a wire row that
/// refuses while written is filed naming its event.
///
/// ```compile_fail,E0624
/// let _ = nest_rs_ws::WsServer::<()>::broadcast_value;
/// ```
///
/// ```compile_fail,E0624
/// fn raw(server: &nest_rs_ws::WsServer<()>) {
///     server.broadcast_value("x", nest_rs_ws::serde_json::Value::Null);
/// }
/// ```
///
/// ```compile_fail,E0624
/// let _ = nest_rs_ws::WsServer::<()>::emit_to_value;
/// ```
///
/// ```compile_fail,E0624
/// fn raw(server: &nest_rs_ws::WsServer<()>) {
///     server.emit_to_value("room", "x", nest_rs_ws::serde_json::Value::Null);
/// }
/// ```
///
/// ```compile_fail,E0624
/// let _ = nest_rs_ws::WsServer::<()>::emit_value;
/// ```
///
/// ```compile_fail,E0624
/// fn raw(server: &nest_rs_ws::WsServer<()>, id: nest_rs_ws::ConnId) {
///     server.emit_value(id, "x", nest_rs_ws::serde_json::Value::Null);
/// }
/// ```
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
    /// Says the one cause it reads: `G` is no linked `#[messages]` gateway, or
    /// `WsModule`, which installs each linked gateway's registry, is not imported.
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

impl<G: 'static> nest_rs_core::ProviderResidency for WsServer<G> {
    const SINGLETON: bool = true;
}

impl<G: 'static> WsServer<G> {
    fn issue(&self) -> ConnId {
        ConnId {
            registry: self.serial,
            number: self.next.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub(crate) fn connect(&self, outbox: Sender<Frame>) -> ConnId {
        let id = self.issue();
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

    /// Add connection `id` to `room`, so a later [`emit_to`](Self::emit_to) reaches it;
    /// nothing for an id this registry did not issue or no longer holds.
    pub fn join(&self, id: ConnId, room: &str) {
        if let Some(conn) = self.conns.lock().get_mut(&id) {
            conn.rooms.insert(room.to_owned());
        }
    }

    /// Remove connection `id` from `room`; nothing when it is not in it, or for
    /// an id this registry did not issue or no longer holds.
    pub fn leave(&self, id: ConnId, room: &str) {
        if let Some(conn) = self.conns.lock().get_mut(&id) {
            conn.rooms.remove(room);
        }
    }

    /// Number of live connections currently registered — for health/metrics.
    pub fn connection_count(&self) -> usize {
        self.conns.lock().len()
    }

    // Private: every push outside this file serializes its payload under `written_for`.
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
        // Still registered, so shed: its outbox is full, or its writer closed it.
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

/// The handle on one connection of the gateway `G`, which a connection hook or a
/// `#[subscribe_message]` handler of `G` receives by declaring a `&WsClient<Self>`
/// parameter. Lent for the unit its own connection runs, neither cloned nor
/// built, so [`emit`](Self::emit) writes for that unit's caller and no other;
/// typed by its gateway, so nothing of another gateway — a handler, a hook,
/// [`Gateway::dispatch`](crate::Gateway::dispatch) — takes it, and it hands out
/// no registry. What outlives the unit is [`id`](Self::id), which
/// [`WsServer::emit`] takes.
///
/// ```compile_fail,E0308
/// fn kept<G: Clone + 'static>(client: &nest_rs_ws::WsClient<G>) -> nest_rs_ws::WsClient<G> {
///     client.clone()
/// }
/// ```
///
/// ```compile_fail,E0624
/// let _ = nest_rs_ws::WsClient::<()>::new;
/// ```
///
/// ```compile_fail,E0624
/// use std::sync::Arc;
/// use nest_rs_ws::{ConnId, WsClient, WsServer};
///
/// fn built(id: ConnId, server: Arc<WsServer<()>>) -> WsClient<()> {
///     WsClient::new(id, server)
/// }
/// ```
///
/// ```compile_fail,E0599
/// let _ = nest_rs_ws::WsClient::<()>::registry;
/// ```
///
/// ```compile_fail,E0432
/// use nest_rs_ws::Registry as _;
/// ```
///
/// ```compile_fail,E0308
/// struct Lobby;
/// struct Members;
///
/// fn lent(client: &nest_rs_ws::WsClient<Lobby>) -> &nest_rs_ws::WsClient<Members> {
///     client
/// }
/// ```
pub struct WsClient<G: 'static> {
    id: ConnId,
    server: Arc<WsServer<G>>,
}

impl<G: 'static> WsClient<G> {
    /// The handle of connection `id` of `server`, built where its connection is served.
    pub(crate) fn new(id: ConnId, server: Arc<WsServer<G>>) -> Self {
        Self { id, server }
    }

    /// A handle for calling [`Gateway::dispatch`](crate::Gateway::dispatch) or a
    /// hook in a test, on a registry of `G` made here, which no container holds and
    /// no connection sits in: what it sends reaches no one (`0` / `false`).
    pub fn for_test() -> Self {
        let server = Arc::new(WsServer::<G>::default());
        let id = server.issue();
        Self { id, server }
    }

    /// This connection's stable id, for addressing it later via the registry.
    pub fn id(&self) -> ConnId {
        self.id
    }

    /// Add this connection to `room`, so a later `emit_to`/`to` reaches it.
    pub fn join(&self, room: impl AsRef<str>) {
        self.server.join(self.id, room.as_ref());
    }

    /// Remove this connection from `room`.
    pub fn leave(&self, room: &str) {
        self.server.leave(self.id, room);
    }

    /// Send `data` under `event` to this connection only, written for the
    /// caller, who is this connection's since the handle never leaves its unit:
    /// a wire row judged for the caller passes, and one that refuses is an `Err`
    /// whose line names the event.
    pub fn emit<T: Serialize>(&self, event: &str, data: &T) -> Result<bool, serde_json::Error> {
        Ok(self.server.emit_value(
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
            .server
            .emit_to_value(room, event, for_others(event, data)?))
    }

    /// Send `data` under `event` to every connection (including this one).
    pub fn broadcast<T: Serialize>(
        &self,
        event: &str,
        data: &T,
    ) -> Result<usize, serde_json::Error> {
        Ok(self.server.broadcast_value(event, for_others(event, data)?))
    }
}

/// The parameter a `#[messages]` method declares for its connection's handle:
/// `&WsClient<G>` on the gateway `G`, and nothing else.
#[diagnostic::on_unimplemented(
    message = "a `#[messages]` method's reference parameter is its own gateway's connection handle, `&WsClient<Self>`",
    label = "not `&WsClient<{G}>`",
    note = "a connection's handle is lent to the gateway serving it and to no other — write `&WsClient<Self>`, and reach another gateway's sockets by injecting `Arc<WsServer<ThatGateway>>`"
)]
pub trait LentClient<'a, G: 'static>: Sized {
    /// `client`, as the method takes it.
    fn lent(client: &'a WsClient<G>) -> Self;
}

#[diagnostic::do_not_recommend]
impl<'a, G: 'static> LentClient<'a, G> for &'a WsClient<G> {
    fn lent(client: &'a WsClient<G>) -> Self {
        client
    }
}

/// The handle `#[messages]` lends a handler or a hook of `G`, as the parameter it
/// declares: one typed for another gateway does not compile.
pub fn lend<'a, G: 'static, C: LentClient<'a, G>>(client: &'a WsClient<G>) -> C {
    C::lent(client)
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

    /// A gateway no socket is served for.
    struct Detached;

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
    fn each_gateway_holds_a_registry_of_its_own() {
        let detached = WsServer::<Detached>::default();
        let other = WsServer::<Other>::default();
        let (tx, mut rx) = unbounded_channel();
        detached.connect(tx);

        assert_eq!(other.broadcast_value("ping", serde_json::json!(1)), 0);
        assert_eq!(recv_all(&mut rx).len(), 0);
        assert_eq!(detached.broadcast("ping", &1).expect("ok"), 1);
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

        other.join(first_id, "room");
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

        let client = WsClient::new(a, Arc::clone(&server));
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

        let client = WsClient::new(a, server);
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

        let client = WsClient::new(a, server);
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

        let client = WsClient::new(a, Arc::clone(&server));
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
        let client = WsClient::new(id, server);
        assert_eq!(client.to("ghost", "msg", &"hi").expect("serializes"), 0);
    }

    #[test]
    fn ws_client_id_returns_the_allocated_connection_id() {
        let server = Arc::new(WsServer::<Detached>::default());
        let (tx, _rx) = unbounded_channel();
        let assigned = server.connect(tx);
        let client = WsClient::new(assigned, server);
        assert_eq!(client.id(), assigned);
    }

    #[test]
    fn a_registry_holding_no_connection_reaches_nothing() {
        let server = WsServer::<Detached>::default();
        let unknown = WsServer::<Detached>::default().connect(unbounded_channel().0);
        server.join(unknown, "room");
        server.leave(unknown, "room");
        assert_eq!(
            server.broadcast_value("x", serde_json::json!(1)),
            0,
            "no connections ⇒ zero frames",
        );
        assert_eq!(
            server.emit_to_value("room", "x", serde_json::json!(1)),
            0,
            "empty room ⇒ zero frames",
        );
        assert!(
            !server.emit_value(unknown, "x", serde_json::json!(1)),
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
    fn what_a_tests_client_sends_reaches_no_one_and_files_no_line() {
        let logs = nest_rs_testing::LogCapture::install();
        let client = WsClient::<Detached>::for_test();
        client.join("lobby");

        let sent = "for no one";
        assert!(!client.emit("hello", &sent).expect("serializes"));
        assert_eq!(client.to("lobby", "hello", &sent).expect("serializes"), 0);
        assert_eq!(client.broadcast("hello", &sent).expect("serializes"), 0);
        client.leave("lobby");
        assert!(logs.events().is_empty(), "{:#?}", logs.events());
    }

    #[test]
    fn a_tests_client_is_the_first_of_a_registry_of_its_own() {
        let first = WsClient::<Detached>::for_test().id();
        let second = WsClient::<Detached>::for_test().id();

        assert_eq!([first, second].map(ConnId::number), [0, 0]);
        assert_ne!(first, second);
    }

    #[test]
    fn a_tests_client_still_refuses_what_does_not_serialize() {
        let logs = nest_rs_testing::LogCapture::install();
        let client = WsClient::<Detached>::for_test();
        let unwritable = HashMap::from([((1, 2), "a JSON key is a string")]);

        assert!(client.emit("tick", &unwritable).is_err());
        assert!(client.to("lobby", "tick", &unwritable).is_err());
        assert!(client.broadcast("tick", &unwritable).is_err());
        assert!(logs.events().is_empty(), "{:#?}", logs.events());
    }

    #[test]
    fn a_tests_client_files_the_line_of_a_row_that_refuses_naming_the_event() {
        let client = WsClient::<Detached>::for_test();

        assert!(client.emit("direct", &Refusing).is_err());
        assert!(client.to("lobby", "room", &Refusing).is_err());
        assert!(client.broadcast("broadcast", &Refusing).is_err());
        assert_eq!(
            *RECORDED.lock(),
            ["direct", "room", "broadcast"].map(|event| Some(event.to_owned())),
        );
    }

    /// Asserts that `logs` holds one shed line, for `tick`, with these values.
    #[track_caller]
    fn assert_shed_line(logs: &nest_rs_testing::LogCapture, kind: &str, sent: usize, shed: usize) {
        let event = logs.expect_one(
            "nest_rs::ws",
            "server→client frames shed: recipient outbox full (slow/dead client)",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("event").as_deref(), Some("tick"));
        assert_eq!(event.field("kind").as_deref(), Some(kind));
        assert_eq!(event.field("sent"), Some(sent.to_string()));
        assert_eq!(event.field("shed"), Some(shed.to_string()));
    }

    /// An outbox that refuses the next frame, and the receiver keeping it open.
    fn full_outbox() -> (Sender<Frame>, Receiver<Frame>) {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        tx.try_send(Frame::from("occupied"))
            .expect("the first frame fits");
        (tx, rx)
    }

    #[test]
    fn a_full_outbox_reports_the_frames_it_dropped_rather_than_losing_them_silently() {
        let logs = nest_rs_testing::LogCapture::install();
        let server = WsServer::<Detached>::default();
        let (tx, _rx) = full_outbox();
        let id = server.connect(tx);

        assert!(
            !server
                .emit(id, "tick", &"payload")
                .expect("the payload serializes"),
            "a full outbox sheds the frame",
        );
        assert_shed_line(&logs, "direct", 0, 1);
    }

    #[test]
    fn an_outbox_closed_under_a_registered_connection_files_the_shed_line_for_every_push() {
        type Push = fn(&WsServer<Detached>, ConnId) -> Result<usize, serde_json::Error>;
        let pushes: [(&str, Push); 3] = [
            ("direct", |server, id| {
                server.emit(id, "tick", &1).map(usize::from)
            }),
            ("room", |server, _| server.emit_to("lobby", "tick", &1)),
            ("broadcast", |server, _| server.broadcast("tick", &1)),
        ];

        for (kind, push) in pushes {
            let logs = nest_rs_testing::LogCapture::install();
            let server = WsServer::<Detached>::default();
            let id = server.connect(unbounded_channel().0);
            server.join(id, "lobby");

            assert_eq!(push(&server, id).expect("serializes"), 0, "{kind}");
            assert_shed_line(&logs, kind, 0, 1);
        }
    }

    #[test]
    fn a_push_to_several_reports_how_many_took_the_frame_and_how_many_shed_it() {
        type Push = fn(&WsServer<Detached>) -> Result<usize, serde_json::Error>;
        let pushes: [(&str, Push); 2] = [
            ("room", |server| server.emit_to("lobby", "tick", &1)),
            ("broadcast", |server| server.broadcast("tick", &1)),
        ];

        for (kind, push) in pushes {
            let logs = nest_rs_testing::LogCapture::install();
            let server = WsServer::<Detached>::default();
            let outboxes = [unbounded_channel(), unbounded_channel(), full_outbox()];
            for (tx, _) in &outboxes {
                server.join(server.connect(tx.clone()), "lobby");
            }

            assert_eq!(push(&server).expect("serializes"), 2, "{kind}");
            assert_shed_line(&logs, kind, 2, 1);
        }
    }
}
