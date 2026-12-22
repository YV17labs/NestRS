use laravel::http::{Next, middleware};
use laravel::prelude::*;

#[middleware]
pub async fn ensure_token_is_valid(request: Request, next: Next) -> laravel::Result<Response> {
    if request.bearer_token() != Some("bench") {
        laravel::abort!(403);
    }

    Ok(next.run(request).await)
}
