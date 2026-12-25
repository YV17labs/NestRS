//! An interceptor and an exception filter written for HTTP's requests, bound
//! on a processor and on its job: neither would find its view there.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
    injectable,
};
use nest_rs::http::HttpView;
use nest_rs::queue::{processor, queue};
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ImportCommand {
    rows: u32,
}

#[queue(name = "imports", job = ImportCommand)]
struct ImportQueue;

#[injectable]
#[derive(Default)]
struct ImportProcessor;

#[processor]
#[use_interceptors(AuditInterceptor)]
#[use_exception_filters(ConflictExceptionFilter)]
impl ImportProcessor {
    #[process(queue = ImportQueue)]
    #[use_interceptors(AuditInterceptor)]
    #[use_exception_filters(ConflictExceptionFilter)]
    async fn import(&self, _job: ImportCommand) -> anyhow::Result<()> {
        Ok(())
    }
}

fn main() {}
