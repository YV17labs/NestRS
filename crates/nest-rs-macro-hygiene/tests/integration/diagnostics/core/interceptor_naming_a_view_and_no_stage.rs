//! `#[interceptor(view = …)]` alone is refused as a bare one is: the stage is the
//! opening it declares, and the attribute has no default for it. Both remedies
//! carry the view written, wherever the refused stage stands before it.

use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait, interceptor};
use nest_rs::http::HttpView;

#[interceptor(view = HttpView)]
#[derive(Layer)]
struct AuditInterceptor;

#[interceptor(stage = handler, view = nest_rs::http::HttpView)]
#[derive(Layer)]
struct TimingInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

#[async_trait]
impl Interceptor<HttpView> for TimingInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

fn main() {}
