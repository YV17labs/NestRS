//! `#[interceptor(view = …)]` alone is refused as a bare one is: the stage is the
//! opening it declares, and the attribute has no default for it.

use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait, interceptor};
use nest_rs::http::HttpView;

#[interceptor(view = HttpView)]
#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

fn main() {}
