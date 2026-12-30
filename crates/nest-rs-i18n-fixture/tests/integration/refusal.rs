//! What the framework refuses a caller with is said in the reader's language, on every
//! edge, and what a program or an operator reads stays in English.

use std::io;

use nest_rs::authn::{AuthError, AuthnGuard, Strategy};
use nest_rs::core::{Ambient, Problem, UnitContext, UnitView, code};
use nest_rs::graphql::async_graphql::SimpleObject;
use nest_rs::guards::{Denial, Guard, GuardFor};
use nest_rs::http::{FromRequest, Json, Path, Request, RequestBody};
use nest_rs::i18n::{SavedLocale, UriLocale};
use nest_rs::mcp::{McpAccess, McpError, McpModule, mcp, tools};
use nest_rs::pipes::{ArgumentKind, GlobalPipe, GlobalPipes, ParseArray, PipeError, Piped};
use nest_rs::prelude::*;
use nest_rs::testing::mcp::{open_session, post_message_with, result};
use nest_rs::testing::ws::WsApp;
use nest_rs::testing::{LogCapture, TestApp, locale};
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

impl<V: UnitView> GuardFor<V> for ShutGuard {}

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

impl<V: UnitView> GuardFor<V> for ClosedGuard {}

/// Attaches the language saved on an account, as the guard reading a principal does.
#[injectable]
#[derive(nest_rs::core::Layer)]
struct AccountGuard;

#[async_trait]
impl Guard for AccountGuard {
    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        cx.attach(SavedLocale(Some(locale("fr"))));
        Ok(())
    }
}

impl<V: UnitView> GuardFor<V> for AccountGuard {}

/// Attaches the language of the address, as a guard reading it does.
#[injectable]
#[derive(nest_rs::core::Layer)]
struct AddressGuard;

#[async_trait]
impl Guard for AddressGuard {
    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        cx.attach(UriLocale(locale("fr")));
        Ok(())
    }
}

impl<V: UnitView> GuardFor<V> for AddressGuard {}

/// The same, of an address in Polish.
#[injectable]
#[derive(nest_rs::core::Layer)]
struct PolishAddressGuard;

#[async_trait]
impl Guard for PolishAddressGuard {
    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        cx.attach(UriLocale(locale("pl")));
        Ok(())
    }
}

impl<V: UnitView> GuardFor<V> for PolishAddressGuard {}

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

/// Reads the principal where no signature says it does.
struct Whose(&'static str);

impl<'a> FromRequest<'a> for Whose {
    async fn from_request(
        request: &'a Request,
        body: &mut RequestBody,
    ) -> nest_rs::http::Result<Self> {
        let nobody = Ambient::<Nobody>::from_request(request, body).await?;
        Ok(Self(nobody.id))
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

    #[get("/account/shut")]
    #[public]
    #[use_guards(AccountGuard, ShutGuard)]
    async fn account_shut(&self) {}

    #[get("/account/closed")]
    #[public]
    #[use_guards(AccountGuard, ClosedGuard)]
    async fn account_closed(&self) {}

    #[get("/fr/closed")]
    #[public]
    #[use_guards(AddressGuard, ClosedGuard)]
    async fn address_closed(&self) {}

    /// Refused by a guard after one that read an account, whose language is another.
    #[get("/pl/closed")]
    #[public]
    #[use_guards(PolishAddressGuard, AccountGuard, ClosedGuard)]
    async fn address_account_closed(&self) {}

    #[get("/fr/shut")]
    #[public]
    #[use_guards(AddressGuard, ShutGuard)]
    async fn address_shut(&self) {}

    #[get("/forged")]
    #[use_guards(AuthnGuard<ForgedStrategy>)]
    async fn forged(&self) {}

    /// Admits the credential that does not verify, then reads whose it is.
    #[get("/deferred")]
    #[public]
    #[use_guards(AuthnGuard<ForgedStrategy>)]
    async fn deferred(&self, whose: Whose) -> &'static str {
        whose.0
    }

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

/// An order whose note its reader is refused, once per order listed.
#[derive(SimpleObject)]
#[graphql(crate = "nest_rs::graphql::async_graphql", complex)]
struct Order {
    id: i32,
}

#[resolver]
struct OrdersResolver;

#[operations]
impl OrdersResolver {
    #[query]
    #[public]
    async fn orders(&self) -> Vec<Order> {
        [1, 2].map(|id| Order { id }).into()
    }

    #[field_resolver]
    #[use_guards(AccountGuard, ShutGuard)]
    async fn note(&self, parent: &Order) -> i32 {
        parent.id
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

    #[query]
    #[public]
    #[use_guards(ShutGuard)]
    async fn shut(&self) -> bool {
        true
    }

    #[query]
    #[public]
    #[use_guards(AccountGuard, ShutGuard)]
    async fn account_shut(&self) -> bool {
        true
    }

    #[query]
    #[public]
    #[use_guards(AccountGuard, ClosedGuard)]
    async fn account_closed(&self) -> bool {
        true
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

    #[subscribe_message("account.shut")]
    #[public]
    #[use_guards(AccountGuard, ShutGuard)]
    async fn account_shut(&self) {}

    #[subscribe_message("account.closed")]
    #[public]
    #[use_guards(AccountGuard, ClosedGuard)]
    async fn account_closed(&self) {}

    /// A problem holding its fields, as a handler answers one.
    #[subscribe_message("note")]
    #[public]
    async fn note(&self) -> Result<(), Problem> {
        let fields = json!({ "note": [{ "code": "required", "message": "is required" }] });
        Err(Problem::new(400, code::INVALID_ARGUMENT).with_errors(fields))
    }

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

    /// Refused an account.
    #[tool]
    #[public]
    #[use_guards(AccountGuard, ShutGuard)]
    async fn account_shut(&self) -> Result<String, McpError> {
        Ok(String::new())
    }

    /// Refused an account, in the app's words.
    #[tool]
    #[public]
    #[use_guards(AccountGuard, ClosedGuard)]
    async fn account_closed(&self) -> Result<String, McpError> {
        Ok(String::new())
    }
}

/// Refuses the variables of an operation, a field map beside its sentence.
#[injectable]
#[derive(Default, nest_rs::core::Layer)]
struct VariablesPipe;

impl GlobalPipe for VariablesPipe {
    fn transform(
        &self,
        _: &UnitContext<'_>,
        argument: ArgumentKind,
        value: &mut Value,
    ) -> Result<(), PipeError> {
        if argument != ArgumentKind::Variables || value.get("id").is_none() {
            return Ok(());
        }
        let fields = json!({ "id": [{ "code": "required", "message": "is required" }] });
        Err(PipeError::with_details("validation failed", fields))
    }
}

#[module(imports = [McpModule::for_root(McpAccess::Public)], providers = [
    VariablesPipe, GlobalPipes<(VariablesPipe,)>, ShutGuard, ClosedGuard, AccountGuard, AddressGuard, PolishAddressGuard, ForgedStrategy, AuthnGuard<ForgedStrategy>,
    RefusalController, OrdersResolver, RefusalResolver, RefusalGateway, RefusalTool,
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
    // No guard here reads an account's language.
    resp.assert_header_all("vary", ["accept-language"]);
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
            "/deferred",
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
    resp.assert_header("content-language", "en");
    resp.assert_header("vary", "accept-language");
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
        ("fr", "shut", "accès refusé"),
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

/// Its line is filed at the first parent alone; its sentence is every one's.
#[tokio::test]
async fn a_field_refused_under_each_parent_speaks_the_accounts_language_under_each() {
    let app = app().await;
    let asked = app.http().post("/graphql").header(FRENCH.0, "pl");
    let query = json!({ "query": "{ orders { note } }" });
    let resp = asked.body_json(&query).send().await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    let body: Value = serde_json::from_str(&body).expect("JSON");
    let errors = body["errors"].as_array().expect("errors").iter();
    let said: Vec<&Value> = errors.map(|error| &error["message"]).collect();
    assert_eq!(said, ["accès refusé"; 2], "{body}");
}

#[tokio::test]
async fn a_refused_variable_says_its_sentence_and_its_fields_in_its_readers_language() {
    let app = app().await;
    let asked = app.http().post("/graphql").header(FRENCH.0, FRENCH.1);
    let query = json!({ "query": "query($id: Int) { __typename @skip(if: false) }", "variables": { "id": 1 } });
    let resp = asked.body_json(&query).send().await;
    let body = resp.0.into_body().into_string().await.expect("a body");
    let body: Value = serde_json::from_str(&body).expect("JSON");
    let error = &body["errors"][0];
    assert_eq!(error["message"], "données invalides", "{body}");
    let field = &error["extensions"]["errors"]["id"][0];
    assert_eq!(field["message"], "est obligatoire", "{body}");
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
    socket.send("note", json!(null)).await;
    let refused = socket.next_envelope().await;
    assert_eq!(refused["data"]["error"], "argument invalide");
    assert_eq!(
        refused["data"]["errors"]["note"][0]["message"],
        "est obligatoire"
    );
    app.close().await;
}

const POLISH: (&str, &str) = (FRENCH.0, "pl");

/// The framework's words and the app's: a guard ahead of the refusing one read the account.
#[tokio::test]
async fn a_denial_speaks_the_accounts_language_on_every_edge() {
    let said = [
        ("shut", "accès refusé"),
        ("closed", "La boutique est fermée."),
    ];
    let app = app().await;
    let session = open_session(app.http(), "/mcp", None).await;
    for (guard, said) in said {
        let route = app.http().get(format!("/account/{guard}"));
        let resp = route.header(POLISH.0, POLISH.1).send().await;
        resp.assert_header("content-language", "fr");
        resp.assert_header_all("vary", ["*"]);
        let body = resp.0.into_body().into_string().await.expect("a body");
        assert_eq!(detail_of(&body), said, "a route");

        let named = guard
            .replace("shut", "accountShut")
            .replace("closed", "accountClosed");
        let operation = app.http().post("/graphql").header(POLISH.0, POLISH.1);
        let query = json!({ "query": format!("{{ {named} }}") });
        let resp = operation.body_json(&query).send().await;
        resp.assert_header("content-language", "fr");
        resp.assert_header_all("vary", ["*"]);
        let body = resp.0.into_body().into_string().await.expect("a body");
        let body: Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body["errors"][0]["message"], said, "an operation");

        let call = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": format!("account_{guard}"), "arguments": {} },
        });
        let resp =
            post_message_with(app.http(), "/mcp", Some(&session), None, &[POLISH], &call).await;
        let body = resp.0.into_body().into_string().await.expect("a body");
        assert_eq!(result(&body)["error"]["message"], said, "a tool");
    }

    let app = sockets().await;
    let mut socket = app.socket("/ws").header(POLISH.0, POLISH.1).connect().await;
    for (guard, said) in said {
        socket.send(&format!("account.{guard}"), json!(null)).await;
        let answered = socket.next_envelope().await;
        assert_eq!(answered["data"]["error"], said, "a message");
    }
    app.close().await;
}

#[tokio::test]
async fn a_denial_speaks_the_language_of_its_address_and_varies_on_nothing() {
    let app = app().await;
    for (path, language, said) in [
        ("/fr/shut", "fr", "accès refusé"),
        ("/fr/closed", "fr", "La boutique est fermée."),
        ("/pl/closed", "pl", "Sklep jest zamknięty."),
    ] {
        let asked = app.http().get(path).header(POLISH.0, "fr-CA");
        let resp = asked.send().await;
        resp.assert_header("content-language", language);
        resp.assert_header_is_not_exist("vary");
        let body = resp.0.into_body().into_string().await.expect("a body");
        assert_eq!(detail_of(&body), said, "{path}");
    }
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
