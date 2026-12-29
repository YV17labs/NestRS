//! [`I18nHttpInterceptor`] — a request speaks its client's language, and the answer that
//! read it says so.

use nest_rs_core::__private::{LocaleRead, spoken_locale};
use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
use nest_rs_http::__private::vary_on;
use nest_rs_http::header::{ACCEPT_LANGUAGE, CONTENT_LANGUAGE};
use nest_rs_http::{HeaderValue, HttpView};

use super::accept_language::preferred;

/// Around every HTTP unit, a socket's upgrade and an MCP call's request among them. A
/// language a layer around it chose is kept.
#[derive(Layer)]
pub(crate) struct I18nHttpInterceptor;

#[async_trait]
impl Interceptor<HttpView> for I18nHttpInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        if spoken_locale().is_none()
            && let Some(locale) = preferred(cx.view().request().headers())
        {
            cx.attach(locale);
        }
        let read = LocaleRead::default();
        cx.attach(read.clone());

        let outcome = next.run(cx).await;

        if let Some(locale) = read.last()
            && let Some(response) = cx.view_mut().response_mut()
        {
            let headers = response.headers_mut();
            vary_on(headers, ACCEPT_LANGUAGE);
            headers
                .entry(CONTENT_LANGUAGE)
                .or_insert(HeaderValue::from_static(locale.as_str()));
        }
        outcome
    }
}
