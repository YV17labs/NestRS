//! An app-wide list takes its layers first and their view second: swapped, both
//! places say the order.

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

#[module(providers = [GlobalInterceptors<HttpView, (AuditInterceptor,)>])]
struct InterceptedModule;

#[module(providers = [GlobalExceptionFilters<HttpView, (ConflictExceptionFilter,)>])]
struct FilteredModule;

fn main() {}
