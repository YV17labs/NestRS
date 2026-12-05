//! What the binding promises beside the kit.

use std::time::Duration;

use nest_rs_core::module;
use nest_rs_queue::{Destination, Jobs, QueueError, QueueName};
use nest_rs_sqs::{SqsModule, SqsQueueModule};
use nest_rs_testing::HeadlessApp;

#[module(imports = [SqsModule::for_root(crate::sqs_config(Duration::from_secs(5))), SqsQueueModule])]
struct ProducerModule;

/// A queue no deployment created.
struct Missing;

impl Destination for Missing {
    type Job = ();

    fn queue_name(&self) -> Result<QueueName, QueueError> {
        QueueName::new("nestrs-e2e-never-created")
    }
}

/// A push to a queue SQS does not hold fails naming the queue to create.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_push_to_a_missing_queue_names_the_queue_to_create() {
    // The kit's cases share this process and read the global subscriber.
    let _logs = nest_rs_testing::LogCapture::install_global();
    let app = HeadlessApp::builder()
        .module::<ProducerModule>()
        .build_headless()
        .await
        .expect("the app boots: no queue is reached before a call");
    app.init().await.expect("init");
    let jobs = app
        .container()
        .get::<Jobs>()
        .expect("the binding provides the port's Jobs");
    let refused = jobs
        .push(Missing, ())
        .await
        .expect_err("the queue does not exist");
    let rendered = nest_rs_core::error_message(&refused);
    assert!(
        rendered.contains("nestrs-e2e-never-created") && rendered.contains("-dlq"),
        "{rendered}"
    );
}
