//! An interceptor and an exception filter written for GraphQL's fields, bound
//! on a controller and on its route: neither would find its view there.

use nest_rs::core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
    injectable,
};
use nest_rs::graphql::GraphqlView;
use nest_rs::http::{controller, routes};

#[injectable]
#[derive(Layer)]
struct AuditInterceptor;

#[async_trait]
impl Interceptor<GraphqlView> for AuditInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_, GraphqlView>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

#[injectable]
#[derive(Layer)]
struct ConflictExceptionFilter;

#[async_trait]
impl ExceptionFilter<GraphqlView> for ConflictExceptionFilter {
    type Exception = std::io::Error;

    async fn catch(&self, _: &std::io::Error, _: &mut UnitContext<'_, GraphqlView>) -> Caught {
        Caught::Declined
    }
}

#[controller(path = "/reports")]
#[use_interceptors(AuditInterceptor)]
#[use_exception_filters(ConflictExceptionFilter)]
struct ReportsController;

#[routes]
impl ReportsController {
    #[get("/")]
    #[public]
    #[use_interceptors(AuditInterceptor)]
    #[use_exception_filters(ConflictExceptionFilter)]
    async fn list(&self) -> String {
        String::new()
    }
}

fn main() {}
