//! An interceptor and an exception filter written for HTTP's requests, bound
//! on an MCP host and on its tool: neither would find its view there.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
    injectable,
};
use nest_rs::http::HttpView;
use nest_rs::mcp::{McpError, mcp, tools};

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

#[mcp]
#[use_interceptors(AuditInterceptor)]
#[use_exception_filters(ConflictExceptionFilter)]
#[derive(Clone, Default)]
struct ReportsTool;

#[tools]
impl ReportsTool {
    #[tool(description = "Answer with a constant.")]
    #[public]
    #[use_interceptors(AuditInterceptor)]
    #[use_exception_filters(ConflictExceptionFilter)]
    async fn ping(&self) -> Result<String, McpError> {
        Ok("pong".to_owned())
    }
}

fn main() {}
