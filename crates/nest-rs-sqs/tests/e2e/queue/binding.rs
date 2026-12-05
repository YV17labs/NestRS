//! What the binding promises beside the kit: a missing queue named, and
//! created at a worker's boot only when its config says so.

use std::time::Duration;

use aws_sdk_sqs::types::QueueAttributeName;
use nest_rs_core::{Transport, module};
use nest_rs_queue::{Destination, Jobs, Queue, QueueError, QueueName, QueueWorker};
use nest_rs_sqs::{SqsModule, SqsQueueConfig, SqsQueueModule};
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

/// The queue a worker drains in the creation case, named for it alone.
#[nest_rs_queue::queue(name = "nestrs-e2e-created", job = ())]
struct CreatedQueue;

#[nest_rs_core::injectable]
#[derive(Default)]
struct CreatedProcessor;

#[nest_rs_queue::processor]
impl CreatedProcessor {
    #[process(queue = CreatedQueue)]
    async fn created(&self, _job: ()) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(
    imports = [SqsModule::for_root(crate::sqs_config(Duration::from_secs(5))), SqsQueueModule],
    providers = [CreatedProcessor],
)]
struct CreatingModule;

/// Delete `queue` when SQS holds it.
async fn deleted(queue: &str) {
    if let Ok(found) = crate::sdk().get_queue_url().queue_name(queue).send().await
        && let Some(url) = found.queue_url
    {
        crate::sdk()
            .delete_queue()
            .queue_url(url)
            .send()
            .await
            .expect("the suite deletes the queue it named");
    }
}

/// The boot of a worker draining `CreatedQueue` under `config`.
async fn worker_boot(config: SqsQueueConfig) -> anyhow::Result<()> {
    let app = HeadlessApp::builder()
        .provide(config)
        .module::<CreatingModule>()
        .build_headless()
        .await?;
    app.init().await?;
    QueueWorker::new().configure(app.container()).await
}

/// A worker's boot fails naming a queue SQS does not hold, unless its config
/// opens creating it: then it creates the queue and its dead-letter queue,
/// which keeps a dead letter the fourteen days SQS allows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_creates_the_queues_it_consumes_only_when_its_config_says_so() {
    let _logs = nest_rs_testing::LogCapture::install_global();
    let names = [CreatedQueue::NAME, "nestrs-e2e-created-dlq"];
    for name in names {
        deleted(name).await;
    }
    let refused = worker_boot(SqsQueueConfig::default())
        .await
        .expect_err("the queue does not exist and creating it is off");
    let rendered = format!("{refused:#}");
    assert!(
        rendered.contains(CreatedQueue::NAME) && rendered.contains("CREATE_QUEUES"),
        "{rendered}"
    );
    for name in names {
        assert!(
            crate::sdk()
                .get_queue_url()
                .queue_name(name)
                .send()
                .await
                .is_err(),
            "{name} was created though creating is off"
        );
    }

    let created = worker_boot(SqsQueueConfig {
        create_queues: true,
        ..SqsQueueConfig::default()
    })
    .await;
    let mut urls = Vec::new();
    for name in names {
        urls.push(
            crate::sdk()
                .get_queue_url()
                .queue_name(name)
                .send()
                .await
                .ok()
                .and_then(|found| found.queue_url),
        );
    }
    let retention = match &urls[1] {
        Some(url) => crate::sdk()
            .get_queue_attributes()
            .queue_url(url)
            .attribute_names(QueueAttributeName::MessageRetentionPeriod)
            .send()
            .await
            .ok()
            .and_then(|read| {
                read.attributes()
                    .and_then(|attributes| {
                        attributes.get(&QueueAttributeName::MessageRetentionPeriod)
                    })
                    .cloned()
            }),
        None => None,
    };
    for name in names {
        deleted(name).await;
    }
    created.expect("the worker boots, creating its queues");
    assert!(
        urls.iter().all(Option::is_some),
        "both queues exist: {urls:?}"
    );
    assert_eq!(retention.as_deref(), Some("1209600"));
}

/// The prefix the prefixed case's deployment names its queues with.
const STAGE: &str = "nestrs-e2e-stage-";

/// With `QUEUE_PREFIX` set, a worker creates its queue and dead-letter queue
/// under the prefixed names, and a push lands on the prefixed queue: the
/// names the code declares stay bare.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queue_prefix_names_every_queue_the_binding_reaches() {
    let _logs = nest_rs_testing::LogCapture::install_global();
    let physical = [
        format!("{STAGE}{}", CreatedQueue::NAME),
        format!("{STAGE}{}-dlq", CreatedQueue::NAME),
    ];
    for name in &physical {
        deleted(name).await;
    }
    let app = HeadlessApp::builder()
        .provide(nest_rs_sqs::SqsConfig {
            queue_prefix: STAGE.to_owned(),
            ..crate::sqs_config(Duration::from_secs(5))
        })
        .provide(SqsQueueConfig {
            create_queues: true,
            ..SqsQueueConfig::default()
        })
        .module::<CreatingModule>()
        .build_headless()
        .await
        .expect("the app boots");
    app.init().await.expect("init");
    let booted = QueueWorker::new().configure(app.container()).await;
    let pushed = match &booted {
        Ok(()) => app
            .container()
            .get::<Jobs>()
            .expect("the binding's Jobs")
            .push(CreatedQueue, ())
            .await
            .map(drop),
        Err(_) => Ok(()),
    };
    let mut urls = Vec::new();
    for name in &physical {
        urls.push(
            crate::sdk()
                .get_queue_url()
                .queue_name(name)
                .send()
                .await
                .ok()
                .and_then(|found| found.queue_url),
        );
    }
    let received = match &urls[0] {
        Some(url) => crate::sdk()
            .receive_message()
            .queue_url(url)
            .wait_time_seconds(1)
            .send()
            .await
            .ok()
            .map_or(0, |answer| answer.messages().len()),
        None => 0,
    };
    for name in &physical {
        deleted(name).await;
    }
    booted.expect("the worker boots, creating its prefixed queues");
    pushed.expect("the push reaches the prefixed queue");
    assert!(
        urls.iter().all(Option::is_some),
        "both prefixed queues exist: {urls:?}"
    );
    assert_eq!(received, 1, "the job waits on the prefixed queue");
}
