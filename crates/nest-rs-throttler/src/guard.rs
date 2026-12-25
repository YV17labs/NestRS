//! [`ThrottlerGuard`] — rate-limiting guard.

use std::fmt::{self, Write as _};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use nest_rs_core::__private::{MetaValue, host_type_name, retry_after_secs, shorten};
use nest_rs_core::{
    Edge, Handler, Layer, ServedAddress, Unanswered, UnitContext, UnitView, async_trait,
    injectable, within,
};
use nest_rs_encryption::Encrypter;
use nest_rs_guards::{Denial, Guard, GuardFor};
use nest_rs_http::__private::answers_every_method;
use nest_rs_http::{ClientOrigin, HttpView, Method};

use crate::error::UncountedError;
use crate::pseudonym::PseudonymStore;
use crate::store::{Decision, HIT_TIMEOUT, ThrottlerStore};
use crate::throttle::Throttle;

/// The edge a bucket belongs to — the leading segment of every key: a
/// `#[query]`, a `#[tool]` and a `#[subscribe_message]` may share a name, and
/// must not share a budget. An in-band edge's word is its own
/// (`Edge::as_str`).
mod transport {
    pub(super) const HTTP: &str = "http";
    /// A unit off the framework's edges, which names no edge of its own.
    pub(super) const UNIT: &str = "unit";
}

/// U+001F (unit separator) joins the parts of a bucket key. No part a
/// declaration writes holds it, and the caller, the one part a client names,
/// comes last: no caller reads as another unit's.
const KEY_SEPARATOR: char = '\u{1f}';

/// Room for a unit's key without growing: its host is a type's path.
const KEY_CAPACITY: usize = 192;

/// The sentence a throttled caller reads, whichever edge refused it.
const RATE_LIMITED_MESSAGE: &str = "Too Many Requests";

/// The key of the bucket counting `caller` at the unit `handler` declares on
/// `edge`: the unit as its `mounted` line names it, its host by its type —
/// `host`, `method`, then the coordinates `served` states but `kind`, or the
/// address the site declares where its view states none — then the caller.
fn bucket_key(
    edge: &str,
    handler: &Handler,
    served: Option<ServedAddress<'_>>,
    caller: &Caller<'_>,
) -> String {
    let declared = served.is_none().then(|| handler.address());
    let served = served.unwrap_or_default();
    // Each coordinate a site declares; one `ServedAddress` gains is added here, or two units
    // share a bucket. The host is its type, never the ident a line says: a feature's host and
    // an app's share one. Never `kind`: a field's operation type is the caller's document's.
    let unit = [
        Some(edge),
        Some(host_type_name(handler)),
        Some(handler.method()),
        served.verb,
        served.path,
        served.field,
        served.event,
        served.tool,
        served.prompt,
        served.resource,
        declared,
    ];
    let mut key = String::with_capacity(KEY_CAPACITY);
    for part in unit {
        key.push_str(part.unwrap_or_default());
        key.push(KEY_SEPARATOR);
    }
    key.push_str(caller.kind());
    key.push(KEY_SEPARATOR);
    #[expect(
        clippy::let_underscore_must_use,
        reason = "fmt::Write for String never fails"
    )]
    let _ = write!(key, "{caller}");
    key
}

/// The refusal every edge returns, for `reason`.
fn rate_limited(retry_after: Duration, reason: &'static str) -> Denial {
    Denial::rate_limited(retry_after_secs(retry_after), RATE_LIMITED_MESSAGE).with_reason(reason)
}

/// Why a hit was refused, the `reason` of its denial's line: over the limit,
/// or a hit the store could not count.
mod reason {
    pub(super) const LIMIT_EXCEEDED: &str = "limit_exceeded";
    pub(super) const STORE_FAILED: &str = "store_failed";
    pub(super) const STORE_PANICKED: &str = "store_panicked";
    pub(super) const STORE_TIMEOUT: &str = "store_timeout";
}

/// Counts one unit of work against a limit and refuses the caller over it —
/// `429` + `Retry-After` on HTTP, the edge's own error frame elsewhere.
///
/// **All four request-carrying edges**, through one guard contract and no
/// edge feature. The bucket is the unit the edge *addresses*, as its `mounted`
/// line names it — its host and method, then the edge's coordinates — but the
/// operation type, which the line says and the key leaves out; joined with the
/// caller that edge can see. The unit
/// is a site, its host counted by its Rust type and its method, so two hosts
/// sharing a name in two modules keep their own budgets on every edge.
///
/// - **HTTP**: a route by its verb and its template, a `HEAD` its `GET` serves
///   counted as that `GET`; an entry answering every method is one bucket
///   whatever the method, as a self-mount is. The caller is the client's
///   network: its address in IPv4, its `/64` in IPv6.
/// - **GraphQL**: the field, by the resolver method serving it: one bucket for
///   one caller whatever operation type resolves it. The caller is the actor.
/// - **MCP**: the endpoint's path, then the tool, the prompt or the resource by
///   its template. The caller is the actor.
/// - **WS**: the gateway's path and the event. The caller is the connection,
///   under this boot's id, so no replica and no restart shares its bucket, nor
///   does a connection opened once another closed, its registry handing a number
///   out once. A reconnect is a new connection and a new bucket, so the limit
///   bounds one socket. On a gateway the guard counts the upgrade too, by the
///   client's network; what else meters one is under [Metering the request that
///   carries an operation][throttler#metering-the-request-that-carries-an-operation].
///   The guard draws that id from the system's random source, and a source
///   giving no bytes fails the boot.
///
/// An in-band unit with no connection and no actor counts in its unit's one
/// anonymous bucket, which no actor shares: [Metering the request that carries
/// an operation][throttler#metering-the-request-that-carries-an-operation].
///
/// A site's `#[meta(Throttle::...)]` overrides the module default on every
/// edge; a site that pins none counts against
/// [`ThrottlerConfig`](crate::ThrottlerConfig)'s limit.
///
/// The store is the bound `Arc<dyn ThrottlerStore>`:
/// [`InMemoryThrottlerStore`](crate::InMemoryThrottlerStore) by default, or a shared
/// store when its module is imported instead.
///
#[doc = concat!("[throttler#metering-the-request-that-carries-an-operation]: https://nestrs.dev/", env!("CARGO_PKG_VERSION_MAJOR"), ".x/throttler/#metering-the-request-that-carries-an-operation")]
#[injectable]
#[derive(Layer)]
pub struct ThrottlerGuard {
    /// The limit a site that pins no `#[meta(Throttle)]` runs under.
    /// **Injected, never defaulted**: a guard built without `ThrottlerModule`
    /// fails the boot naming `Throttle` rather than run 60/minute in silence.
    #[inject]
    default: Arc<Throttle>,
    /// The store, as [`ThrottlerGuard::new`] prepared it. No provider registers
    /// a [`CountingStore`], so a guard built by any path but `new` fails the
    /// boot rather than hand a store outside the process the client's address.
    #[inject]
    throttler: Arc<CountingStore>,
}

/// What a guard counts with, built by [`ThrottlerGuard::new`] alone.
pub(crate) struct CountingStore {
    /// The bound store itself when its counters stay in this process, behind its
    /// pseudonyms otherwise ([`PseudonymStore::wrap`]).
    store: Arc<dyn ThrottlerStore>,
    /// 128 random bits minted with the guard, in hex. A connection's number is its
    /// registry's, given once, and means nothing outside this process, so a
    /// connection's bucket carries both.
    boot: String,
}

/// How many random bytes tell one boot from another.
const BOOT_ID_BYTES: usize = 16;

/// A boot's id: [`BOOT_ID_BYTES`] from `fill`, the system's random source, in lowercase hex.
fn boot_id(
    fill: impl FnOnce(&mut [u8]) -> Result<(), aws_lc_rs::error::Unspecified>,
) -> anyhow::Result<String> {
    let mut bytes = [0; BOOT_ID_BYTES];
    fill(&mut bytes).context(
        "the system's random source gave no bytes, so `ThrottlerGuard` cannot tell this boot's \
         connections from another's: a connection's number is unique in its process alone",
    )?;
    let mut out = [0; BOOT_ID_BYTES * 2];
    Ok(nest_rs_core::__private::hex(&bytes, &mut out).to_owned())
}

impl ThrottlerGuard {
    /// Build the guard over a store, with the default limit for routes that pin
    /// none, counting under pseudonyms when the store's counters leave this
    /// process ([`PseudonymStore::wrap`] — refused where `encrypter` holds no key).
    pub(crate) fn new(
        throttler: Arc<dyn ThrottlerStore>,
        default: Throttle,
        encrypter: Encrypter,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            default: Arc::new(default),
            throttler: Arc::new(CountingStore {
                store: PseudonymStore::wrap(throttler, encrypter)?,
                boot: boot_id(aws_lc_rs::rand::fill)?,
            }),
        })
    }

    /// Count one hit for `key` under `limit` on the edge `transport` names,
    /// waiting on the store no longer than [`HIT_TIMEOUT`]: the store's
    /// decision, or the refusal of a hit it could not count.
    ///
    /// A connection's hit goes to the store's entry for connections, every other
    /// caller's to `hit`.
    ///
    /// The one place a store's failure is decided, fail closed: an `Err`, a
    /// store silent past the bound and one that panics are each refused for
    /// the whole window, the store named in the denial's cause — never the
    /// key, which holds the caller's address; a panic is filed on its own line
    /// besides. The in-process store answers at the first poll, so it pays no
    /// timer.
    async fn count(
        &self,
        transport: &'static str,
        key: &str,
        limit: Throttle,
        caller: &Caller<'_>,
    ) -> Result<Decision, Denial> {
        let store = &*self.throttler.store;
        let name = ThrottlerStore::name(store);
        let apart = caller.is_connection();
        let (reason, uncounted) = match within(HIT_TIMEOUT, async {
            if apart {
                store.__hit_for_connection(key, limit).await
            } else {
                store.hit(key, limit).await
            }
        })
        .await
        {
            Ok(Ok(decision)) => return Ok(decision),
            Ok(Err(error)) => (
                reason::STORE_FAILED,
                UncountedError::Failed { store: name, error },
            ),
            Err(Unanswered::Panicked(payload)) => {
                nest_rs_core::contained_panic!(
                    target: crate::TARGET,
                    payload.as_ref(),
                    "throttler store panicked; denying (fail-closed)",
                    transport,
                    store = shorten(name),
                );
                (
                    reason::STORE_PANICKED,
                    UncountedError::Panicked { store: name },
                )
            }
            Err(_) => (
                reason::STORE_TIMEOUT,
                UncountedError::Silent {
                    store: name,
                    waited_ms: u64::try_from(HIT_TIMEOUT.as_millis()).unwrap_or(u64::MAX),
                },
            ),
        };
        Err(rate_limited(limit.window(), reason).with_source(uncounted))
    }
}

#[async_trait]
impl Guard for ThrottlerGuard {
    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        let limit = cx
            .reflector()
            .get::<Throttle>()
            .copied()
            .unwrap_or(*self.default);

        let handler = cx.handler();
        let view = HttpView::of(cx)?;
        let caller = Caller::Client(ClientId::from(ClientOrigin::of(view.request())));
        let key = bucket_key(
            transport::HTTP,
            handler,
            Some(served_site(handler, view)),
            &caller,
        );

        let decision = self.count(transport::HTTP, &key, limit, &caller).await?;
        if decision.allowed {
            return Ok(());
        }
        Err(rate_limited(decision.retry_after, reason::LIMIT_EXCEEDED))
    }

    /// An in-band edge's unit — a GraphQL field, a WS message, an MCP operation —
    /// counted once per unit, keyed on the unit's host, method and served
    /// coordinates but the operation type, or its declared address where its
    /// view states none, and on the caller: the connection under this boot's id
    /// on an edge that holds one (WS), else the actor
    /// ([`current_actor_id`](nest_rs_core::current_actor_id)), else one shared
    /// anonymous bucket, reported once per process. The same guard in the
    /// app's `GlobalGuards` meters the request that carried the unit per client
    /// address.
    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        let limit = cx
            .reflector()
            .get::<Throttle>()
            .copied()
            .unwrap_or(*self.default);
        let edge = cx.edge().map_or(transport::UNIT, Edge::as_str);
        let handler = cx.handler();
        let caller = match cx.peer().and_then(|peer| peer.connection) {
            Some(number) => Caller::Connection {
                boot: &self.throttler.boot,
                number,
            },
            None => unconnected_caller(cx.edge()),
        };
        let key = bucket_key(edge, handler, cx.served_address(), &caller);

        let decision = self.count(edge, &key, limit, &caller).await?;
        if decision.allowed {
            return Ok(());
        }
        Err(rate_limited(decision.retry_after, reason::LIMIT_EXCEEDED))
    }

    fn __may_read_meta(&self, declared: &[MetaValue]) -> bool {
        declared.iter().any(MetaValue::is::<Throttle>)
    }

    /// `429` on every route, `#[public]` included: over the limit, and for a
    /// hit the store could not count.
    fn denial_statuses(&self, _public: bool) -> &'static [u16] {
        &[429]
    }

    /// Every refusal is filed on `nest_rs::throttler`, the limit exceeded or
    /// the store that could not count the hit as its reason.
    fn target(&self) -> &'static str {
        crate::TARGET
    }
}

/// Where the request `view` holds is served: a route by its verb and the template it matched; an endpoint, and an entry answering every method
/// (`route_any`), by the template alone, being one site whatever the method. A `HEAD` the router
/// handed a route's `GET` (RFC 9110 §9.3.2) is that `GET`'s; a request no route matched states no
/// path, so what a client wrote keys nothing.
fn served_site<'v>(handler: &Handler, view: &'v HttpView) -> ServedAddress<'v> {
    let mut site = view.served_address().unwrap_or_default();
    site.verb = if handler.method().is_empty() || answers_every_method(view.request()) {
        None
    } else if site.verb == Some("HEAD") && *view.request().method() == Method::GET {
        Some("GET")
    } else {
        site.verb
    };
    site
}

/// `ThrottlerGuard` checks every unit: an HTTP request through
/// [`check_http`](Guard::check_http) and a unit of any other edge through
/// [`check`](Guard::check), both keying the unit alike — so a
/// `#[controller]`, a `#[gateway]`, a `#[resolver]`, an `#[mcp]` host or any
/// of their operations may bind it.
impl<V: UnitView> GuardFor<V> for ThrottlerGuard {}

/// Who a bucket counts, the two trailing parts of its key: the kind, then the
/// identity, so an identity of one kind never reads as another's.
enum Caller<'a> {
    /// An HTTP request's client, by its network.
    Client(ClientId),
    /// The connection the unit arrived on, under the boot that numbered it: the
    /// unit's own coordinates tell its registry.
    Connection {
        /// The boot that numbered it.
        boot: &'a str,
        number: u64,
    },
    /// The authenticated principal.
    Actor(String),
    /// Neither: every such caller shares the unit's bucket.
    Anonymous,
}

impl Caller<'_> {
    fn kind(&self) -> &'static str {
        match self {
            Self::Client(_) => "client",
            Self::Connection { .. } => "connection",
            Self::Actor(_) => "actor",
            Self::Anonymous => "anonymous",
        }
    }

    /// Whether the caller is a connection, which a client makes more of at will by
    /// reconnecting: a store bounding its table counts it apart.
    fn is_connection(&self) -> bool {
        match self {
            Self::Connection { .. } => true,
            Self::Client(_) | Self::Actor(_) | Self::Anonymous => false,
        }
    }
}

impl fmt::Display for Caller<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Client(client) => client.fmt(f),
            Self::Connection { boot, number } => write!(f, "{boot}-{number}"),
            Self::Actor(actor) => f.write_str(actor),
            Self::Anonymous => Ok(()),
        }
    }
}

/// The identity a rate-limit bucket is keyed on.
enum ClientId {
    /// The network the resolved address belongs to, with its prefix length: the
    /// address itself in IPv4 (`/32`), its `/64` in IPv6 — the link one host's
    /// addresses share (RFC 4291 §2.5.4) while it rotates the rest (RFC 8981).
    Network(IpAddr, u8),
    /// No address could be resolved — every caller shares one bucket. See
    /// [`warn_shared_bucket`].
    Shared,
}

impl ClientId {
    /// The network `ip` is counted under. An IPv4 client a dual-stack socket
    /// reports as `::ffff:a.b.c.d` is counted as IPv4: its `/64` would be every
    /// IPv4 client at once.
    fn network(ip: IpAddr) -> Self {
        match ip.to_canonical() {
            IpAddr::V4(v4) => Self::Network(IpAddr::V4(v4), 32),
            IpAddr::V6(v6) => Self::Network(
                IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX))),
                64,
            ),
        }
    }
}

impl std::fmt::Display for ClientId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(ip, prefix) => write!(f, "{ip}/{prefix}"),
            Self::Shared => f.write_str("global"),
        }
    }
}

/// Turn the transport's [`ClientOrigin`] into a bucket key, warning on the two
/// resolutions that collapse every caller into one bucket.
impl From<ClientOrigin> for ClientId {
    fn from(origin: ClientOrigin) -> Self {
        if let ClientOrigin::TrustedProxy(_) = origin {
            static SEEN: AtomicBool = AtomicBool::new(false);
            warn_shared_bucket(
                &SEEN,
                "trusted_proxy_without_forwarded_for",
                "the direct peer is a trusted proxy but sent no usable X-Forwarded-For — \
                 every caller behind it shares one rate-limit bucket; make the proxy forward \
                 the client address",
            );
        }
        match origin.ip() {
            Some(ip) => Self::network(ip),
            None => {
                static SEEN: AtomicBool = AtomicBool::new(false);
                warn_shared_bucket(
                    &SEEN,
                    "no_peer_address",
                    "no peer address (unix socket, or a proxy that hides it) — every caller \
                     shares one rate-limit bucket, so a single client can exhaust the budget for \
                     all of them",
                );
                Self::Shared
            }
        }
    }
}

/// The caller of an in-band unit with no connection to key on: the
/// authenticated principal, or a reported shared bucket when there is none.
fn unconnected_caller(edge: Option<Edge>) -> Caller<'static> {
    if let Some(actor) = nest_rs_core::current_actor_id() {
        return Caller::Actor(actor);
    }
    static GRAPHQL: AtomicBool = AtomicBool::new(false);
    static MCP: AtomicBool = AtomicBool::new(false);
    static OTHER: AtomicBool = AtomicBool::new(false);
    match edge {
        Some(Edge::Graphql) => warn_shared_bucket(
            &GRAPHQL,
            "graphql_anonymous_operation_shares_a_bucket",
            "an anonymous GraphQL operation has no actor to key on, so every anonymous caller \
             shares one bucket per field; list ThrottlerGuard in the app's GlobalGuards as well, \
             so the /graphql request itself is metered per client address",
        ),
        Some(Edge::Mcp) => warn_shared_bucket(
            &MCP,
            "mcp_anonymous_operation_shares_a_bucket",
            "an anonymous MCP operation has no actor to key on, so every anonymous caller shares \
             one bucket per operation; list ThrottlerGuard in the app's GlobalGuards as well, so \
             the /mcp request itself is metered per client address",
        ),
        _ => warn_shared_bucket(
            &OTHER,
            "anonymous_unit_shares_a_bucket",
            "an anonymous unit has no actor or connection to key on, so every anonymous caller \
             shares one bucket per address",
        ),
    }
    Caller::Anonymous
}

/// Report a keying degradation **once per process**, at `warn`.
///
/// One flag per reason, from the call site, rather than a `Mutex` on a path
/// every anonymous in-band request takes.
fn warn_shared_bucket(seen: &AtomicBool, reason: &'static str, detail: &'static str) {
    if !seen.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            target: crate::TARGET,
            reason,
            detail,
            "rate-limit keying degraded to a shared bucket",
        );
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, SocketAddr};

    use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
    use nest_rs_core::Peer;
    use nest_rs_encryption::{EncryptionConfig, EncryptionKey};
    use nest_rs_http::__private::check_request;
    use nest_rs_http::Request;

    use super::*;
    use crate::DEFAULT_THROTTLE;

    /// A store whose counters leave this process, recording every key it is
    /// handed.
    #[derive(Default)]
    struct Recording(parking_lot::Mutex<Vec<String>>);

    #[async_trait]
    impl ThrottlerStore for Recording {
        async fn hit(
            &self,
            key: &str,
            _limit: Throttle,
        ) -> Result<Decision, crate::ThrottlerStoreError> {
            self.0.lock().push(key.to_owned());
            Ok(Decision::allowed())
        }
    }

    struct Routes;

    static LOGIN: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "Routes",
        method: "login",
        address: "/login",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// A request from `peer`.
    fn from_peer(peer: &str) -> Request {
        let socket: SocketAddr = format!("{peer}:54321").parse().expect("test literal");
        Request::builder().peer_addr(socket).finish()
    }

    /// The deployment's keys, the one of `byte` alone.
    fn ring(byte: u8) -> Encrypter {
        Encrypter::new(&EncryptionConfig {
            key: Some(EncryptionKey::new([byte; 32])),
            ..EncryptionConfig::default()
        })
    }

    /// A store keeping its counters in this process, recording each raw key.
    #[derive(Default)]
    struct InProcess(parking_lot::Mutex<Vec<String>>);

    #[async_trait]
    impl ThrottlerStore for InProcess {
        async fn hit(
            &self,
            key: &str,
            _limit: Throttle,
        ) -> Result<Decision, crate::ThrottlerStoreError> {
            self.0.lock().push(key.to_owned());
            Ok(Decision::allowed())
        }

        fn in_process(&self) -> bool {
            true
        }
    }

    /// A unit named `tick` on the edge `unit` belongs to.
    const fn tick(unit: nest_rs_core::operation_log::Unit) -> Handler {
        declare_handler::<Routes>(HandlerDeclaration {
            unit,
            host_name: "Routes",
            method: "tick",
            address: "tick",
            posture: nest_rs_core::Posture::Public,
            meta: MetaLevels::default,
        })
    }

    static FIELD: Handler = tick(nest_rs_graphql::unit::FIELD);
    static TOOL: Handler = tick(nest_rs_mcp::unit::OPERATION);
    static MESSAGE: Handler = tick(nest_rs_ws::unit::MESSAGE);

    struct Fields;

    /// A `#[field_resolver]` named `tick`, on another host than the root field.
    static NESTED: Handler = declare_handler::<Fields>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "Fields",
        method: "tick",
        address: "tick",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// A `#[mutation]` served as `tick` too, by another method of the root field's host.
    static MUTATION: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "Routes",
        method: "tick_once",
        address: "tick",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// A feature's host and an app's, which the naming law gives one ident.
    mod feature {
        pub(super) struct Posts;
    }

    mod app {
        pub(super) struct Posts;
    }

    /// The root field `post`, from the method `post` of the feature's `Posts`.
    static FEATURE_POST: Handler = declare_handler::<feature::Posts>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "Posts",
        method: "post",
        address: "post",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// The root field `post` of another root, from the method `post` of the app's `Posts`.
    static APP_POST: Handler = declare_handler::<app::Posts>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "Posts",
        method: "post",
        address: "post",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// A self-mount at `/files`, which dispatches to no Rust method.
    static MOUNT: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "Routes",
        method: "",
        address: "/files",
        posture: nest_rs_core::Posture::Public,
        meta: MetaLevels::default,
    });

    /// A view stating the served address it holds, or none.
    struct At(Option<ServedAddress<'static>>);

    impl nest_rs_core::UnitView for At {
        fn served_address(&self) -> Option<ServedAddress<'_>> {
            self.0
        }
    }

    /// `guard`'s decision on the unit `site` declares, served at `served`, from `peer`.
    async fn unit_checked(
        guard: &ThrottlerGuard,
        site: &'static Handler,
        served: Option<ServedAddress<'static>>,
        peer: Option<Peer>,
    ) -> Result<(), Denial> {
        let mut view = At(served);
        let mut cx = nest_rs_core::__private::new_unit_context(site, &mut view, peer, None);
        guard.check(&mut cx).await
    }

    /// `guard`'s entry on the unit `site` declares, served at `served`, from
    /// `peer`.
    async fn check_unit(
        guard: &ThrottlerGuard,
        site: &'static Handler,
        served: Option<ServedAddress<'static>>,
        peer: Option<Peer>,
    ) {
        unit_checked(guard, site, served, peer)
            .await
            .unwrap_or_else(|denial| panic!("a hit under the limit is allowed: {denial:?}"));
    }

    /// `guard`'s decision on a request to `LOGIN` from `peer`.
    async fn login_from(guard: &ThrottlerGuard, peer: &str) -> Result<(), Denial> {
        let mut request = from_peer(peer);
        check_request(
            &LOGIN,
            [("ThrottlerGuard", guard as &dyn Guard)],
            &mut request,
        )
        .await
    }

    /// `Routes` as a key names it.
    fn routes() -> &'static str {
        std::any::type_name::<Routes>()
    }

    /// A key of `parts`, joined as the guard joins them.
    fn key(parts: [&str; 13]) -> String {
        parts.join("\u{1f}")
    }

    /// A guard over an in-process store recording every key it is handed.
    fn recorded() -> (Arc<InProcess>, ThrottlerGuard) {
        let store = Arc::new(InProcess::default());
        let guard = ThrottlerGuard::new(store.clone(), DEFAULT_THROTTLE, Encrypter::default())
            .expect("an in-process store needs no key");
        (store, guard)
    }

    /// Run `unit` as the actor `actor`.
    async fn as_actor(actor: &str, unit: impl std::future::Future<Output = ()>) {
        let correlation = nest_rs_core::Correlation::minted(None);
        nest_rs_core::with_request_scope(None, correlation, async {
            nest_rs_core::__private::set_actor_id(actor);
            unit.await;
        })
        .await;
    }

    #[tokio::test]
    async fn a_unit_is_keyed_as_its_mounted_line_names_it_then_on_its_caller() {
        let (store, guard) = recorded();
        let field = Some(ServedAddress::field("query", "tick"));

        check_unit(&guard, &FIELD, field, None).await;
        check_unit(
            &guard,
            &TOOL,
            Some(ServedAddress::tool("tick").at("/mcp")),
            None,
        )
        .await;
        check_unit(
            &guard,
            &MESSAGE,
            Some(ServedAddress::event("tick").at("/chat")),
            Some(Peer::new(None, Some(7))),
        )
        .await;
        as_actor("ada", check_unit(&guard, &FIELD, field, None)).await;
        check_unit(&guard, &FIELD, None, None).await;

        let mut keys = store.0.lock().clone();
        let connection = keys.remove(2);
        assert_eq!(
            keys,
            [
                key([
                    "graphql",
                    routes(),
                    "tick",
                    "",
                    "",
                    "tick",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "anonymous",
                    ""
                ]),
                key([
                    "mcp",
                    routes(),
                    "tick",
                    "",
                    "/mcp",
                    "",
                    "",
                    "tick",
                    "",
                    "",
                    "",
                    "anonymous",
                    ""
                ]),
                key([
                    "graphql",
                    routes(),
                    "tick",
                    "",
                    "",
                    "tick",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "actor",
                    "ada"
                ]),
                key([
                    "graphql",
                    routes(),
                    "tick",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "",
                    "tick",
                    "anonymous",
                    ""
                ]),
            ],
        );
        let prefix = key([
            "ws",
            routes(),
            "tick",
            "",
            "/chat",
            "",
            "tick",
            "",
            "",
            "",
            "",
            "connection",
            "",
        ]);
        let boot = connection
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix("-7"))
            .unwrap_or_else(|| panic!("connection 7 under the guard's boot: {connection:?}"));
        assert_eq!(boot.len(), 32, "{boot}");
        assert!(
            boot.bytes()
                .all(|digit| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit)),
            "lowercase hex: {boot}",
        );
    }

    #[tokio::test]
    async fn a_connection_of_another_boot_is_another_bucket() {
        let store = Arc::new(InProcess::default());
        let boot = || {
            ThrottlerGuard::new(store.clone(), DEFAULT_THROTTLE, Encrypter::default())
                .expect("an in-process store needs no key")
        };
        let (one, other) = (boot(), boot());
        let message = Some(ServedAddress::event("tick").at("/chat"));
        let seven = Some(Peer::new(None, Some(7)));

        check_unit(&one, &MESSAGE, message, seven).await;
        check_unit(&one, &MESSAGE, message, seven).await;
        check_unit(&other, &MESSAGE, message, seven).await;

        let keys = store.0.lock();
        assert_eq!(keys[0], keys[1], "one connection, one bucket");
        assert_ne!(
            keys[0], keys[2],
            "connection 7 of another boot is another connection"
        );
    }

    #[tokio::test]
    async fn a_connection_keys_its_units_before_the_actor_it_carries() {
        let (store, guard) = recorded();
        let message = Some(ServedAddress::event("tick").at("/chat"));
        let seven = Some(Peer::new(None, Some(7)));

        check_unit(&guard, &MESSAGE, message, seven).await;
        as_actor("ada", check_unit(&guard, &MESSAGE, message, seven)).await;

        let keys = store.0.lock();
        assert_eq!(
            keys[1], keys[0],
            "an authenticated socket's unit counts in its connection's bucket"
        );
        assert!(keys[1].contains("\u{1f}connection\u{1f}"), "{:?}", keys[1]);
    }

    /// One client reconnecting leaves a refused bucket per connection: twice what a table
    /// holds puts every shard, which a key falls in by its hash, past its share.
    #[tokio::test]
    async fn connections_refused_past_the_store_s_capacity_cost_no_other_caller_its_bucket() {
        let once_an_hour = Throttle::new(1, Duration::from_secs(60 * 60));
        let guard = ThrottlerGuard::new(
            Arc::new(crate::InMemoryThrottlerStore::new()),
            once_an_hour,
            Encrypter::default(),
        )
        .expect("an in-process store needs no key");
        let message = Some(ServedAddress::event("tick").at("/chat"));

        assert!(login_from(&guard, "203.0.113.9").await.is_ok());
        assert!(
            login_from(&guard, "203.0.113.9").await.is_err(),
            "past its one request an hour"
        );
        let mut first_refused = 0;
        for number in 0..2 * crate::store::MAX_KEYS as u64 {
            let peer = Some(Peer::new(None, Some(number)));
            if unit_checked(&guard, &MESSAGE, message, peer).await.is_err() {
                first_refused += 1;
            }
            assert!(
                unit_checked(&guard, &MESSAGE, message, peer).await.is_err(),
                "connection {number} is past its one message an hour"
            );
        }
        assert!(
            login_from(&guard, "203.0.113.7").await.is_ok(),
            "a client's first request finds room, whatever connections were refused"
        );
        assert!(
            unit_checked(
                &guard,
                &FIELD,
                Some(ServedAddress::field("query", "tick")),
                None
            )
            .await
            .is_ok(),
            "so does the anonymous bucket of a field"
        );
        assert_eq!(
            first_refused, 0,
            "no connection's first message is refused for want of room"
        );
        assert!(
            login_from(&guard, "203.0.113.9").await.is_err(),
            "and the client refused before them is refused still"
        );
    }

    /// A store saying which of its two entries each hit came through.
    #[derive(Default)]
    struct ByEntry(parking_lot::Mutex<Vec<&'static str>>);

    #[async_trait]
    impl ThrottlerStore for ByEntry {
        async fn hit(
            &self,
            _key: &str,
            _limit: Throttle,
        ) -> Result<Decision, crate::ThrottlerStoreError> {
            self.0.lock().push("caller");
            Ok(Decision::allowed())
        }

        async fn __hit_for_connection(
            &self,
            _key: &str,
            _limit: Throttle,
        ) -> Result<Decision, crate::ThrottlerStoreError> {
            self.0.lock().push("connection");
            Ok(Decision::allowed())
        }

        fn in_process(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn a_connection_s_hit_is_handed_to_the_store_apart_and_no_other_caller_s_is() {
        let store = Arc::new(ByEntry::default());
        let guard = ThrottlerGuard::new(store.clone(), DEFAULT_THROTTLE, Encrypter::default())
            .expect("an in-process store needs no key");
        let message = Some(ServedAddress::event("tick").at("/chat"));
        let seven = Some(Peer::new(None, Some(7)));
        let field = Some(ServedAddress::field("query", "tick"));

        check_unit(&guard, &MESSAGE, message, seven).await;
        as_actor("ada", check_unit(&guard, &MESSAGE, message, seven)).await;
        check_unit(&guard, &FIELD, field, None).await;
        as_actor("ada", check_unit(&guard, &FIELD, field, None)).await;
        assert!(login_from(&guard, "203.0.113.7").await.is_ok());

        assert_eq!(
            *store.0.lock(),
            ["connection", "connection", "caller", "caller", "caller"],
            "a connection, an authenticated one, the anonymous bucket, an actor, a client"
        );
    }

    #[tokio::test]
    async fn a_connection_s_hit_reaches_a_store_outside_the_process_under_its_pseudonym() {
        let store = Arc::new(Recording::default());
        let guard = ThrottlerGuard::new(store.clone(), DEFAULT_THROTTLE, ring(7))
            .expect("a store outside the process boots with a key");
        let message = Some(ServedAddress::event("tick").at("/chat"));
        let seven = Some(Peer::new(None, Some(7)));

        check_unit(&guard, &MESSAGE, message, seven).await;

        let keys = store.0.lock();
        assert_eq!(keys.len(), 1, "{keys:?}");
        assert_eq!(keys[0].len(), 32, "{keys:?}");
        assert!(
            keys[0]
                .bytes()
                .all(|digit| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit)),
            "lowercase hex: {keys:?}",
        );
    }

    /// One unit's site, where its view says it is served, and its peer.
    type Hit = (
        &'static Handler,
        Option<ServedAddress<'static>>,
        Option<Peer>,
    );

    #[tokio::test]
    async fn units_a_view_tells_apart_never_share_a_bucket() {
        let field = |kind| Some(ServedAddress::field(kind, "tick"));
        let chat = Some(Peer::new(None, Some(7)));
        let pairs: [[Hit; 2]; 5] = [
            [
                (&FIELD, field("query"), None),
                (&MUTATION, field("mutation"), None),
            ],
            [
                (&TOOL, Some(ServedAddress::tool("tick").at("/mcp")), None),
                (&TOOL, Some(ServedAddress::prompt("tick").at("/mcp")), None),
            ],
            [
                (&TOOL, Some(ServedAddress::tool("tick").at("/mcp")), None),
                (
                    &TOOL,
                    Some(ServedAddress::tool("tick").at("/mcp/other")),
                    None,
                ),
            ],
            [
                (
                    &MESSAGE,
                    Some(ServedAddress::event("tick").at("/chat")),
                    chat,
                ),
                (
                    &MESSAGE,
                    Some(ServedAddress::event("tick").at("/admin")),
                    chat,
                ),
            ],
            [
                (&FIELD, field("query"), None),
                (&NESTED, field("query"), None),
            ],
        ];
        for (index, pair) in pairs.into_iter().enumerate() {
            let (store, guard) = recorded();
            for (site, served, peer) in pair {
                check_unit(&guard, site, served, peer).await;
            }
            let keys = store.0.lock();
            assert_ne!(keys[0], keys[1], "pair {index}");
        }
    }

    #[tokio::test]
    async fn two_hosts_of_one_ident_never_share_a_bucket() {
        let (store, guard) = recorded();

        check_unit(
            &guard,
            &FEATURE_POST,
            Some(ServedAddress::field("query", "post")),
            None,
        )
        .await;
        check_unit(
            &guard,
            &APP_POST,
            Some(ServedAddress::field("subscription", "post")),
            None,
        )
        .await;

        let keys = store.0.lock();
        assert_ne!(keys[0], keys[1], "{keys:?}");
    }

    #[tokio::test]
    async fn a_field_is_one_bucket_whatever_operation_resolves_it() {
        let (store, guard) = recorded();

        for kind in ["query", "mutation", "subscription"] {
            check_unit(
                &guard,
                &NESTED,
                Some(ServedAddress::field(kind, "tick")),
                None,
            )
            .await;
        }

        let keys = store.0.lock();
        assert_eq!(keys[0], keys[1]);
        assert_eq!(keys[0], keys[2]);
    }

    #[tokio::test]
    async fn an_actor_never_shares_the_anonymous_bucket_whatever_its_id() {
        let (store, guard) = recorded();
        let field = Some(ServedAddress::field("query", "tick"));

        check_unit(&guard, &FIELD, field, None).await;
        // No actor is named `""`: the actor slot refuses an empty id.
        for actor in ["<anonymous>", "anonymous"] {
            as_actor(actor, check_unit(&guard, &FIELD, field, None)).await;
        }

        let keys = store.0.lock();
        let (anonymous, actors) = keys.split_first().expect("three hits");
        for actor in actors {
            assert_ne!(actor, anonymous, "{keys:?}");
        }
    }

    #[tokio::test]
    async fn a_request_no_route_matched_is_keyed_on_no_path() {
        let (store, guard) = recorded();
        let from = |path: &'static str| {
            Request::builder()
                .uri(nest_rs_http::Uri::from_static(path))
                .peer_addr("203.0.113.7:54321".parse().expect("test literal"))
                .finish()
        };

        for (site, path) in [(&LOGIN, "/a"), (&LOGIN, "/b"), (&MOUNT, "/c")] {
            check_request(
                site,
                [("ThrottlerGuard", &guard as &dyn Guard)],
                &mut from(path),
            )
            .await
            .unwrap_or_else(|denial| panic!("a hit under the limit is allowed: {denial:?}"));
        }

        let login = key([
            "http",
            routes(),
            "login",
            "GET",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "client",
            "203.0.113.7/32",
        ]);
        let mount = key([
            "http",
            routes(),
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "client",
            "203.0.113.7/32",
        ]);
        assert_eq!(*store.0.lock(), [login.clone(), login, mount]);
    }

    #[tokio::test]
    async fn a_client_address_never_reaches_a_store_outside_the_process() {
        let store = Arc::new(Recording::default());
        for (peer, key) in [
            ("203.0.113.7", 7),
            ("203.0.113.7", 7),
            ("203.0.113.8", 7),
            ("203.0.113.7", 8),
        ] {
            let guard = ThrottlerGuard::new(store.clone(), DEFAULT_THROTTLE, ring(key))
                .expect("a store outside the process boots with a key");
            check_request(
                &LOGIN,
                [("ThrottlerGuard", &guard as &dyn Guard)],
                &mut from_peer(peer),
            )
            .await
            .unwrap_or_else(|denial| panic!("a hit under the limit is allowed: {denial:?}"));
        }
        let keys = store.0.lock();
        assert_eq!(keys.len(), 4, "{keys:?}");
        assert!(
            keys.iter()
                .all(|key| !key.contains("203.0.113") && !key.contains('/')),
            "{keys:?}"
        );
        assert_eq!(keys[0], keys[1], "one client, one bucket on every replica");
        assert_ne!(keys[0], keys[2], "two clients, two buckets");
        assert_ne!(
            keys[0], keys[3],
            "one client counts apart under another key"
        );
    }

    /// A store keeping its counters in this process, past its limit at once.
    struct Exhausted;

    #[async_trait]
    impl ThrottlerStore for Exhausted {
        async fn hit(
            &self,
            _key: &str,
            _limit: Throttle,
        ) -> Result<Decision, crate::ThrottlerStoreError> {
            Ok(Decision::denied(std::time::Duration::from_secs(1)))
        }

        fn in_process(&self) -> bool {
            true
        }
    }

    /// A refusal is a `429` on every route, `#[public]` or not — past the
    /// limit, or for a hit the store could not count — and so is all the
    /// guard declares.
    #[tokio::test]
    async fn it_declares_the_rate_limit_it_refuses_with_on_every_route() {
        let guard =
            ThrottlerGuard::new(Arc::new(Exhausted), DEFAULT_THROTTLE, Encrypter::default())
                .expect("an in-process store needs no key");
        assert_eq!(guard.denial_statuses(true), [429]);
        assert_eq!(guard.denial_statuses(false), [429]);

        let denial = check_request(
            &LOGIN,
            [("ThrottlerGuard", &guard as &dyn Guard)],
            &mut from_peer("203.0.113.7"),
        )
        .await
        .expect_err("past its limit");
        assert_eq!(denial.http_status(), 429);
    }

    /// The line names the template the router matched; a request it matched
    /// nothing for names no route, its path being the client's.
    #[tokio::test]
    async fn a_refusal_names_no_path_the_router_did_not_match() {
        let logs = nest_rs_testing::LogCapture::install();
        let guard =
            ThrottlerGuard::new(Arc::new(Exhausted), DEFAULT_THROTTLE, Encrypter::default())
                .expect("an in-process store needs no key");
        let mut request = Request::builder()
            .uri(nest_rs_http::Uri::from_static("/marked/path"))
            .finish();

        check_request(
            &LOGIN,
            [("ThrottlerGuard", &guard as &dyn Guard)],
            &mut request,
        )
        .await
        .expect_err("past its limit");

        let line = logs.expect_one(crate::TARGET, "guard denied the request");
        for (field, value) in &line.fields {
            assert!(!value.contains("marked"), "{field} = {value}");
        }
        assert_eq!(
            line.field("reason").as_deref(),
            Some(reason::LIMIT_EXCEEDED)
        );
        assert_eq!(line.field("method").as_deref(), Some(LOGIN.method()));
        assert_eq!(line.field("verb").as_deref(), Some("GET"));
    }

    #[test]
    fn a_random_source_giving_no_bytes_fails_the_boot() {
        let Err(refused) = boot_id(|_| Err(aws_lc_rs::error::Unspecified)) else {
            panic!("a boot with no random bytes must not mint a constant id");
        };
        assert!(
            refused.to_string().contains("random source gave no bytes"),
            "{refused:#}"
        );
    }

    #[test]
    fn a_store_outside_the_process_without_a_key_is_refused() {
        let Err(refused) = ThrottlerGuard::new(
            Arc::new(Recording::default()),
            DEFAULT_THROTTLE,
            Encrypter::default(),
        ) else {
            panic!("a store outside the process must not run without a key");
        };
        let said = format!("{refused:#}");
        assert!(
            said.contains(&nest_rs_config::var_name("encryption", "KEY"))
                && said.contains("Recording"),
            "{said}"
        );
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("test literal is an IP")
    }

    // The resolution itself, spoofing cases included, is tested with
    // `nest_rs_http::ClientOrigin`; here only its mapping onto a bucket.
    #[test]
    fn every_resolved_address_gets_its_own_bucket() {
        let addr = ip("203.0.113.50");
        assert_eq!(
            ClientId::from(ClientOrigin::Peer(addr)).to_string(),
            "203.0.113.50/32"
        );
        assert_eq!(
            ClientId::from(ClientOrigin::Forwarded(addr)).to_string(),
            "203.0.113.50/32",
            "a hop a trusted proxy forwarded keys the same as a direct peer",
        );
    }

    #[test]
    fn ipv6_keys_on_its_64_and_ipv4_on_its_address() {
        let id = |addr: &str| ClientId::from(ClientOrigin::Peer(ip(addr))).to_string();
        assert_eq!(id("2001:db8:1:2::1"), "2001:db8:1:2::/64");
        assert_eq!(
            id("2001:db8:1:2::1"),
            id("2001:db8:1:2:ffff:ffff:ffff:fffe")
        );
        assert_ne!(id("2001:db8:1:2::1"), id("2001:db8:1:3::1"));
        assert_eq!(id("::ffff:203.0.113.7"), id("203.0.113.7"));
        assert_ne!(id("203.0.113.7"), id("203.0.113.8"));
    }

    #[test]
    fn a_trusted_proxy_that_forwards_nothing_keys_on_the_proxy() {
        let proxy = ip("10.0.0.1");
        assert_eq!(
            ClientId::from(ClientOrigin::TrustedProxy(proxy)).to_string(),
            "10.0.0.1/32",
        );
    }

    #[test]
    fn no_peer_address_falls_back_to_a_named_global_bucket() {
        assert_eq!(ClientId::from(ClientOrigin::Unknown).to_string(), "global");
    }

    /// Deduped once per process, which nextest's process per test makes safe to
    /// assert on.
    #[test]
    fn a_degraded_keying_is_reported_once_with_its_remedy() {
        let logs = nest_rs_testing::LogCapture::install();
        assert_eq!(
            ClientId::from(ClientOrigin::Unknown).to_string(),
            ClientId::Shared.to_string(),
        );

        let event = logs.expect_one(
            crate::TARGET,
            "rate-limit keying degraded to a shared bucket",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("reason").as_deref(), Some("no_peer_address"));
        assert!(
            event
                .field("detail")
                .is_some_and(|d| d.contains("shares one rate-limit bucket")),
            "the remedy is the point of the line, got {:?}",
            event.fields,
        );

        #[expect(
            clippy::let_underscore_must_use,
            reason = "the call is made for the line it would emit a second time"
        )]
        let _ = ClientId::from(ClientOrigin::Unknown);
        assert_eq!(
            logs.find(
                crate::TARGET,
                "rate-limit keying degraded to a shared bucket",
            )
            .len(),
            1,
            "reported once per process, per reason",
        );
    }
}
