use laravel::prelude::*;
use serde_json::json;

use crate::http::handlers::{chirps, hello};
use crate::http::middleware::{ensure_token_is_valid::ensure_token_is_valid, example_middleware};

pub fn routes(route: &mut Router) {
    route.get("/version", async || Json(json!({ "laravel": laravel::VERSION })));

    route.get("/ping", hello::ping);
    route.get("/hello", hello::show);
    route
        .get("/layered", hello::layered)
        .middleware((ensure_token_is_valid, example_middleware));
    route.get("/stream", hello::stream);
    route.post("/echo", hello::echo);
    route.get("/large", hello::large);
    route.get("/chirps", chirps::index);
    route.get("/chirps/{id}", chirps::show);
}
