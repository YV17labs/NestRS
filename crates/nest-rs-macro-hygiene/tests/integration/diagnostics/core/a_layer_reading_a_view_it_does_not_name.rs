//! `cx.view()` is the view the layer's `impl` names: a layer naming none is told
//! to name one, never that a method exists whose bounds are not met.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
};

#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        let _ = cx.view().response();
        outcome
    }
}

#[derive(Layer)]
struct ConflictExceptionFilter;

#[async_trait]
impl ExceptionFilter for ConflictExceptionFilter {
    type Exception = std::io::Error;

    async fn catch(&self, _: &std::io::Error, cx: &mut UnitContext<'_>) -> Caught {
        let _ = cx.view_mut();
        Caught::Declined
    }
}

fn main() {}
