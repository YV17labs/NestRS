//! Driving a GraphQL **subscription** over graphql-transport-ws.
//!
//! The driver speaks `graphql-transport-ws` alone (async-graphql's
//! `WebSocketProtocols::GraphQLWS`, which reads backwards), not the legacy
//! `subscriptions-transport-ws`.
//!
//! No socket is bound: the mount's own protocol engine
//! ([`async_graphql::http::WebSocket`]) runs over a channel. The upgrade itself
//! — its guards, its lifetime ceiling, the protocol negotiation,
//! `GraphqlConfig::max_connection` — needs a real socket and an app's e2e suite;
//! what its guards would attach, the caller's `Ability` among them, a test
//! attaches itself ([`attach`](crate::graphql::GraphqlSocketBuilder::attach)).
//!
//! ```
//! # use nest_rs_core::module;
//! # use nest_rs_graphql::async_graphql::{Context, SimpleObject};
//! # use nest_rs_graphql::async_graphql::futures_util::stream::{self, Stream};
//! # use nest_rs_graphql::{GraphqlModule, operations, resolver};
//! # use nest_rs_testing::TestApp;
//! #
//! # #[derive(SimpleObject)]
//! # struct Post {
//! #     id: i32,
//! # }
//! #
//! # struct Viewer(i32);
//! #
//! # #[resolver]
//! # struct PostsResolver;
//! #
//! # #[operations]
//! # impl PostsResolver {
//! #     #[query]
//! #     #[public]
//! #     async fn post_count(&self) -> i32 {
//! #         1
//! #     }
//! #
//! #     #[subscription]
//! #     #[public]
//! #     fn post_published(&self, ctx: &Context<'_>) -> impl Stream<Item = Post> {
//! #         stream::iter([Post { id: ctx.data_unchecked::<Viewer>().0 }])
//! #     }
//! # }
//! #
//! # #[module(imports = [GraphqlModule], providers = [PostsResolver])]
//! # struct AppModule;
//! #
//! # #[nest_rs_core::main]
//! # async fn main() -> anyhow::Result<()> {
//! # let app = TestApp::for_module::<AppModule>().await?;
//! let mut socket = app.graphql_socket().data(Viewer(7)).open();
//! socket.connect().await;
//! socket.subscribe("1", "subscription { postPublished { id } }");
//! let item = socket.next_item("1").await.expect("an item");
//! assert_eq!(item["data"]["postPublished"]["id"], 7);
//! # Ok(())
//! # }
//! ```

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_graphql::Data;
use async_graphql::futures_util::FutureExt;
use async_graphql::futures_util::stream::{Stream, StreamExt};
use async_graphql::http::WsMessage;
use nest_rs_core::__private::{Pending, install_pending};
use nest_rs_core::{AmbientValue, Container, Continuation, RequestContinuation};
use nest_rs_graphql::GraphqlConfig;
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// How long [`GraphqlSocket::next_message`] waits before reporting silence: a
/// guard against a hang, wide of any stall, since a test asserting silence names
/// its own bound ([`next_message_within`](GraphqlSocket::next_message_within)).
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

/// Builds a [`GraphqlSocket`] against an app's composed schema.
pub struct GraphqlSocketBuilder {
    container: Container,
    data: Data,
    attached: Pending,
}

impl GraphqlSocketBuilder {
    pub(crate) fn new(container: Container) -> Self {
        Self {
            container,
            data: Data::default(),
            attached: Pending::default(),
        }
    }

    /// Attach `value` as the guards at a real upgrade would — a principal:
    /// ambient for every operation the socket runs when its type crosses into
    /// a connection, and forwarded into the connection's context by the app's
    /// seeds. The caller's ability goes through `ability`, under the `authz`
    /// feature.
    #[must_use]
    pub fn attach<T: AmbientValue>(mut self, value: Arc<T>) -> Self {
        self.attached.attach(value);
        self
    }

    /// Subscribe as a caller granted `ability`, as the ability guard at a
    /// real upgrade attaches it: every operation's class gate reads it, and
    /// each wire row an item carries is judged under it. It stands for that
    /// guard's policy alone: a guard naming another decides for the principal
    /// [`attach`](Self::attach) gives.
    #[cfg(feature = "authz")]
    #[must_use]
    pub fn ability(self, ability: Arc<nest_rs_authz::Ability>) -> Self {
        use nest_rs_authz::__private::AmbientAbility;

        let policies = request_policy(&self.container).into_iter().collect();
        self.attach(Arc::new(AmbientAbility::under(ability, policies)))
    }

    /// Put `value` in the connection's context, beside what the app's seeds
    /// forward; a value the guards would attach goes through
    /// [`attach`](Self::attach).
    #[must_use]
    pub fn data<T: Send + Sync + 'static>(mut self, value: T) -> Self {
        self.data.insert(value);
        self
    }

    /// Open the connection, over the schema composed from the app's container
    /// and its resolved [`GraphqlConfig`].
    pub fn open(self) -> GraphqlSocket {
        let config = self
            .container
            .get::<GraphqlConfig>()
            .map_or_default(|config| (*config).clone());
        let (data, carried) = upgraded(&self.container, self.attached, self.data);
        let executor = nest_rs_graphql::__private::compose_schema(self.container, &config)
            .expect("a test app's boot sealed its reachability set");
        let (to_server, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let client = tokio_stream_from(rx);
        let from_server = async_graphql::http::WebSocket::new(
            executor,
            client,
            async_graphql::http::WebSocketProtocols::GraphQLWS,
        )
        .connection_data(data);
        GraphqlSocket {
            to_server,
            from_server: Box::pin(from_server),
            carried,
        }
    }
}

/// The policy of the last guard naming one in the chain `GET /graphql` composes, read off that
/// chain and not off a run; none where no guard of it names one.
#[cfg(feature = "authz")]
fn request_policy(container: &Container) -> Option<std::any::TypeId> {
    nest_rs_http::__private::carried_request_chain::<nest_rs_graphql::GraphqlView>(
        container,
        "GET /graphql",
    )
    .expect("a test app's boot resolved its request's guards")
    .iter()
    .rev()
    .find_map(|guard| guard.layer.__policy())
}

/// What an upgrade whose guards attached `attached` hands its socket: `data`
/// with what the app's connection seeds forward from them, and what of them
/// crosses into the connection.
fn upgraded(
    container: &Container,
    attached: Pending,
    data: Data,
) -> (Data, Option<RequestContinuation>) {
    let upgrade = nest_rs_http::Request::builder().finish();
    // The seeds are synchronous, so the install completes on its first poll.
    install_pending(attached, async {
        (
            nest_rs_graphql::__private::connection_data(container, &upgrade, data)
                .expect("a test app's boot sealed its reachability set"),
            RequestContinuation::capture(Continuation::Connection),
        )
    })
    .now_or_never()
    .expect("a context seed runs without awaiting")
}

fn tokio_stream_from(
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
) -> impl Stream<Item = Vec<u8>> + Send + 'static {
    async_graphql::futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|message| (message, rx))
    })
}

/// What one read off a graphql-transport-ws connection found.
///
/// Only [`Silent`](Self::Silent), never [`Ended`](Self::Ended), proves the
/// server chose to say nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphqlEvent {
    /// A protocol message.
    Message(Value),
    /// The server closed, with the protocol close code and its reason.
    Closed(u16, String),
    /// Nothing arrived within the budget, and the connection is still open.
    Silent,
    /// The message stream ended with no close frame — over a real socket,
    /// RFC 6455 §7.4.1's **1006 Abnormal Closure**.
    Ended,
}

/// Why a connection attempt did not reach `connection_ack`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphqlRefusal {
    /// The server closed instead of acknowledging — the code says why.
    Closed(u16, String),
    /// The server answered a message that was not `connection_ack`.
    Message(Value),
    /// The server said nothing at all, and the connection is still open.
    Silent,
    /// The engine dropped the connection without answering.
    Ended,
}

/// One graphql-transport-ws connection, driven message by message.
pub struct GraphqlSocket {
    to_server: mpsc::UnboundedSender<Vec<u8>>,
    from_server: Pin<Box<dyn Stream<Item = WsMessage> + Send>>,
    /// Installed while the engine runs, as a real socket carries its
    /// upgrade's.
    carried: Option<RequestContinuation>,
}

impl GraphqlSocket {
    /// Send `connection_init` and await `connection_ack`, panicking on any
    /// other answer; [`try_connect`](Self::try_connect) asserts a refusal.
    pub async fn connect(&mut self) {
        if let Err(refusal) = self.try_connect().await {
            panic!("the server refused the connection: {refusal:?}");
        }
    }

    /// [`connect`](Self::connect), reporting a refused connection instead of
    /// panicking.
    ///
    /// graphql-transport-ws refuses with a close code: **4400** invalid message,
    /// **4401** unauthorized (an operation before the ack), **4403** forbidden,
    /// **4408** init timeout, **4409** duplicate subscriber id, **4429** too
    /// many init requests.
    pub async fn try_connect(&mut self) -> Result<(), GraphqlRefusal> {
        self.send(json!({ "type": "connection_init" }));
        match self.next_event().await {
            GraphqlEvent::Message(ack) if ack["type"] == "connection_ack" => Ok(()),
            GraphqlEvent::Message(other) => Err(GraphqlRefusal::Message(other)),
            GraphqlEvent::Closed(code, reason) => Err(GraphqlRefusal::Closed(code, reason)),
            GraphqlEvent::Silent => Err(GraphqlRefusal::Silent),
            GraphqlEvent::Ended => Err(GraphqlRefusal::Ended),
        }
    }

    /// Start operation `id`.
    pub fn subscribe(&mut self, id: &str, query: &str) {
        self.send(json!({
            "id": id,
            "type": "subscribe",
            "payload": { "query": query },
        }));
    }

    /// Stop operation `id`.
    pub fn stop(&mut self, id: &str) {
        self.send(json!({ "id": id, "type": "complete" }));
    }

    /// The next server message, whatever its type. `None` on silence (after
    /// `DEFAULT_TIMEOUT`) or once the connection is closed.
    pub async fn next_message(&mut self) -> Option<Value> {
        self.next_message_within(DEFAULT_TIMEOUT).await
    }

    /// [`next_message`](Self::next_message) with an explicit budget.
    pub async fn next_message_within(&mut self, within: Duration) -> Option<Value> {
        match self.next_event_within(within).await {
            GraphqlEvent::Message(message) => Some(message),
            GraphqlEvent::Closed(..) | GraphqlEvent::Silent | GraphqlEvent::Ended => None,
        }
    }

    /// The next server event, keeping the close code
    /// [`next_message`](Self::next_message) discards.
    pub async fn next_event(&mut self) -> GraphqlEvent {
        self.next_event_within(DEFAULT_TIMEOUT).await
    }

    /// [`next_event`](Self::next_event) with an explicit budget.
    pub async fn next_event_within(&mut self, within: Duration) -> GraphqlEvent {
        let carried = self.carried.clone();
        let next = self.from_server.next();
        let next = async move {
            match carried {
                Some(carried) => carried.scope(next).await,
                None => next.await,
            }
        };
        let Ok(next) = tokio::time::timeout(within, next).await else {
            return GraphqlEvent::Silent;
        };
        match next {
            Some(WsMessage::Text(text)) => GraphqlEvent::Message(
                serde_json::from_str(&text).expect("a graphql-transport-ws message is JSON"),
            ),
            Some(WsMessage::Close(code, reason)) => GraphqlEvent::Closed(code, reason),
            None => GraphqlEvent::Ended,
        }
    }

    /// The next `next` payload for operation `id`; an `error` or `complete` for
    /// that id ends the wait and is returned as-is.
    pub async fn next_item(&mut self, id: &str) -> Option<Value> {
        self.next_item_within(id, DEFAULT_TIMEOUT).await
    }

    /// [`next_item`](Self::next_item) with an explicit budget.
    pub async fn next_item_within(&mut self, id: &str, within: Duration) -> Option<Value> {
        while let Some(message) = self.next_message_within(within).await {
            if message["id"] != id {
                continue;
            }
            match message["type"].as_str() {
                Some("next") => return Some(message["payload"].clone()),
                Some("error") | Some("complete") => return Some(message),
                _ => continue,
            }
        }
        None
    }

    fn send(&mut self, message: Value) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a send after the engine ended surfaces as GraphqlEvent::Ended on the next read"
        )]
        let _ = self.to_server.send(message.to_string().into_bytes());
    }
}
