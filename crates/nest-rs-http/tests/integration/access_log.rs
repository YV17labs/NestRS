//! The line a request files on `nest_rs::operation`.

use nest_rs_core::module;
use nest_rs_http::{controller, routes};
use nest_rs_testing::LogCapture;

use crate::boot;

#[controller(path = "/greetings")]
struct GreetingsController;

#[routes]
impl GreetingsController {
    #[get("/")]
    #[public]
    async fn greet(&self) -> &'static str {
        "hello"
    }
}

#[module(providers = [GreetingsController])]
struct GreetingsModule;

/// The owner's decision of 2026-12-30 (`.claude/decisions/access-line-names-its-client.md`):
/// every way a request ends files the address and the user agent it came from.
mod an_attack_is_traced_to_its_source_by_the_line_of_a_request {
    use std::sync::LazyLock;

    use nest_rs_http::{Body, HttpConfig, TrustedProxy, trusted_proxy};
    use nest_rs_testing::{CapturedEvent, TestApp, TestRequestBuilder};
    use tokio::sync::Notify;

    use super::*;

    /// Told once `/ends/never` runs, so its request is dropped while it does.
    static RUNNING: LazyLock<Notify> = LazyLock::new(Notify::new);

    #[controller(path = "/ends")]
    struct EndsController;

    #[routes]
    impl EndsController {
        #[get("/answered")]
        #[public]
        async fn answered(&self) -> &'static str {
            "hello"
        }

        #[get("/empty")]
        #[public]
        async fn empty(&self) {}

        #[get("/panicked")]
        #[public]
        async fn panicked(&self) -> &'static str {
            panic!("the handler panicked")
        }

        #[get("/cut")]
        #[public]
        async fn cut(&self) -> Body {
            Body::from_stream(futures_util::stream::poll_fn(
                |_| -> std::task::Poll<Option<std::io::Result<bytes::Bytes>>> {
                    panic!("the body panicked")
                },
            ))
        }

        #[get("/never")]
        #[public]
        async fn never(&self) -> &'static str {
            RUNNING.notify_one();
            std::future::pending().await
        }
    }

    #[module(providers = [EndsController])]
    struct EndsModule;

    const CLIENT: &str = "203.0.113.7";
    const AGENT: &str = "sqlmap/1.8";

    fn from_the_client(asked: TestRequestBuilder<'_>) -> TestRequestBuilder<'_> {
        asked
            .peer_addr(format!("{CLIENT}:40000").parse().expect("a socket address"))
            .header("user-agent", AGENT)
    }

    fn the_line(logs: &LogCapture) -> CapturedEvent {
        logs.expect_one(
            nest_rs_core::operation_log::TARGET,
            nest_rs_http::unit::REQUEST.name(),
        )
    }

    #[track_caller]
    fn names_its_client(line: &CapturedEvent) {
        assert_eq!(
            line.field("client_ip").as_deref(),
            Some(CLIENT),
            "{:?}",
            line.fields
        );
        assert_eq!(
            line.field("user_agent").as_deref(),
            Some(AGENT),
            "{:?}",
            line.fields
        );
    }

    /// The line of a request read to its last byte, and its outcome.
    async fn line_of(path: &str) -> CapturedEvent {
        let logs = LogCapture::install();
        let client = boot::<EndsModule>().await;
        let answered = from_the_client(client.get(path)).send().await;
        // A body that panicked ends in an error; its line is what is read here.
        let _ = answered.0.into_body().into_bytes().await;
        the_line(&logs)
    }

    #[tokio::test]
    async fn answered() {
        names_its_client(&line_of("/ends/answered").await);
    }

    #[tokio::test]
    async fn answered_with_no_body() {
        names_its_client(&line_of("/ends/empty").await);
    }

    #[tokio::test]
    async fn no_route_matched() {
        let line = line_of("/wp-login.php").await;
        assert_eq!(line.field("status").as_deref(), Some("404"));
        names_its_client(&line);
    }

    #[tokio::test]
    async fn whose_handler_panicked() {
        let line = line_of("/ends/panicked").await;
        assert_eq!(line.field("outcome").as_deref(), Some("panic"));
        assert_eq!(line.field("status").as_deref(), Some("500"));
        names_its_client(&line);
    }

    #[tokio::test]
    async fn whose_body_panicked() {
        let line = line_of("/ends/cut").await;
        assert_eq!(line.field("outcome").as_deref(), Some("panic"));
        assert_eq!(line.field("status").as_deref(), Some("200"));
        names_its_client(&line);
    }

    #[tokio::test]
    async fn cancelled_before_it_answered() {
        let logs = LogCapture::install();
        let client = boot::<EndsModule>().await;
        let dropped = tokio::spawn(async move {
            from_the_client(client.get("/ends/never")).send().await;
        });
        RUNNING.notified().await;
        dropped.abort();
        assert!(dropped.await.is_err_and(|ended| ended.is_cancelled()));
        let line = the_line(&logs);
        assert_eq!(line.field("outcome").as_deref(), Some("cancelled"));
        names_its_client(&line);
    }

    /// The `client_ip` of a request from `10.0.0.1` claiming `forwarded_for`.
    async fn attributed_to(trusted_proxies: Vec<TrustedProxy>, forwarded_for: &str) -> String {
        let logs = LogCapture::install();
        let app = TestApp::builder()
            .module::<EndsModule>()
            .provide(HttpConfig {
                trusted_proxies,
                ..HttpConfig::default()
            })
            .build()
            .await
            .expect("the module boots");
        app.http()
            .get("/ends/answered")
            .peer_addr("10.0.0.1:40000".parse().expect("a socket address"))
            .header("x-forwarded-for", forwarded_for)
            .send()
            .await
            .assert_text("hello")
            .await;
        the_line(&logs)
            .field("client_ip")
            .expect("the line names a client")
    }

    #[tokio::test]
    async fn never_by_a_header_an_untrusted_peer_forged() {
        assert_eq!(attributed_to(Vec::new(), "198.51.100.9").await, "10.0.0.1");
        assert_eq!(
            attributed_to(vec![trusted_proxy!("10.0.0.2")], "198.51.100.9").await,
            "10.0.0.1"
        );
    }

    /// The hop the proxy wrote, never the one its caller put before it.
    #[tokio::test]
    async fn by_the_hop_a_trusted_proxy_recorded() {
        assert_eq!(
            attributed_to(
                vec![trusted_proxy!("10.0.0.1")],
                "198.51.100.9, 203.0.113.7"
            )
            .await,
            "203.0.113.7"
        );
    }

    #[tokio::test]
    async fn which_names_neither_where_the_request_had_neither() {
        for asked in [None, Some("")] {
            let logs = LogCapture::install();
            let client = boot::<EndsModule>().await;
            let mut request = client.get("/ends/answered");
            if let Some(agent) = asked {
                request = request.header("user-agent", agent);
            }
            request.send().await.assert_text("hello").await;
            let line = the_line(&logs);
            assert_eq!(line.field("client_ip"), None, "{:?}", line.fields);
            assert_eq!(line.field("user_agent"), None, "{:?}", line.fields);
        }
    }
}

/// But for the `User-Agent`, the line carries the server's values only: neither
/// a method outside the known set, a query, a `Referer` nor any other header.
#[tokio::test]
async fn the_line_carries_no_other_value_the_client_chose() {
    let logs = LogCapture::install();
    let client = boot::<GreetingsModule>().await;

    client
        .request(
            nest_rs_http::Method::from_bytes(b"MARKED").expect("a method token"),
            "/greetings?token=marked",
        )
        .header("referer", "https://marked.example/")
        .header("cookie", "session=marked")
        .send()
        .await;

    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_http::unit::REQUEST.name(),
    );
    for (field, value) in &line.fields {
        assert!(
            !value.to_ascii_lowercase().contains("marked"),
            "{field} = {value}"
        );
    }
    assert_eq!(line.field("verb").as_deref(), Some("_OTHER"));
}

/// A method the HTTP conventions know is named as sent.
#[tokio::test]
async fn the_line_names_a_known_method() {
    let logs = LogCapture::install();
    let client = boot::<GreetingsModule>().await;

    client.get("/greetings").send().await.assert_status_is_ok();

    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_http::unit::REQUEST.name(),
    );
    assert_eq!(line.field("verb").as_deref(), Some("GET"));
}

/// A self-mount answering a method outside the conventions' set, as a WebDAV
/// mount answers `PROPFIND`.
struct DavMount;

impl nest_rs_core::Discoverable for DavMount {
    fn register(builder: nest_rs_core::ContainerBuilder) -> nest_rs_core::ContainerBuilder {
        builder.attach_meta::<DavMount, nest_rs_http::HttpEndpointMeta>(
            nest_rs_http::HttpEndpointMeta::new(
                &crate::PUBLIC_MOUNT,
                "/dav",
                "dav",
                |_c, routes| {
                    routes.route(
                        nest_rs_http::Method::from_bytes(b"PROPFIND").expect("a method token"),
                        "/dav",
                        crate::answering("listed"),
                    );
                },
            )
            .owned_by("DavMount"),
        )
    }
}

#[module(providers = [DavMount])]
struct DavModule;

/// A method a route registers is the server's own word: the line and the span
/// name it as the route does, and the override the HTTP conventions ask of an
/// instrumentation that could turn a valid method into `_OTHER` is that route.
/// Any other extension method is still `_OTHER`.
#[tokio::test]
async fn a_method_a_route_registers_is_named_as_registered() {
    for (sent, named) in [("PROPFIND", "PROPFIND"), ("MARKED", "_OTHER")] {
        let logs = LogCapture::install();
        let client = boot::<DavModule>().await;

        client
            .request(
                nest_rs_http::Method::from_bytes(sent.as_bytes()).expect("a method token"),
                "/dav",
            )
            .send()
            .await;

        let line = logs.expect_one(
            nest_rs_core::operation_log::TARGET,
            nest_rs_http::unit::REQUEST.name(),
        );
        assert_eq!(line.field("verb").as_deref(), Some(named), "{sent}");
        let span = logs.expect_span("nest_rs::http", "http.request");
        assert_eq!(
            span.field("http.request.method").as_deref(),
            Some(named),
            "{sent}"
        );
        assert_eq!(
            span.field("http.request.method_original").is_some(),
            named == nest_rs_core::operation_log::OTHER,
            "{sent}: {:?}",
            span.fields,
        );
    }
}

/// A unit of work whose every commit its database refuses.
struct Refusing;

struct RefusedUnit;

struct NoExecutor;

impl nest_rs_database::Executor for NoExecutor {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Pool(self)
    }
}

impl nest_rs_database::HeldPool for NoExecutor {
    fn transaction(&self) -> std::sync::Arc<dyn nest_rs_database::AtomicBlock> {
        unreachable!("no test opens a block on this handle")
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
        None
    }
}

impl nest_rs_database::OpenUnit for RefusedUnit {
    fn executor(&self) -> std::sync::Arc<dyn nest_rs_database::Executor> {
        std::sync::Arc::new(NoExecutor)
    }

    fn settle(
        self: Box<Self>,
        _ok: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = nest_rs_database::Settlement> + Send>>
    {
        Box::pin(std::future::ready(
            nest_rs_database::Settlement::Unhonoured(
                nest_rs_database::UnhonouredError::deterministic("refused by the test"),
            ),
        ))
    }
}

impl nest_rs_database::UnitOfWork for Refusing {
    fn open(
        &self,
        _: &nest_rs_database::UnitSpec,
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::UnhonouredError> {
        Ok(Box::new(RefusedUnit))
    }

    fn settle_net(&self) -> std::time::Duration {
        std::time::Duration::from_secs(16)
    }
}

#[controller(path = "/writes")]
struct WritesController;

#[routes]
impl WritesController {
    #[post("/")]
    #[public]
    async fn write(&self) -> &'static str {
        "written"
    }

    #[post("/slow")]
    #[public]
    async fn slow(&self) -> &'static str {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        "written"
    }
}

/// The writes, over a binding whose commit is refused.
struct RefusedCommits;

impl nest_rs_core::Discoverable for RefusedCommits {
    fn register(builder: nest_rs_core::ContainerBuilder) -> nest_rs_core::ContainerBuilder {
        builder.provide_dyn::<dyn nest_rs_database::UnitOfWork>(std::sync::Arc::new(Refusing))
    }
}

#[module(providers = [WritesController, RefusedCommits])]
struct RefusedCommitsModule;

#[module(providers = [WritesController])]
struct WritesModule;

/// The one line filed, and the bytes the client read.
async fn line_and_body(
    logs: &LogCapture,
    resp: nest_rs_testing::TestResponse,
) -> (nest_rs_testing::CapturedEvent, usize) {
    let body = resp.0.into_body().into_bytes().await.expect("the body");
    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_http::unit::REQUEST.name(),
    );
    (line, body.len())
}

/// Every answer the framework renders itself — a path nothing serves, a method
/// its path does not take, a unit its database refused to commit, a handler
/// cut at the request's deadline — is a body the client read, and the line
/// counts it.
#[tokio::test]
async fn an_answer_the_framework_rendered_counts_the_bytes_it_wrote() {
    for (path, method, status) in [
        ("/nowhere", nest_rs_http::Method::GET, 404_u16),
        ("/writes", nest_rs_http::Method::GET, 405),
    ] {
        let logs = LogCapture::install();
        let client = boot::<WritesModule>().await;
        let resp = client.request(method, path).send().await;
        resp.assert_status(nest_rs_http::StatusCode::from_u16(status).expect("a status"));
        let (line, written) = line_and_body(&logs, resp).await;
        assert!(written > 0, "{path}: a problem document was written");
        assert_eq!(
            line.field("bytes"),
            Some(written.to_string()),
            "{path}: {:?}",
            line.fields
        );
    }
}

#[tokio::test]
async fn a_unit_its_database_refused_counts_the_problem_it_answered() {
    let logs = LogCapture::install();
    let client = boot::<RefusedCommitsModule>().await;
    let resp = client.post("/writes").send().await;
    resp.assert_status(nest_rs_http::StatusCode::INTERNAL_SERVER_ERROR);
    let (line, written) = line_and_body(&logs, resp).await;
    assert!(written > 0, "a problem document was written");
    assert_eq!(
        line.field("bytes"),
        Some(written.to_string()),
        "{:?}",
        line.fields
    );
}

#[tokio::test(start_paused = true)]
async fn a_handler_cut_at_its_deadline_counts_the_problem_it_answered() {
    let logs = LogCapture::install();
    let client = crate::boot_on::<WritesModule>(nest_rs_http::HttpConfig {
        request_timeout: Some(std::time::Duration::from_secs(1)),
        ..nest_rs_http::HttpConfig::default()
    })
    .await;
    let resp = client.post("/writes/slow").send().await;
    resp.assert_status(nest_rs_http::StatusCode::SERVICE_UNAVAILABLE);
    let (line, written) = line_and_body(&logs, resp).await;
    assert!(written > 0, "a problem document was written");
    assert_eq!(
        line.field("bytes"),
        Some(written.to_string()),
        "{:?}",
        line.fields
    );
}
