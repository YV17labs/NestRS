//! A person whose account names a language is answered in it, whatever their client asks.

use nest_rs::authn::{AuthError, AuthnGuard, PrincipalIdentity, Strategy};
use nest_rs::graphql::GraphqlView;
use nest_rs::http::{EndpointGuards, Request};
use nest_rs::prelude::*;
use nest_rs::testing::TestApp;

use super::http::{AddressInterceptor, SavedInterceptor};
use serde_json::json;

/// Who is calling, and the language saved on their account.
#[derive(Clone, PrincipalIdentity)]
pub(super) struct Caller {
    #[principal(actor)]
    id: &'static str,
    #[principal(locale)]
    language: Option<String>,
}

/// Reads the account off a header, as a session's would be off its cookie.
#[injectable]
#[derive(Default)]
pub(super) struct AccountStrategy;

#[async_trait]
impl Strategy for AccountStrategy {
    type Principal = Caller;

    async fn authenticate(&self, request: &mut Request) -> Result<Caller, AuthError> {
        if request.header("x-forged").is_some() {
            return Err(AuthError::InvalidToken);
        }
        if request.header("x-anonymous").is_some() {
            return Err(AuthError::MissingCredentials);
        }
        Ok(Caller {
            id: "ada",
            language: request.header("x-account-language").map(str::to_owned),
        })
    }
}

#[controller(path = "/greeting")]
#[use_guards(AuthnGuard<AccountStrategy>)]
struct GreetingController;

#[routes]
impl GreetingController {
    #[get("/")]
    async fn greeting(&self) -> &'static str {
        t!("orders.greeting")
    }

    /// Served to anyone, and kept by any cache.
    #[get("/public")]
    #[public]
    async fn public(&self) -> &'static str {
        t!("orders.greeting")
    }
}

/// Beside a language its reader saved elsewhere, and one its address names.
#[module(providers = [
    AccountStrategy, AuthnGuard<AccountStrategy>, GreetingController, AddressedController,
    AddressInterceptor, SavedInterceptor,
])]
struct LayeredModule;

#[controller(path = "/pl/greeting")]
#[use_guards(AuthnGuard<AccountStrategy>)]
struct AddressedController;

#[routes]
impl AddressedController {
    #[get("/")]
    async fn greeting(&self) -> &'static str {
        t!("orders.greeting")
    }
}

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

#[gateway(path = "/ws")]
#[use_guards(AuthnGuard<AccountStrategy>)]
struct GreetingGateway;

#[messages]
impl GreetingGateway {
    #[subscribe_message("greet")]
    async fn greet(&self) -> &'static str {
        t!("orders.greeting")
    }
}

#[module(providers = [
    AccountStrategy, AuthnGuard<AccountStrategy>, EndpointGuards<GraphqlView, (AuthnGuard<AccountStrategy>,)>,
    GreetingController, GreetingResolver, GreetingGateway,
])]
struct GreetingModule;

#[tokio::test]
async fn a_saved_language_wins_over_the_clients_where_the_app_speaks_it() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    for (saved, asked, tag, varies, greeting) in [
        (Some("fr"), "pl", "fr", "*", "Bonjour."),
        (Some("fr"), "fr", "fr", "*", "Bonjour."),
        (Some("fr_CA"), "pl", "fr-CA", "*", "Allô."),
        (Some("de"), "pl", "pl", "*", "Cześć."),
        (None, "pl", "pl", "*", "Cześć."),
    ] {
        let mut request = app.http().get("/greeting").header("accept-language", asked);
        if let Some(saved) = saved {
            request = request.header("x-account-language", saved);
        }
        let resp = request.send().await;
        resp.assert_header("content-language", tag);
        resp.assert_header_all("vary", [varies]);
        resp.assert_text(greeting).await;
    }
}

/// The same header, sent by someone the guard knows, would have been answered otherwise.
#[tokio::test]
async fn an_answer_to_whom_the_guard_let_through_or_refused_is_kept_by_no_cache_either() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    for (path, sent) in [
        ("/greeting/public", "x-anonymous"),
        ("/greeting/public", "x-forged"),
        ("/greeting", "x-anonymous"),
        ("/greeting", "x-forged"),
    ] {
        let asked = app.http().get(path).header("accept-language", "fr");
        let resp = asked.header(sent, "1").send().await;
        resp.assert_header("content-language", "fr");
        resp.assert_header_all("vary", ["*"]);
    }
    let asked = app.http().post("/graphql").header("accept-language", "fr");
    let query = json!({ "query": "{ greeting }" });
    let resp = asked
        .header("x-anonymous", "1")
        .body_json(&query)
        .send()
        .await;
    resp.assert_header_all("vary", ["*"]);
}

#[tokio::test]
async fn an_address_wins_over_the_account_and_an_account_naming_none_keeps_what_a_layer_read() {
    let app = TestApp::for_module::<LayeredModule>().await.expect("boots");
    for (path, account, tag, varies) in [
        ("/pl/greeting", Some("fr"), "pl", None),
        ("/pl/greeting", None, "pl", None),
        ("/greeting", Some("fr"), "fr", Some("*")),
        ("/greeting", None, "fr-CA", Some("*")),
        ("/greeting", Some("de"), "fr-CA", Some("*")),
    ] {
        let mut request = app.http().get(path).header("x-language", "fr-CA");
        if let Some(account) = account {
            request = request.header("x-account-language", account);
        }
        let resp = request.send().await;
        resp.assert_header("content-language", tag);
        resp.assert_header_all("vary", varies);
    }
    for sent in ["x-anonymous", "x-forged"] {
        let resp = app.http().get("/pl/greeting").header(sent, "1");
        resp.send().await.assert_header_is_not_exist("vary");
    }
}

#[tokio::test]
async fn a_saved_language_wins_over_the_clients_in_an_operation_and_in_a_message() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    let asked = app.http().post("/graphql").header("accept-language", "pl");
    let asked = asked.header("x-account-language", "fr");
    let resp = asked
        .body_json(&json!({ "query": "{ greeting }" }))
        .send()
        .await;
    resp.assert_header("content-language", "fr");
    resp.assert_header_all("vary", ["*"]);
    resp.assert_json(json!({ "data": { "greeting": "Bonjour." } }))
        .await;

    let app = TestApp::builder().module::<GreetingModule>();
    let app = app.build_ws().await.expect("boots");
    let socket = app.socket("/ws").header("accept-language", "pl");
    let mut socket = socket.header("x-account-language", "fr").connect().await;
    socket.send("greet", json!(null)).await;
    assert_eq!(socket.next_envelope().await["data"], "Bonjour.");
    app.close().await;
}
