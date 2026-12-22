use nest_rs::core::operation_log::Unit;
use nest_rs::core::{
    Edge, Interceptor, Layer, Next, Outcome, UnitContext, async_trait, injectable,
};
use nest_rs::http::HttpView;

#[injectable]
pub struct AuditHttpInterceptor;

impl Layer for AuditHttpInterceptor {
    fn serves(&self, unit: Unit) -> bool {
        unit.edge() == Some(Edge::Http)
    }
}

#[async_trait]
impl Interceptor for AuditHttpInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        let handler = cx.handler();
        if let Ok(view) = HttpView::of(cx)
            && !view.request().method().is_safe()
        {
            tracing::info!(
                target: crate::audit::TARGET,
                host = handler.host_name(),
                method = handler.method(),
                status = view.response().map(|resp| resp.status().as_u16()),
                "write audited",
            );
        }
        outcome
    }
}
