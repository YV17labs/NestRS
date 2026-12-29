//! What the framework refuses a caller with is said in the reader's language, on every
//! edge, and what a program or an operator reads stays in English.

use std::io;

use nest_rs::authn::{AuthError, AuthnGuard, Strategy};
use nest_rs::core::{Problem, UnitContext, code};
use nest_rs::guards::{Denial, Guard, GuardFor};
use nest_rs::http::{HttpView, Json, Path, Request};
use nest_rs::i18n::t;
use nest_rs::mcp::{McpAccess, McpError, McpModule, McpView, mcp, tools};
use nest_rs::pipes::{ParseArray, Piped};
use nest_rs::prelude::*;
use nest_rs::testing::mcp::{open_session, post_message_with, result};
use nest_rs::testing::ws::WsApp;
use nest_rs::testing::{LogCapture, TestApp};
use nest_rs::ws::WsView;
use serde_json::{Value, json};

const FRENCH: (&str, &str) = ("accept-language", "fr");

/// Refuses everyone, in the framework's own words, for a cause worth a line.
#[injectable]
#[derive(nest_rs::core::Layer)]
struct ShutGuard;

#[async_trait]
impl Guard for ShutGuard {
    async fn check(&self, _: &mut UnitContext<'_>) -> Result<(), Denial> {
        let cause = io::Error::other("the store closed the door");
        Err(Denial::forbidden("forbidden").with_source(cause))
    }
}

impl GuardFor<HttpView> for ShutGuard {}
impl GuardFor<WsView> for ShutGuard {}
impl GuardFor<McpView> for ShutGuard {}

/// Refuses everyone in the app's words.
#[injectable]
#[derive(nest_rs::core::Layer)]
struct ClosedGuard;

#[async_trait]
impl Guard for ClosedGuard {
    async fn check(&self, _: &mut UnitContext<'_>) -> Result<(), Denial> {
        let cause = io::Error::other("closed for the night");
        Err(Denial::forbidden(t!("orders.closed")).with_source(cause))
    }
}

impl GuardFor<HttpView> for ClosedGuard {}

/// Reads any credential as one that does not verify.
#[injectable]
#[derive(Default)]
struct ForgedStrategy;

#[derive(Clone, nest_rs::authn::PrincipalIdentity)]
struct Nobody {
    #[principal(actor)]
    id: &'static str,
}

#[async_trait]
impl Strategy for ForgedStrategy {
    type Principal = Nobody;

    async fn authenticate(&self, _: &mut Request) -> Result<Nobody, AuthError> {
        Err(AuthError::InvalidToken)
    }
}

#[controller(path = "/")]
struct RefusalController;

#[routes]
impl RefusalController {
    #[get("/shut")]
    #[public]
    #[use_guards(ShutGuard)]
    async fn shut(&self) {}

    #[get("/closed")]
    #[public]
    #[use_guards(ClosedGuard)]
    async fn closed(&self) {}

    #[get("/forged")]
    #[use_guards(AuthnGuard<ForgedStrategy>)]
    async fn forged(&self) {}

    /// A strategy's refusal a handler returns: its challenge alone says why.
    #[get("/returned")]
    #[public]
    async fn returned(&self) -> Result<Json<()>, AuthError> {
        Err(AuthError::InvalidToken)
    }

    #[get("/ids/{ids}")]
    #[public]
    async fn ids(&self, Piped(ids): Piped<ParseArray<u64>, Path<String>>) -> Json<Vec<u64>> {
        Json(ids)
    }

    /// A sentence of the app's no language of the framework's holds.
    #[get("/taken")]
    #[public]
    async fn taken(&self) -> Result<Json<()>, Problem> {
        Err(Problem::new(409, code::CONFLICT).with_detail("already taken"))
    }
}

#[resolver]
struct RefusalResolver;

#[operations]
impl RefusalResolver {
    #[query]
    #[public]
    async fn gone(&self) -> Result<bool, Problem> {
        Err(Problem::new(404, code::NOT_FOUND))
    }

    #[query]
    #[public]
    async fn broken(&self) -> Result<bool, Problem> {
        Err(Problem::new(500, code::INTERNAL).with_detail("disk full"))
    }
}

#[gateway(path = "/ws")]
struct RefusalGateway;

#[messages]
impl RefusalGateway {
    #[subscribe_message("shut")]
    #[public]
    #[use_guards(ShutGuard)]
    async fn shut(&self) {}

    #[subscribe_message("ids")]
    #[public]
    async fn ids(&self, Piped(ids): Piped<ParseArray<u64>>) -> usize {
        ids.len()
    }
}

#[mcp(path = "/mcp")]
#[derive(Clone, Default)]
struct RefusalTool;

#[tools]
impl RefusalTool {
    /// Refused.
    #[tool]
    #[public]
    #[use_guards(ShutGuard)]
    async fn shut(&self) -> Result<String, McpError> {
        Ok(String::new())
    }
}

#[module(imports = [McpModule::for_root(McpAccess::Public)], providers = [
    ShutGuard, ClosedGuard, ForgedStrategy, AuthnGuard<ForgedStrategy>,
    RefusalController, RefusalResolver, RefusalGateway, RefusalTool,
])]
struct RefusalModule;

async fn app() -> TestApp {
    TestApp::for_module::<RefusalModule>().await.expect("boots")
}

async fn sockets() -> WsApp {
    let app = TestApp::builder().module::<RefusalModule>();
    app.build_ws().await.expect("boots")
}

/// The detail of what `path` answers a French reader, and its challenge.
async fn detail(app: &TestApp, path: &str) -> (String, String) {
    let asked = app.http().get(path).header(FRENCH.0, FRENCH.1);
    let mut resp = asked.send().await;
    resp.assert_header("content-language", "fr");
    let challenge = resp.0.headers_mut().remove("www-authenticate");
    let challenge = challenge.map(|value| value.to_str().unwrap().to_owned());
    let body = resp.0.into_body().into_string().await.expect("a body");
    (detail_of(&body), challenge.unwrap_or_default())
}

/// A problem document's detail, or the text of an answer that is none.
fn detail_of(body: &str) -> String {
    let document: Value = serde_json::from_str(body).unwrap_or(json!({ "detail": body }));
    document["detail"]
        .as_str()
        .unwrap_or_else(|| panic!("no detail: {body}"))
        .to_owned()
}

#[tokio::test]
async fn a_route_refuses_in_its_readers_language_and_challenges_in_english() {
    let app = app().await;
    for (path, said, challenge) in [
        ("/shut", "accès refusé", ""),
        ("/closed", "La boutique est fermée.", ""),
        (
            "/forged",
            "jeton invalide",
            r#"Bearer error="invalid_token""#,
        ),
        (
            "/ids/1,no",
            "l’élément 2 doit être une valeur u64 valide",
            "",
        ),
    ] {
        let expected = (said.to_owned(), challenge.to_owned());
        assert_eq!(detail(&app, path).await, expected, "{path}");
    }
}

/// RFC 6750 §3 admits ASCII alone there, and a client's code reads it.
#[tokio::test]
async fn a_challenge_describes_its_error_in_english() {
    let app = app().await;
    let asked = app.http().get("/returned").header(FRENCH.0, FRENCH.1);
    asked.send().await.assert_header(
        "www-authenticate",
        r#"Bearer error="invalid_token", error_description="invalid token""#,
    );
}

#[tokio::test]
async fn a_reader_of_no_language_of_the_frameworks_reads_english() {
    let app = app().await;
    let resp = app.http().get("/shut").header(FRENCH.0, "pl").send().await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert_eq!(detail_of(&body), "forbidden");
}

#[tokio::test]
async fn an_apps_own_untranslated_sentence_is_left_as_it_is_and_names_no_language() {
    let app = app().await;
    let asked = app.http().get("/taken").header(FRENCH.0, FRENCH.1);
    let resp = asked.send().await;
    resp.assert_header_is_not_exist("content-language");
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert_eq!(detail_of(&body), "already taken");
}

#[tokio::test]
async fn an_operation_fails_in_its_readers_language() {
    let app = app().await;
    for (language, field, said) in [
        ("fr", "gone", "introuvable"),
        ("fr", "broken", "erreur interne"),
        // Worded by this crate's own files.
        ("fr-CA", "gone", "pas trouvé"),
        ("pl", "gone", "nie znaleziono"),
        ("pl", "broken", "internal error"),
    ] {
        let asked = app.http().post("/graphql").header(FRENCH.0, language);
        let query = json!({ "query": format!("{{ {field} }}") });
        let resp = asked.body_json(&query).send().await;
        let body = resp.0.into_body().into_string().await.expect("a body");
        let body: Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body["errors"][0]["message"], said, "{body}");
    }
}

#[tokio::test]
async fn a_message_is_refused_in_its_readers_language() {
    let app = sockets().await;
    let mut socket = app.socket("/ws").header(FRENCH.0, FRENCH.1).connect().await;
    for (event, data, said) in [
        ("shut", json!(null), "accès refusé"),
        (
            "ids",
            json!("1,no"),
            "payload invalide pour `ids` : l’élément 2 doit être une valeur u64 valide",
        ),
    ] {
        socket.send(event, data).await;
        assert_eq!(socket.next_envelope().await["data"]["error"], said);
    }
    app.close().await;
}

#[tokio::test]
async fn a_tool_is_refused_in_its_readers_language() {
    let app = app().await;
    let session = open_session(app.http(), "/mcp", None).await;
    let call = json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "shut", "arguments": {} },
    });
    let resp = post_message_with(app.http(), "/mcp", Some(&session), None, &[FRENCH], &call).await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    assert_eq!(result(&body)["error"]["message"], "accès refusé");
}

/// A line is the operator's: English, whoever was answered.
#[tokio::test]
async fn no_line_holds_a_sentence_in_the_readers_language() {
    let logs = LogCapture::install();
    let routes = app().await;
    for path in ["/shut", "/closed", "/forged", "/ids/1,no"] {
        detail(&routes, path).await;
    }
    let app = sockets().await;
    let mut socket = app.socket("/ws").header(FRENCH.0, FRENCH.1).connect().await;
    socket.send("ids", json!("1,no")).await;
    socket.next_envelope().await;
    app.close().await;

    let lines = logs.events();
    let french = ["accès", "boutique", "jeton", "élément"];
    for line in &lines {
        assert!(!french.iter().any(|word| line.quotes(word)), "{line:?}");
    }
    let causes: Vec<String> = lines
        .iter()
        .filter_map(|line| line.field("error"))
        .collect();
    for cause in ["the store closed the door", "closed for the night"] {
        assert!(causes.iter().any(|said| said == cause), "{causes:?}");
    }
}
