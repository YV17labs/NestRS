//! A person whose account names a language is answered in it, whatever their client asks.

use nest_rs::authn::{AuthError, AuthnGuard, PrincipalIdentity, Strategy};
use nest_rs::http::Request;
use nest_rs::i18n::t;
use nest_rs::prelude::*;
use nest_rs::testing::TestApp;

/// Who is calling, and the language saved on their account.
#[derive(Clone, PrincipalIdentity)]
struct Caller {
    #[principal(actor)]
    id: &'static str,
    #[principal(locale)]
    language: Option<String>,
}

/// Reads the account off a header, as a session's would be off its cookie.
#[injectable]
#[derive(Default)]
struct AccountStrategy;

#[async_trait]
impl Strategy for AccountStrategy {
    type Principal = Caller;

    async fn authenticate(&self, request: &mut Request) -> Result<Caller, AuthError> {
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
}

#[module(providers = [AccountStrategy, AuthnGuard<AccountStrategy>, GreetingController])]
struct GreetingModule;

#[tokio::test]
async fn a_saved_language_wins_over_the_clients_where_the_app_speaks_it() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    for (saved, asked, tag, greeting) in [
        (Some("fr"), "pl", "fr", "Bonjour."),
        (Some("fr_CA"), "pl", "fr-CA", "Allô."),
        (Some("de"), "pl", "pl", "Cześć."),
        (None, "pl", "pl", "Cześć."),
    ] {
        let mut request = app.http().get("/greeting").header("accept-language", asked);
        if let Some(saved) = saved {
            request = request.header("x-account-language", saved);
        }
        let resp = request.send().await;
        resp.assert_header("content-language", tag);
        resp.assert_text(greeting).await;
    }
}
