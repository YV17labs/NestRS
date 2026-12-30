//! The composition witness: the documented import, booted, answering.

use nest_rs_core::module;
use nest_rs_health::HealthModule;
use nest_rs_testing::TestApp;

#[module(imports = [HealthModule])]
struct AppModule;

#[tokio::test]
async fn the_documented_import_mounts_the_three_probes() {
    let app = TestApp::for_module::<AppModule>()
        .await
        .expect("the documented wiring boots");

    for probe in ["live", "ready", "startup"] {
        app.http()
            .get(format!("/health/{probe}"))
            .send()
            .await
            .assert_status_is_ok();
    }
}

#[tokio::test]
async fn each_probe_is_documented_under_one_health_tag() {
    let app = TestApp::for_module::<AppModule>()
        .await
        .expect("the documented wiring boots");

    let routes: Vec<_> = nest_rs_core::Discovery::new(app.container())
        .meta::<nest_rs_http::HttpControllerMeta>()
        .into_iter()
        .flat_map(|d| d.meta.routes().to_vec())
        .collect();
    assert_eq!(routes.len(), 3, "the three probes");
    for route in &routes {
        assert_eq!(route.tags(), ["health"], "{}", route.handler());
        assert!(
            route.summary().is_some(),
            "{} has a summary",
            route.handler()
        );
        assert!(
            route.response().is_some(),
            "{} types its report",
            route.handler()
        );
        assert_eq!(
            route
                .error_responses()
                .iter()
                .map(|(s, _)| *s)
                .collect::<Vec<_>>(),
            [503],
            "{} documents the report a failing probe answers with",
            route.handler(),
        );
    }
}

#[tokio::test]
async fn a_probe_with_no_indicators_reports_healthy() {
    let app = TestApp::for_module::<AppModule>()
        .await
        .expect("the documented wiring boots");

    let body = app
        .http()
        .get("/health/live")
        .send()
        .await
        .0
        .into_body()
        .into_string()
        .await
        .unwrap_or_default();
    assert!(
        body.contains("\"status\""),
        "the probe body carries a status an orchestrator can read: {body}",
    );
}

mod under_a_global_prefix {
    use nest_rs_core::module;
    use nest_rs_health::HealthModule;
    use nest_rs_http::{HttpConfig, HttpModule};
    use nest_rs_testing::{LogCapture, TestApp};

    pub(super) fn prefixed_http() -> nest_rs_http::HttpSetup {
        HttpModule::for_root(HttpConfig {
            global_prefix: Some("/api/v1".into()),
            ..HttpConfig::default()
        })
    }

    #[module(imports = [prefixed_http(), HealthModule])]
    struct PrefixedApp;

    #[tokio::test]
    async fn the_probes_move_with_the_prefix_and_the_boot_says_where() {
        let logs = LogCapture::install();
        let app = TestApp::for_module::<PrefixedApp>()
            .await
            .expect("the prefixed wiring boots");

        let event = logs.expect_one(
            nest_rs_health::TARGET,
            "health probes are served under the HTTP global prefix",
        );
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("prefix").as_deref(), Some("/api/v1"));
        let served = event.field("served").unwrap_or_default();
        for probe in ["live", "ready", "startup"] {
            let path = format!("/api/v1/health/{probe}");
            assert!(
                served.contains(&path),
                "the line names the path the kubelet must call: {served}",
            );
            app.http().get(&path).send().await.assert_status_is_ok();
        }

        app.http()
            .get("/health/live")
            .send()
            .await
            .assert_status(nest_rs_http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_unprefixed_app_says_nothing() {
        let logs = LogCapture::install();
        let _app = TestApp::for_module::<super::AppModule>()
            .await
            .expect("the documented wiring boots");
        assert!(
            logs.find(
                nest_rs_health::TARGET,
                "health probes are served under the HTTP global prefix",
            )
            .is_empty(),
            "no prefix, no line: {:#?}",
            logs.events(),
        );
    }
}

/// A probe's access line: at `debug` while it answers `2xx`, at `info` as any
/// other request's line otherwise, so a healthy pod's kubelet fills no console.
mod its_line {
    use nest_rs_core::{injectable, module};
    use nest_rs_health::{HealthModule, indicators};
    use nest_rs_testing::{LogCapture, TestApp};

    #[injectable]
    #[derive(Default)]
    struct UnreadyIndicator;

    #[indicators]
    impl UnreadyIndicator {
        #[readiness]
        async fn upstream_reachable(&self) -> Result<(), std::io::Error> {
            Err(std::io::Error::other("the upstream refused"))
        }
    }

    #[module(imports = [HealthModule], providers = [UnreadyIndicator])]
    struct UnreadyApp;

    #[module(imports = [super::under_a_global_prefix::prefixed_http(), HealthModule])]
    struct PrefixedApp;

    /// The level and status of the one access line `path` filed in `M`.
    async fn line_of<M: nest_rs_core::Module>(path: &str) -> (String, Option<String>) {
        let logs = LogCapture::install();
        let app = TestApp::for_module::<M>().await.expect("the probes boot");
        drop(
            app.http()
                .get(path)
                .send()
                .await
                .0
                .into_body()
                .into_string()
                .await,
        );
        let line = logs.expect_one(
            nest_rs_core::operation_log::TARGET,
            nest_rs_http::unit::REQUEST.name(),
        );
        (line.level.clone(), line.field("status"))
    }

    #[tokio::test]
    async fn a_probe_answering_2xx_files_its_line_at_debug() {
        assert_eq!(
            line_of::<UnreadyApp>("/health/live").await,
            ("debug".to_owned(), Some("200".to_owned())),
        );
    }

    /// A route in the open like any other: what asks it is on its line.
    #[tokio::test]
    async fn an_attack_is_traced_to_its_source_by_the_line_of_a_probe() {
        for path in ["/health/live", "/health/ready"] {
            let logs = LogCapture::install();
            let app = TestApp::for_module::<UnreadyApp>()
                .await
                .expect("the probes boot");
            let answered = app
                .http()
                .get(path)
                .peer_addr("203.0.113.7:40000".parse().expect("a socket address"))
                .header("user-agent", "kube-probe/1.33")
                .send()
                .await;
            drop(answered.0.into_body().into_string().await);
            let line = logs.expect_one(
                nest_rs_core::operation_log::TARGET,
                nest_rs_http::unit::REQUEST.name(),
            );
            assert_eq!(
                (line.field("client_ip"), line.field("user_agent")),
                (
                    Some("203.0.113.7".to_owned()),
                    Some("kube-probe/1.33".to_owned())
                ),
                "{path}: {:?}",
                line.fields,
            );
        }
    }

    #[tokio::test]
    async fn a_probe_answering_otherwise_files_its_line_at_info() {
        assert_eq!(
            line_of::<UnreadyApp>("/health/ready").await,
            ("info".to_owned(), Some("503".to_owned())),
        );
    }

    #[tokio::test]
    async fn a_probe_is_read_at_the_path_the_global_prefix_moved_it_to() {
        assert_eq!(
            line_of::<PrefixedApp>("/api/v1/health/live").await,
            ("debug".to_owned(), Some("200".to_owned())),
        );
    }
}
