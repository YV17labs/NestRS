//! An app-wide list naming no view runs around every edge's units: an
//! interceptor written for HTTP's alone is listed with their view.

use nest_rs::core::{
    GlobalInterceptors, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable,
    module,
};
use nest_rs::http::HttpView;

#[injectable]
#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

#[module(providers = [AuditInterceptor, GlobalInterceptors<(AuditInterceptor,)>])]
struct AppModule;

fn main() {}
