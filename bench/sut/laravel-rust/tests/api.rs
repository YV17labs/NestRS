use laravel::testing::prelude::*;

#[laravel::test]
async fn the_api_reports_laravels_version(app: Application) {
    app.get("/version")
        .await
        .assert_ok()
        .assert_json(json!({ "laravel": laravel::VERSION }));
}

#[laravel::test]
async fn every_tier_answers_any_origin(app: Application) {
    for request in [
        app.get("/ping"),
        app.get("/hello"),
        app.get("/layered").token("bench"),
        app.get("/stream"),
        app.post("/echo").json(json!({ "message": "Hello World" })),
        app.get("/large"),
        app.get("/chirps"),
        app.get("/chirps/01980000-0001-7000-8000-0000000000c8"),
    ] {
        request
            .await
            .assert_header("access-control-allow-origin", "*")
            .assert_header_contains("vary", "access-control-request-method, access-control-request-headers");
    }
}
