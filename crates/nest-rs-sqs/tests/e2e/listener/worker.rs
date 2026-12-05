//! What the listener's worker promises against SQS.

use std::sync::Mutex;
use std::time::Duration;

use aws_sdk_sqs::types::QueueAttributeName;
use nest_rs_core::{injectable, module};
use nest_rs_sqs::{
    ForeignMessage, S3EventNotification, SqsListener, SqsListenerConfig, SqsListenerModule,
    SqsListenerWorker, SqsListenersModule, SqsModule,
};
use nest_rs_testing::{HeadlessApp, LogCapture};

/// A notification as S3 sends it for a `PutObject`, its key URL-encoded.
const PUT: &str = r#"{"Records":[{"eventVersion":"2.1","eventSource":"aws:s3","awsRegion":"us-east-1","eventTime":"2026-12-05T10:00:00.000Z","eventName":"ObjectCreated:Put","userIdentity":{"principalId":"AWS:EXAMPLE"},"requestParameters":{"sourceIPAddress":"127.0.0.1"},"responseElements":{"x-amz-request-id":"C3D13FE58DE4C810","x-amz-id-2":"FMyUVURIY8"},"s3":{"s3SchemaVersion":"1.0","configurationId":"uploads","bucket":{"name":"ledger-uploads","ownerIdentity":{"principalId":"EXAMPLE"},"arn":"arn:aws:s3:::ledger-uploads"},"object":{"key":"2026/Q4+statement%C3%A9.csv","size":2048,"eTag":"d41d8cd98f00b204e9800998ecf8427e","sequencer":"0055AED6DCD90281E5"}}}]}"#;

/// The test event S3 sends once a bucket's notification is set up.
const TEST_EVENT: &str = r#"{"Service":"Amazon S3","Event":"s3:TestEvent","Time":"2026-12-05T10:00:00.000Z","Bucket":"ledger-uploads","RequestId":"5582815E1AEA5ADF","HostId":"8cLeGAmw098X5cv4"}"#;

/// The body the failing listener is sent, which no line may quote.
const SECRET_BODY: &str = "sk_live_never_logged";

/// A queue created afresh, empty.
async fn fresh_queue(name: &str) -> String {
    let sdk = crate::sdk();
    if let Ok(found) = sdk.get_queue_url().queue_name(name).send().await
        && let Some(url) = found.queue_url
    {
        let _ = sdk.delete_queue().queue_url(url).send().await;
    }
    sdk.create_queue()
        .queue_name(name)
        .send()
        .await
        .expect("the queue is created")
        .queue_url
        .expect("a queue URL")
}

/// How many messages `url` still holds, visible or not.
async fn held(url: &str) -> u64 {
    let attributes = crate::sdk()
        .get_queue_attributes()
        .queue_url(url)
        .attribute_names(QueueAttributeName::ApproximateNumberOfMessages)
        .attribute_names(QueueAttributeName::ApproximateNumberOfMessagesNotVisible)
        .send()
        .await
        .expect("the queue's attributes")
        .attributes
        .unwrap_or_default();
    [
        QueueAttributeName::ApproximateNumberOfMessages,
        QueueAttributeName::ApproximateNumberOfMessagesNotVisible,
    ]
    .iter()
    .filter_map(|name| attributes.get(name)?.parse::<u64>().ok())
    .sum()
}

/// Wait until `done` holds, at most `within`.
async fn until(within: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < deadline {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    done()
}

static IMPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Records the key of every object an S3 notification names, and answers the
/// test event `Ok`.
#[injectable]
#[derive(Default)]
struct UploadsListener;

impl SqsListener for UploadsListener {
    const QUEUE: &'static str = "nestrs-e2e-listener-uploads";

    async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
        match S3EventNotification::parse(&message)? {
            S3EventNotification::Test { bucket } => {
                IMPORTED.lock().unwrap().push(format!("test:{bucket}"));
            }
            S3EventNotification::Records(records) => {
                for record in records {
                    IMPORTED
                        .lock()
                        .unwrap()
                        .push(format!("{}/{}", record.bucket, record.key));
                }
            }
            _ => anyhow::bail!("an S3 notification this listener does not know"),
        }
        Ok(())
    }
}

#[module(
    providers = [UploadsListener],
    imports = [
        SqsModule::for_root(crate::sqs_config(Duration::from_secs(5))),
        SqsListenerModule<UploadsListener>,
    ],
)]
struct UploadsModule;

/// A handled S3 notification — and S3's test event — is deleted from the
/// queue, its key read URL-decoded.
#[tokio::test]
async fn a_handled_message_is_deleted() {
    let url = fresh_queue(UploadsListener::QUEUE).await;
    for body in [TEST_EVENT, PUT] {
        crate::sdk()
            .send_message()
            .queue_url(&url)
            .message_body(body)
            .send()
            .await
            .expect("sent");
    }
    let app = HeadlessApp::builder()
        .module::<UploadsModule>()
        .build_headless()
        .await
        .expect("the app boots");
    app.init().await.expect("init");
    let worker = app
        .spawn_transport(SqsListenerWorker::<UploadsListener>::new())
        .await
        .expect("the listener starts");
    assert!(
        until(Duration::from_secs(15), || IMPORTED.lock().unwrap().len()
            == 2)
        .await,
        "both messages handled: {:?}",
        IMPORTED.lock().unwrap()
    );
    let mut imported = IMPORTED.lock().unwrap().clone();
    imported.sort();
    assert_eq!(
        imported,
        [
            "ledger-uploads/2026/Q4 statementé.csv",
            "test:ledger-uploads"
        ]
    );
    let mut empty = false;
    for _ in 0..50 {
        if held(&url).await == 0 {
            empty = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(empty, "a handled message is deleted");
    worker.shutdown().await.expect("the listener stops");
    app.close().await;
}

static RECEIVED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Fails every message, recording each delivery's receive count.
#[injectable]
#[derive(Default)]
struct FailingListener;

impl SqsListener for FailingListener {
    const QUEUE: &'static str = "nestrs-e2e-listener-failing";

    async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
        RECEIVED.lock().unwrap().push(message.receive_count());
        anyhow::bail!("the ledger refused the upload")
    }
}

#[module(
    providers = [FailingListener],
    imports = [
        SqsModule::for_root(crate::sqs_config(Duration::from_secs(1))),
        SqsListenersModule::for_root(SqsListenerConfig {
            lease: Duration::from_secs(2),
            ..SqsListenerConfig::default()
        }),
        SqsListenerModule<FailingListener>,
    ],
)]
struct FailingModule;

/// A failed message stays on the queue and is delivered again once its lease
/// lapses, its receive count grown; its failure is said with its chain, and
/// its body never.
#[tokio::test]
async fn a_failed_message_is_delivered_again() {
    let logs = LogCapture::install();
    let url = fresh_queue(FailingListener::QUEUE).await;
    crate::sdk()
        .send_message()
        .queue_url(&url)
        .message_body(SECRET_BODY)
        .send()
        .await
        .expect("sent");
    let app = HeadlessApp::builder()
        .module::<FailingModule>()
        .build_headless()
        .await
        .expect("the app boots");
    app.init().await.expect("init");
    let worker = app
        .spawn_transport(SqsListenerWorker::<FailingListener>::new())
        .await
        .expect("the listener starts");
    assert!(
        until(Duration::from_secs(15), || RECEIVED.lock().unwrap().len()
            >= 2)
        .await,
        "delivered again: {:?}",
        RECEIVED.lock().unwrap()
    );
    worker.shutdown().await.expect("the listener stops");
    let counts = RECEIVED.lock().unwrap().clone();
    assert_eq!(counts[..2], [1, 2], "{counts:?}");
    assert_eq!(held(&url).await, 1, "a failed message is never deleted");
    let failures = logs.find(
        nest_rs_queue::TARGET,
        "queue message failed; it is delivered again once its lease lapses",
    );
    assert_eq!(failures.len(), counts.len(), "said once per delivery");
    assert!(
        failures[0]
            .field("error")
            .is_some_and(|error| error.contains("the ledger refused the upload")),
        "{failures:?}"
    );
    // The AWS SDK's own `trace` events quote what SQS answered, and a
    // capture applies none of the framework's library clamps, which
    // `client.rs` holds: the framework's lines are what is held here.
    let quoting: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|event| event.target.starts_with("nest_rs") && event.quotes(SECRET_BODY))
        .map(|event| (event.target.clone(), event.message.clone()))
        .collect();
    assert!(quoting.is_empty(), "no line quotes the body: {quoting:?}");
    app.close().await;
}

/// Listens on a queue no deployment created.
#[injectable]
#[derive(Default)]
struct MissingListener;

impl SqsListener for MissingListener {
    const QUEUE: &'static str = "nestrs-e2e-listener-never-created";

    async fn handle(&self, _: ForeignMessage) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(
    providers = [MissingListener],
    imports = [
        SqsModule::for_root(crate::sqs_config(Duration::from_secs(5))),
        SqsListenerModule<MissingListener>,
    ],
)]
struct MissingModule;

/// A listener on a queue SQS does not hold fails the boot naming the queue.
#[tokio::test]
async fn a_missing_queue_fails_the_boot_naming_it() {
    let app = HeadlessApp::builder()
        .module::<MissingModule>()
        .build_headless()
        .await
        .expect("the container builds");
    app.init().await.expect("init");
    let Err(refused) = app
        .spawn_transport(SqsListenerWorker::<MissingListener>::new())
        .await
    else {
        panic!("a missing queue must fail the boot");
    };
    let rendered = format!("{refused:#}");
    assert!(
        rendered.contains("nestrs-e2e-listener-never-created")
            && rendered.contains("MissingListener"),
        "{rendered}"
    );
    app.close().await;
}

/// The module attaches one transport per listener, named for its queue.
#[tokio::test]
async fn the_module_attaches_the_listeners_transport() {
    let app = HeadlessApp::builder()
        .module::<MissingModule>()
        .build_headless()
        .await
        .expect("the container builds");
    assert!(
        app.attached_transports()
            .contains(&"sqs-listener nestrs-e2e-listener-never-created".to_owned()),
        "{:?}",
        app.attached_transports()
    );
    app.close().await;
}

static REDELIVERED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Fails every message under a lease of its own, two seconds, where the
/// instance keeps the thirty-second default.
#[injectable]
#[derive(Default)]
struct BriefListener;

impl SqsListener for BriefListener {
    const QUEUE: &'static str = "nestrs-e2e-listener-brief";
    const LEASE: Option<Duration> = Some(Duration::from_secs(2));

    async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
        REDELIVERED.lock().unwrap().push(message.receive_count());
        anyhow::bail!("the ledger refused the upload")
    }
}

#[module(
    providers = [BriefListener],
    imports = [
        SqsModule::for_root(crate::sqs_config(Duration::from_secs(1))),
        SqsListenerModule<BriefListener>,
    ],
)]
struct BriefModule;

/// A listener's own lease is the one its messages are received under: a
/// failed message comes back within a few seconds, where the instance's
/// thirty-second lease would hold it past the wait.
#[tokio::test]
async fn a_listener_s_own_lease_overrides_the_instance_s() {
    let _logs = LogCapture::install();
    let url = fresh_queue(BriefListener::QUEUE).await;
    crate::sdk()
        .send_message()
        .queue_url(&url)
        .message_body("{}")
        .send()
        .await
        .expect("sent");
    let app = HeadlessApp::builder()
        .module::<BriefModule>()
        .build_headless()
        .await
        .expect("the app boots");
    app.init().await.expect("init");
    let worker = app
        .spawn_transport(SqsListenerWorker::<BriefListener>::new())
        .await
        .expect("the listener starts");
    // The bound is the instance lease's own thirty seconds: delivered again
    // before it, the listener's lease held.
    let again = until(Duration::from_secs(20), || {
        REDELIVERED.lock().unwrap().len() >= 2
    })
    .await;
    worker.shutdown().await.expect("the listener stops");
    app.close().await;
    assert!(again, "delivered again: {:?}", REDELIVERED.lock().unwrap());
}
