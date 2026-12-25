//! An app-wide list naming no view runs on every edge's units: a layer written
//! for HTTP's alone is listed with their view, which is the first remedy said.

use nest_rs::core::{
    Caught, ExceptionFilter, GlobalExceptionFilters, GlobalInterceptors, Interceptor, Layer, Next,
    Outcome, UnitContext, async_trait, injectable, module,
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

#[injectable]
#[derive(Layer)]
struct ConflictExceptionFilter;

#[async_trait]
impl ExceptionFilter<HttpView> for ConflictExceptionFilter {
    type Exception = std::io::Error;

    async fn catch(&self, _: &std::io::Error, _: &mut UnitContext<'_, HttpView>) -> Caught {
        Caught::Declined
    }
}

#[module(providers = [
    GlobalInterceptors<(AuditInterceptor,)>,
    GlobalExceptionFilters<(ConflictExceptionFilter,)>,
])]
struct AppModule;

fn main() {}
