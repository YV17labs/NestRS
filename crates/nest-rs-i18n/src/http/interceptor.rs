//! [`I18nHttpInterceptor`] — a request speaks its client's language, and the answer that
//! read it says so.

use nest_rs_core::__private::{AskedLocale, LocaleRead, LocaleSource, speaks_several};
use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
use nest_rs_http::__private::vary_on;
use nest_rs_http::header::{ACCEPT_LANGUAGE, CONTENT_LANGUAGE, VARY};
use nest_rs_http::{HeaderValue, HttpView};

use super::accept_language::preferred;

/// Around every HTTP unit, a socket's upgrade and an MCP call's request among them, where the
/// app speaks more than one language: a binary linking one registers it for none. One a layer
/// around it chose is kept.
#[derive(Layer)]
pub(crate) struct I18nHttpInterceptor;

#[async_trait]
impl Interceptor<HttpView> for I18nHttpInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        if !speaks_several() {
            return next.run(cx).await;
        }
        if let Some(locale) = preferred(cx.view().request().headers()) {
            cx.attach(AskedLocale(locale));
        }
        let mark = LocaleRead::default();
        cx.attach(mark.clone());

        let outcome = next.run(cx).await;

        if let Some(read) = mark.read()
            && let Some(response) = cx.view_mut().response_mut()
        {
            let headers = response.headers_mut();
            match read.source {
                LocaleSource::Uri => {}
                LocaleSource::Header => vary_on(headers, ACCEPT_LANGUAGE),
                // RFC 9110 §12.5.5: what a reader saved is in no header, or in one naming them,
                // so a shared cache keyed on the language asked would serve one another's.
                LocaleSource::Saved => {
                    headers.insert(VARY, HeaderValue::from_static("*"));
                }
            }
            headers
                .entry(CONTENT_LANGUAGE)
                .or_insert(HeaderValue::from_static(read.locale.as_str()));
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_testing::TestApp;

    use super::*;
    use crate::I18nModule;

    /// This binary links no crate's sentences, as one linking a single language's.
    #[tokio::test]
    async fn requests_run_no_interceptor_where_no_two_languages_are_linked() {
        let app = TestApp::for_module::<I18nModule>().await.expect("boots");
        assert!(app.container().get::<I18nHttpInterceptor>().is_none());
    }
}
