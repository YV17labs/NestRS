//! The indicator `SqsModule` attaches (`src/health/`), against the suite's
//! SQS: it reads up before the client reached a queue and once it reached one,
//! and down, naming `sqs`, once a queue it reached is gone — liveness waiting
//! on none of it.

use std::time::Duration;

use nest_rs_core::module;
use nest_rs_health::HealthModule;
use nest_rs_queue::{Destination, Jobs, QueueError, QueueName};
use nest_rs_sqs::{SqsModule, SqsQueueModule};
use nest_rs_testing::{TestApp, TestJson};

/// The queue the probed app pushes to, named for this case alone.
const QUEUE: &str = "nestrs-e2e-health";

struct Probed;

impl Destination for Probed {
    type Job = ();

    fn queue_name(&self) -> Result<QueueName, QueueError> {
        QueueName::new(QUEUE)
    }
}

#[module(imports = [
    HealthModule,
    SqsModule::for_root(crate::sqs_config(Duration::from_secs(5))),
    SqsQueueModule,
])]
struct ProbedModule;

/// That `report` lists `sqs` in `bucket`, reading `status`.
fn assert_reads(report: &TestJson, bucket: &str, status: &str) {
    report
        .value()
        .object()
        .get(bucket)
        .object()
        .get("sqs")
        .object()
        .get("status")
        .assert_string(status);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_indicator_reads_every_queue_the_client_reached_and_down_once_one_is_gone() {
    let created = crate::sdk()
        .create_queue()
        .queue_name(QUEUE)
        .send()
        .await
        .expect("the suite creates the probed queue");
    let url = created.queue_url.expect("a created queue has a URL");
    let app = TestApp::for_module::<ProbedModule>()
        .await
        .unwrap_or_else(|refused| panic!("boots: {refused:#}"));
    for probe in ["/health/ready", "/health/startup"] {
        let answer = app.http().get(probe).send().await;
        answer.assert_status_is_ok();
        assert_reads(&answer.json().await, "info", "up");
    }

    let jobs = app.container().get::<Jobs>().expect("the binding's Jobs");
    jobs.push(Probed, ())
        .await
        .expect("the push reaches the queue");
    let reached = app.http().get("/health/ready").send().await;
    reached.assert_status_is_ok();
    assert_reads(&reached.json().await, "info", "up");

    crate::sdk()
        .delete_queue()
        .queue_url(url)
        .send()
        .await
        .expect("the suite deletes the probed queue");
    for probe in ["/health/ready", "/health/startup"] {
        let answer = app.http().get(probe).send().await;
        assert_eq!(answer.0.status().as_u16(), 503, "{probe}");
        assert_reads(&answer.json().await, "error", "down");
    }
    app.http()
        .get("/health/live")
        .send()
        .await
        .assert_status_is_ok();
}
