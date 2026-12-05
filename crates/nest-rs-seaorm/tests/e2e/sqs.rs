//! An SQS listener over `SeaOrmDatabaseModule`, against the suite's Postgres
//! and the SQS server at `<PREFIX>_SQS__ENDPOINT`: each message runs as a unit
//! of work through the bound `dyn UnitOfWork`, its `Repo` writes committed when
//! the handler answers `Ok` and rolled back when it fails — the message then
//! delivered again once its lease lapses.

use std::sync::Mutex;
use std::time::Duration;

use nest_rs_config::Surface;
use nest_rs_core::{injectable, module};
use nest_rs_seaorm::{Repo, SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmModule};
use nest_rs_sqs::{
    ForeignMessage, SqsClient, SqsConfig, SqsListener, SqsListenerModule, SqsListenerWorker,
    SqsModule,
};
use nest_rs_testing::{HeadlessApp, wait_for};

mod imported {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "sqs_listener_unit_imported")]
    pub(super) struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// Where the suite's SQS listens: CI's moto, or a local one.
fn sqs_config() -> SqsConfig {
    let endpoint = nest_rs_config::ConfigService::for_namespace("sqs")
        .get("ENDPOINT")
        .expect("the endpoint's variable reads")
        .unwrap_or_else(|| "http://127.0.0.1:9324".into());
    SqsConfig {
        region: Some("us-east-1".into()),
        endpoint: Some(endpoint),
        allow_http: Surface::Open,
        access_key_id: "test".to_owned().into(),
        secret_access_key: "test".to_owned().into(),
        operation_timeout: Duration::from_secs(1),
        ..SqsConfig::default()
    }
}

/// The receive count of every delivery the listener handled.
static HANDLED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Writes a row through `Repo`, then fails a message's first delivery and
/// answers every later one `Ok`.
#[injectable]
#[derive(Default)]
struct ImportListener;

impl SqsListener for ImportListener {
    const QUEUE: &'static str = "nestrs-e2e-seaorm-listener";
    const LEASE: Option<Duration> = Some(Duration::from_secs(2));

    async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
        Repo::<imported::Entity>::insert_unscoped(imported::ActiveModel::default()).await?;
        HANDLED.lock().unwrap().push(message.receive_count());
        anyhow::ensure!(
            message.receive_count() > 1,
            "the ledger refused the import after writing"
        );
        Ok(())
    }
}

#[module(
    imports = [
        SeaOrmModule::for_root(SeaOrmConfig {
            url: crate::harness::url().into(),
            ..Default::default()
        }),
        SeaOrmDatabaseModule,
        SqsModule::for_root(sqs_config()),
        SqsListenerModule<ImportListener>,
    ],
    providers = [ImportListener],
)]
struct ListenerModule;

/// A message whose handler fails after writing leaves no row, and is
/// delivered again; the delivery answering `Ok` commits its row and deletes
/// the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listener_commits_what_an_ok_handler_wrote_and_rolls_back_a_failed_one() {
    let conn = crate::harness::connect().await;
    crate::harness::fresh_table(&conn, "sqs_listener_unit_imported").await;
    let app = HeadlessApp::builder()
        .module::<ListenerModule>()
        .build_headless()
        .await
        .expect("the listener's app boots over Postgres");
    app.init().await.expect("init");
    let sdk = app
        .container()
        .get::<SqsClient>()
        .expect("the SQS client")
        .sdk()
        .clone();
    if let Ok(found) = sdk
        .get_queue_url()
        .queue_name(ImportListener::QUEUE)
        .send()
        .await
        && let Some(url) = found.queue_url
    {
        sdk.delete_queue()
            .queue_url(url)
            .send()
            .await
            .expect("the suite empties the queue it names");
    }
    let url = sdk
        .create_queue()
        .queue_name(ImportListener::QUEUE)
        .send()
        .await
        .expect("the queue is created")
        .queue_url
        .expect("a queue URL");
    sdk.send_message()
        .queue_url(&url)
        .message_body("{}")
        .send()
        .await
        .expect("sent");
    let worker = app
        .spawn_transport(SqsListenerWorker::<ImportListener>::new())
        .await
        .expect("the listener starts");

    // The second delivery comes once the first's two-second lease lapsed.
    wait_for(Duration::from_secs(20), || async {
        HANDLED.lock().unwrap().len() >= 2
    })
    .await;
    let mut deleted = false;
    for _ in 0..50 {
        let held = sdk
            .get_queue_attributes()
            .queue_url(&url)
            .attribute_names(aws_sdk_sqs::types::QueueAttributeName::ApproximateNumberOfMessages)
            .attribute_names(
                aws_sdk_sqs::types::QueueAttributeName::ApproximateNumberOfMessagesNotVisible,
            )
            .send()
            .await
            .expect("the queue's attributes")
            .attributes
            .unwrap_or_default()
            .values()
            .filter_map(|count| count.parse::<u64>().ok())
            .sum::<u64>();
        if held == 0 {
            deleted = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    worker.shutdown().await.expect("the listener stops");
    app.close().await;

    assert_eq!(HANDLED.lock().unwrap()[..2], [1, 2]);
    assert_eq!(
        crate::harness::committed_rows(&conn, "sqs_listener_unit_imported").await,
        1,
        "the failed delivery's row rolled back, the handled one's committed",
    );
    assert!(deleted, "the handled message is deleted");
}
