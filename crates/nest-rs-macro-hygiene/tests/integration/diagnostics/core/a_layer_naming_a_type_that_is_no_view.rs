//! What a layer names is an edge's view: any other type is refused in the
//! layer's own header, listing the views there are.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
};
use nest_rs::http::HttpConfig;

#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor<HttpConfig> for AuditInterceptor {
    async fn intercept(&self, _: &mut UnitContext<'_, HttpConfig>, _: Next<'_>) -> Outcome {
        unimplemented!()
    }
}

#[derive(Layer)]
struct ConflictExceptionFilter;

#[async_trait]
impl ExceptionFilter<HttpConfig> for ConflictExceptionFilter {
    type Exception = std::io::Error;

    async fn catch(&self, _: &std::io::Error, _: &mut UnitContext<'_, HttpConfig>) -> Caught {
        Caught::Declined
    }
}

fn main() {}
