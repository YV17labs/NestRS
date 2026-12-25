use nest_rs::core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable};
use nest_rs::http::HttpView;

#[injectable]
#[derive(Layer)]
pub struct AuditHttpInterceptor;

#[async_trait]
impl Interceptor<HttpView> for AuditHttpInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, HttpView>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        let view = cx.view();
        if !view.request().method().is_safe() {
            tracing::info!(
                target: crate::audit::TARGET,
                host = cx.handler().host_name(),
                method = cx.handler().method(),
                status = view.response().map(|resp| resp.status().as_u16()),
                "write audited",
            );
        }
        outcome
    }
}
