use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable};
use nest_rs::http::HttpView;

#[injectable]
#[derive(Layer)]
pub struct PostAuditHttpInterceptor;

#[async_trait]
impl Interceptor<HttpView> for PostAuditHttpInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        tracing::info!(
            target: crate::posts::TARGET,
            status = cx.view().response().map(|resp| resp.status().as_u16()),
            "post request audited",
        );
        outcome
    }
}
