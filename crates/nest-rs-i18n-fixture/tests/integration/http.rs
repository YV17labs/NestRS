//! A request speaks its client's language, and an answer depending on it says so.

use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, interceptor};
use nest_rs::http::{HeaderValue, HttpView, Response, header};
use nest_rs::i18n::{Locale, SavedLocale, UriLocale};
use nest_rs::prelude::*;
use nest_rs::testing::{TestApp, TestResponse};

#[controller(path = "/greeting")]
struct GreetingController;

#[routes]
impl GreetingController {
    #[get("/")]
    #[public]
    async fn greeting(&self) -> &'static str {
        t!("orders.greeting")
    }

    /// Says nothing of its reader's.
    #[get("/silent")]
    #[public]
    async fn silent(&self) -> &'static str {
        "ok"
    }

    /// Says one sentence, in a language of its own choosing.
    #[get("/polish")]
    #[public]
    async fn polish(&self) -> &'static str {
        t!("orders.greeting", locale = Locale::matching("pl"))
    }

    /// Names the language of a document it holds.
    #[get("/labelled")]
    #[public]
    async fn labelled(&self) -> Response {
        Response::builder()
            .header(header::CONTENT_LANGUAGE, HeaderValue::from_static("la"))
            .header(header::VARY, HeaderValue::from_static("origin"))
            .body(t!("orders.greeting"))
    }
}

#[module(providers = [GreetingController])]
struct GreetingModule;

/// Speaks Polish to everyone, as an app reading its reader's choice elsewhere does.
#[interceptor(stage = unit, view = HttpView)]
#[derive(Layer)]
struct PolishInterceptor;

/// The same, ahead of every other layer of the stage.
#[interceptor(stage = unit, view = HttpView)]
#[derive(Layer)]
#[layer(priority = -1)]
struct EarlyPolishInterceptor;

/// Reads the language off the address: `/polish/greeting`.
#[interceptor(stage = unit, view = HttpView)]
#[derive(Layer)]
pub(super) struct AddressInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AddressInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        let first = cx.view().request().uri().path().split('/').nth(1);
        if let Some(locale) = first.and_then(Locale::matching) {
            cx.attach(UriLocale(locale));
        }
        next.run(cx).await
    }
}

/// Reads the language its reader saved, off a header here, as the documentation's example does.
#[interceptor(stage = unit, view = HttpView)]
#[derive(Layer)]
pub(super) struct SavedInterceptor;

#[async_trait]
impl Interceptor<HttpView> for SavedInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        let saved = cx
            .view()
            .request()
            .header("x-language")
            .and_then(Locale::matching);
        cx.attach(SavedLocale(saved));
        next.run(cx).await
    }
}

macro_rules! speaks_polish {
    ($interceptor:ident) => {
        #[async_trait]
        impl Interceptor<HttpView> for $interceptor {
            async fn intercept(
                &self,
                cx: &mut UnitContext<'_, HttpView>,
                next: Next<'_>,
            ) -> Outcome {
                cx.attach(SavedLocale(Locale::matching("pl")));
                next.run(cx).await
            }
        }
    };
}

speaks_polish!(PolishInterceptor);
speaks_polish!(EarlyPolishInterceptor);

#[module(providers = [GreetingController, PolishInterceptor])]
struct PolishModule;

#[module(providers = [GreetingController, EarlyPolishInterceptor])]
struct EarlyPolishModule;

#[module(providers = [GreetingController, SavedInterceptor])]
struct SavedModule;

#[controller(path = "/")]
struct AddressController;

#[routes]
impl AddressController {
    #[get("/{language}/greeting")]
    #[public]
    async fn greeting(&self) -> &'static str {
        t!("orders.greeting")
    }
}

#[module(providers = [AddressController, AddressInterceptor])]
struct AddressModule;

#[module(providers = [AddressController, AddressInterceptor, PolishInterceptor])]
struct AddressAndChoiceModule;

async fn asked(app: &TestApp, path: &str, accept: Option<&str>) -> TestResponse {
    let request = app.http().get(path);
    match accept {
        Some(accept) => request.header("accept-language", accept).send().await,
        None => request.send().await,
    }
}

#[tokio::test]
async fn a_request_is_answered_in_its_clients_language_and_says_so() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    for (accept, tag, greeting) in [
        (Some("fr-BE, en;q=0.5"), "fr", "Bonjour."),
        (Some("fr-CA"), "fr-CA", "Allô."),
        // The CLDR's longer names of `fr` and `pl`.
        (Some("fra-CA"), "fr-CA", "Allô."),
        (Some("pol"), "pl", "Cześć."),
        (Some("de"), "en", "Hello."),
        (None, "en", "Hello."),
    ] {
        let resp = asked(&app, "/greeting", accept).await;
        resp.assert_header("content-language", tag);
        resp.assert_header("vary", "accept-language");
        resp.assert_text(greeting).await;
    }
}

#[tokio::test]
async fn an_answer_that_does_not_depend_on_the_language_says_nothing_of_it() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    for path in ["/greeting/silent", "/greeting/polish", "/nowhere"] {
        let resp = asked(&app, path, Some("fr")).await;
        resp.assert_header_is_not_exist("content-language");
        resp.assert_header_is_not_exist("vary");
    }
}

#[tokio::test]
async fn a_handler_naming_the_language_of_its_answer_is_kept() {
    let app = TestApp::for_module::<GreetingModule>()
        .await
        .expect("boots");
    let resp = asked(&app, "/greeting/labelled", Some("fr")).await;
    resp.assert_header_all("content-language", ["la"]);
    resp.assert_header_all("vary", ["origin", "accept-language"]);
}

#[tokio::test]
async fn a_language_the_app_chose_wins_over_the_clients_and_no_cache_serves_it_again() {
    let late = TestApp::for_module::<PolishModule>().await.expect("boots");
    let early = TestApp::for_module::<EarlyPolishModule>()
        .await
        .expect("boots");
    for app in [late, early] {
        for accept in ["fr", "pl"] {
            let resp = asked(&app, "/greeting", Some(accept)).await;
            resp.assert_header("content-language", "pl");
            resp.assert_header_all("vary", ["*"]);
            resp.assert_text("Cześć.").await;
        }
        let resp = asked(&app, "/greeting/labelled", Some("fr")).await;
        resp.assert_header_all("vary", ["*"]);
    }
}

/// Whoever saved none is answered as they asked, and no cache keeps that answer either: the
/// same header may come from somebody who did.
#[tokio::test]
async fn a_saved_language_decides_and_one_that_was_not_leaves_the_clients() {
    let app = TestApp::for_module::<SavedModule>().await.expect("boots");
    for (saved, asked, tag, greeting) in [
        (Some("pl"), Some("fr"), "pl", "Cześć."),
        (None, Some("fr"), "fr", "Bonjour."),
        (Some("de"), Some("fr"), "fr", "Bonjour."),
        (None, None, "en", "Hello."),
    ] {
        let mut request = app.http().get("/greeting");
        for (name, value) in [("x-language", saved), ("accept-language", asked)] {
            if let Some(value) = value {
                request = request.header(name, value);
            }
        }
        let resp = request.send().await;
        resp.assert_header("content-language", tag);
        resp.assert_header_all("vary", ["*"]);
        resp.assert_text(greeting).await;
    }
}

/// Its address tells the languages apart, so a cache keeps one answer each.
#[tokio::test]
async fn a_language_the_address_names_wins_over_any_other_and_varies_on_nothing() {
    let app = TestApp::for_module::<AddressModule>().await.expect("boots");
    let resp = asked(&app, "/pl/greeting", Some("fr")).await;
    resp.assert_header("content-language", "pl");
    resp.assert_header_is_not_exist("vary");
    resp.assert_text("Cześć.").await;

    let resp = asked(&app, "/any/greeting", Some("fr")).await;
    resp.assert_header("content-language", "fr");
    resp.assert_header_all("vary", ["accept-language"]);

    let app = TestApp::for_module::<AddressAndChoiceModule>().await;
    let app = app.expect("boots");
    let resp = asked(&app, "/fr/greeting", Some("fr")).await;
    resp.assert_header("content-language", "fr");
    resp.assert_header_is_not_exist("vary");
    let resp = asked(&app, "/any/greeting", Some("fr")).await;
    resp.assert_header("content-language", "pl");
    resp.assert_header_all("vary", ["*"]);
}
