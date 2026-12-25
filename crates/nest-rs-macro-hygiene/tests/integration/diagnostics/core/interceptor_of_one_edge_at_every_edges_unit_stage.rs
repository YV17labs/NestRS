//! `#[interceptor(stage = unit)]` naming no view runs around every edge's
//! units: one written for HTTP's alone says `view = HttpView`.

use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait, interceptor};
use nest_rs::http::HttpView;

#[interceptor(stage = unit)]
#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

fn main() {}
