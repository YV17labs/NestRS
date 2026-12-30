//! What a request carries on speaks its language: an operation, a message of the socket
//! it opened, the stream it answers with, a listener of what it emitted.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures_util::stream;
use nest_rs::events::{EventBus, EventsModule, listeners};
use nest_rs::graphql::{DataLoader, dataloader};
use nest_rs::http::{SseEvent, SseStream};
use nest_rs::mcp::{McpAccess, McpError, McpModule, mcp, tools};
use nest_rs::prelude::*;
use nest_rs::testing::TestApp;
use nest_rs::testing::mcp::{open_session, post_message_with, result};
use serde_json::json;

const FRENCH: (&str, &str) = ("accept-language", "fr");

#[resolver]
struct GreetingResolver;

#[operations]
impl GreetingResolver {
    #[query]
    #[public]
    async fn greeting(&self) -> String {
        t!("orders.greeting").to_owned()
    }
}

/// Says a sentence for many fields at once, on a task of its own.
#[injectable]
#[derive(Default)]
struct Greetings;

#[dataloader]
impl Greetings {
    async fn by_name(&self, names: &[String]) -> HashMap<String, String> {
        let said = names
            .iter()
            .map(|name| (name.clone(), t!("orders.greeting").to_owned()));
        said.collect()
    }
}

#[resolver]
struct LoadedResolver;

#[operations]
impl LoadedResolver {
    #[query]
    #[public]
    async fn loaded(&self, name: String, loader: &DataLoader<GreetingsByName>) -> String {
        let Ok(found) = loader.load_one(name).await;
        found.unwrap_or_default()
    }
}

#[gateway(path = "/ws")]
struct GreetingGateway;

#[messages]
impl GreetingGateway {
    #[subscribe_message("greet")]
    #[public]
    async fn greet(&self) -> &'static str {
        t!("orders.greeting")
    }
}

#[mcp(path = "/mcp")]
#[derive(Clone, Default)]
struct GreetingTool;

#[tools]
impl GreetingTool {
    /// Greet the reader.
    #[tool]
    #[public]
    async fn greet(&self) -> Result<String, McpError> {
        Ok(t!("orders.greeting").to_owned())
    }
}

#[derive(Clone)]
struct GreetedEvent;

#[injectable]
#[derive(Default)]
struct GreetedListener {
    said: Mutex<Vec<&'static str>>,
}

#[listeners]
impl GreetedListener {
    #[on_event]
    async fn greeted(&self, _event: GreetedEvent) {
        self.said.lock().unwrap().push(t!("orders.greeting"));
    }
}

#[controller(path = "/")]
struct GreetingController {
    #[inject]
    events: Arc<EventBus>,
}

#[routes]
impl GreetingController {
    /// Says each event as it leaves, once the answer's head has.
    #[sse("/stream")]
    #[public]
    async fn stream(&self) -> SseStream {
        SseStream::new(stream::once(async {
            SseEvent::message(t!("orders.greeting"))
        }))
    }

    #[post("/emit")]
    #[public]
    async fn emit(&self) {
        self.events.emit(GreetedEvent).await;
    }
}

#[module(imports = [EventsModule, McpModule::for_root(McpAccess::Public)], providers = [
    GreetingController, GreetingResolver, Greetings, LoadedResolver, GreetingGateway, GreetingTool, GreetedListener,
])]
struct GreetingModule;

async fn app() -> TestApp {
    TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots")
}

#[tokio::test]
async fn an_operation_speaks_its_requests_language() {
    let app = app().await;
    let asked = app.http().post("/graphql").header(FRENCH.0, FRENCH.1);
    let resp = asked
        .body_json(&json!({ "query": "{ greeting }" }))
        .send()
        .await;
    resp.assert_header("content-language", "fr");
    resp.assert_json(json!({ "data": { "greeting": "Bonjour." } }))
        .await;
}

/// The answer waits on the batch, so it says what the batch read.
#[tokio::test]
async fn an_answer_whose_batch_alone_said_a_sentence_names_its_language() {
    let app = app().await;
    let asked = app.http().post("/graphql").header(FRENCH.0, FRENCH.1);
    let query = json!({ "query": r#"{ loaded(name: "ada") }"# });
    let resp = asked.body_json(&query).send().await;
    resp.assert_header("content-language", "fr");
    resp.assert_header("vary", "accept-language");
    resp.assert_json(json!({ "data": { "loaded": "Bonjour." } }))
        .await;
}

#[tokio::test]
async fn a_message_speaks_the_language_its_socket_was_opened_in() {
    let app = TestApp::builder()
        .module::<GreetingModule>()
        .build_ws()
        .await
        .expect("boots");
    let mut socket = app.socket("/ws").header(FRENCH.0, FRENCH.1).connect().await;
    for _ in 0..2 {
        socket.send("greet", json!(null)).await;
        assert_eq!(socket.next_envelope().await["data"], "Bonjour.");
    }
    app.close().await;
}

#[tokio::test]
async fn a_tool_speaks_its_requests_language() {
    let app = app().await;
    let session = open_session(app.http(), "/mcp", None).await;
    let call = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "greet", "arguments": {} },
    });
    let resp = post_message_with(app.http(), "/mcp", Some(&session), None, &[FRENCH], &call).await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert_eq!(result(&body)["result"]["content"][0]["text"], "Bonjour.");
}

#[tokio::test]
async fn a_stream_speaks_its_requests_language_past_its_head() {
    let resp = app()
        .await
        .http()
        .get("/stream")
        .header(FRENCH.0, FRENCH.1)
        .send()
        .await;
    resp.assert_header_is_not_exist("content-language");
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert!(body.contains("data: Bonjour."), "{body}");
}

#[tokio::test]
async fn a_listener_speaks_the_emitters_language() {
    let app = app().await;
    let emitted = app
        .http()
        .post("/emit")
        .header(FRENCH.0, FRENCH.1)
        .send()
        .await;
    emitted.assert_status_is_ok();
    let listener = app.container().get::<GreetedListener>().expect("provided");
    app.close().await;
    assert_eq!(*listener.said.lock().unwrap(), ["Bonjour."]);
}
