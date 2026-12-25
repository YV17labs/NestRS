//! An interceptor and an exception filter written for HTTP's requests, bound
//! on a tasks host and on its tick: neither would find its view there.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
    injectable,
};
use nest_rs::http::HttpView;
use nest_rs::schedule::scheduled;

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

#[injectable]
#[derive(Default)]
struct SweepTasks;

#[scheduled]
#[use_interceptors(AuditInterceptor)]
#[use_exception_filters(ConflictExceptionFilter)]
impl SweepTasks {
    #[cron("0 0 * * * *")]
    #[use_interceptors(AuditInterceptor)]
    #[use_exception_filters(ConflictExceptionFilter)]
    async fn sweep(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

fn main() {}
