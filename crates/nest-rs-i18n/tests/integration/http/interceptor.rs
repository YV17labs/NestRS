//! What an answer says of its language.

use nest_rs_core::module;
use nest_rs_http::{controller, routes};
use nest_rs_i18n::current_locale;
use nest_rs_testing::TestApp;

use crate::module::AudioModule;

#[controller(path = "/")]
struct SpokenController;

#[routes]
impl SpokenController {
    #[get("/")]
    #[public]
    async fn spoken(&self) -> &'static str {
        current_locale().as_str()
    }
}

/// Speaks English, in a binary linking crates of several languages.
#[module(imports = [AudioModule], providers = [SpokenController])]
struct SpokenModule;

#[tokio::test]
async fn an_app_of_one_language_says_nothing_of_it_on_an_answer() {
    let app = TestApp::for_module::<SpokenModule>().await.expect("boots");
    let asked = app.http().get("/").header("accept-language", "fr");
    let resp = asked.send().await;
    resp.assert_header_is_not_exist("content-language");
    resp.assert_header_is_not_exist("vary");
    resp.assert_text("en").await;
}
