//! Covers `src/queue/processor.rs` end to end: a mail is sent exactly when the
//! unit that pushed it committed, and once, whichever worker finishes it.

use std::time::Duration;

use nest_rs_core::{Secret, Transport, anyhow, module};
use nest_rs_encryption::{EncryptionConfig, EncryptionKey};
use nest_rs_mail::{MailConfig, MailMessage, MailQueue, MailQueueModule, mail};
use nest_rs_queue::{
    Jobs, OutboxRelay, PushReceipt, QueueConfig, QueueError, QueueOutboxConfig, QueueWorker,
};
use nest_rs_redis::{RedisConfig, RedisQueueConfig, RedisQueueModule};
use nest_rs_seaorm::SeaOrmDatabaseModule;
use nest_rs_seaorm::queue::OutboxMigration;
use nest_rs_testing::{HeadlessApp, TestAppBuilder, TestAuthority, url_on, wait_until};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::{MigrationTrait, MigratorTrait};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::smtp_peer::SmtpPeer;

/// How long a test waits for Postgres, Valkey or the relay.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long a killed worker's job stays held.
const LEASE: Duration = Duration::from_secs(1);

/// The logical databases of the suite's Valkey, one per test, which
/// nest-rs-redis's e2e keeps apart from every other suite's.
const DB_KILLED: u8 = 17;
const DB_ROLLED_BACK: u8 = 18;

#[mail(subject = "Your order has shipped", text = "It left today.")]
struct OrderShippedMail;

#[mail(
    subject = "Reset your password",
    text = "Open https://acme.test/reset/{token}",
    secrets(token)
)]
struct PasswordResetMail {
    token: Secret<String>,
}

/// The app a unit pushes from, whose worker sends too.
#[module(imports = [SeaOrmDatabaseModule, RedisQueueModule, MailQueueModule])]
struct OrdersModule;

/// A worker alone, reaching no database.
#[module(imports = [RedisQueueModule, MailQueueModule])]
struct WorkerModule;

/// The outbox's table and nothing else.
struct OutboxMigrator;

impl MigratorTrait for OutboxMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(OutboxMigration)]
    }
}

/// The suite's Valkey on `database`, whatever the variable naming it says.
fn valkey(database: u8) -> RedisConfig {
    let url = nest_rs_config::ConfigService::for_namespace("redis")
        .get("URL")
        .expect("a readable Redis URL")
        .unwrap_or_else(|| "rediss://valkey-standalone:6379".into());
    RedisConfig {
        url: url_on(&url, database).into(),
        connect_timeout: Duration::from_millis(500),
        ..RedisConfig::default()
    }
}

/// An app sending through `peer`, its jobs on `database`.
fn app(peer: &SmtpPeer, authority: &TestAuthority, database: u8) -> TestAppBuilder {
    HeadlessApp::builder()
        .provide(MailConfig {
            url: peer.url(),
            from: "no-reply@acme.test".parse().ok(),
            tls: authority.client_tls(),
            ..MailConfig::default()
        })
        .provide(EncryptionConfig {
            key: Some(EncryptionKey::new([7; 32])),
            ..EncryptionConfig::default()
        })
        .provide(valkey(database))
        .provide(RedisQueueConfig { lease: LEASE })
        .provide(QueueConfig {
            shutdown_timeout: Duration::from_secs(2),
        })
        .provide(QueueOutboxConfig {
            sweep_interval: Duration::from_millis(100),
            ..QueueOutboxConfig::default()
        })
}

/// The app a unit pushes from, on a database of its own.
async fn orders(peer: &SmtpPeer, authority: &TestAuthority, database: u8) -> HeadlessApp {
    let app = app(peer, authority, database)
        .module::<OrdersModule>()
        .ephemeral_database::<OutboxMigrator>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    app.init().await.expect("its hooks run");
    app
}

async fn peer(authority: &TestAuthority) -> SmtpPeer {
    SmtpPeer::implicit_tls(&authority.server(&["localhost", "127.0.0.1"])).await
}

/// An address no earlier run wrote to: a run killed mid-job leaves its mail
/// behind for the next.
fn recipient() -> String {
    format!("ada.{}@acme.test", Uuid::now_v7().simple())
}

fn shipped(to: &str) -> MailMessage {
    OrderShippedMail.to(to).expect("a mail")
}

/// A transport of `app`'s on a task a test can kill where it stands.
async fn serving<T: Transport>(
    app: &HeadlessApp,
    mut transport: T,
) -> JoinHandle<anyhow::Result<()>> {
    transport
        .configure(app.container())
        .await
        .expect("the transport configures");
    tokio::spawn(Box::new(transport).serve(CancellationToken::new()))
}

/// The job of each record `app`'s outbox keeps and its text, oldest first.
async fn kept(app: &HeadlessApp) -> Vec<(String, String)> {
    app.container()
        .get::<DatabaseConnection>()
        .expect("the app's pool is its own database")
        .query_all_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT job_id::text AS id, sealed FROM nestrs_outbox ORDER BY seq",
        ))
        .await
        .expect("the store is read")
        .iter()
        .map(|row| {
            let read = |column| row.try_get::<String>("", column).expect("a text");
            (read("id"), read("sealed"))
        })
        .collect()
}

/// The Message-ID of each mail `peer` accepted for `to`.
fn received(peer: &SmtpPeer, to: &str) -> Vec<String> {
    peer.messages()
        .iter()
        .filter(|mail| mail.to.iter().any(|recipient| recipient == to))
        .map(|mail| {
            mail.data
                .lines()
                .find_map(|line| line.strip_prefix("Message-ID: "))
                .expect("a mail has a Message-ID")
                .to_owned()
        })
        .collect()
}

/// The Message-ID the job `receipt` names is sent under.
fn message_id(receipt: &PushReceipt) -> String {
    format!("<{}@acme.test>", receipt.id())
}

/// Whether `peer` was asked to take the text of a mail for `to`.
fn asked(peer: &SmtpPeer, to: &str) -> bool {
    peer.commands().iter().any(|session| {
        session
            .iter()
            .skip_while(|line| !line.contains(to))
            .any(|line| line == "DATA")
    })
}

#[tokio::test]
async fn a_worker_killed_after_the_commit_leaves_its_mail_to_the_next_which_sends_it_once() {
    let authority = TestAuthority::new();
    let peer = peer(&authority).await;
    peer.hold("DATA");
    let to = recipient();

    let orders = orders(&peer, &authority, DB_KILLED).await;
    let jobs = orders.container().get::<Jobs>().expect("provided");
    let receipt = orders
        .system_unit(|| async { jobs.push(MailQueue, shipped(&to)).await })
        .await
        .expect("the unit commits");
    let relay = serving(&orders, OutboxRelay::new()).await;
    let worker = serving(&orders, QueueWorker::new()).await;
    wait_until(PATIENCE, || asked(&peer, &to)).await;
    for killed in [worker, relay] {
        killed.abort();
        let _ = killed.await;
    }
    peer.release();

    let next = app(&peer, &authority, DB_KILLED)
        .module::<WorkerModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    next.init().await.expect("its hooks run");
    next.spawn_transport(QueueWorker::new())
        .await
        .expect("the next worker serves");
    wait_until(PATIENCE, || !received(&peer, &to).is_empty()).await;
    // A delivery left behind would lapse, and be taken again, within these.
    tokio::time::sleep(LEASE * 2).await;
    assert_eq!(received(&peer, &to), [message_id(&receipt)]);

    next.close().await;
    orders.close().await;
}

#[tokio::test]
async fn a_unit_rolled_back_sends_nothing_and_one_committed_sends_its_reset_link_once() {
    let authority = TestAuthority::new();
    let peer = peer(&authority).await;
    let to = recipient();

    let orders = orders(&peer, &authority, DB_ROLLED_BACK).await;
    let jobs = orders.container().get::<Jobs>().expect("provided");
    let reset = || {
        PasswordResetMail {
            token: "marked".into(),
        }
        .to(to.as_str())
        .expect("a mail")
    };
    let rolled_back: Result<(), QueueError> = orders
        .system_unit(|| async {
            jobs.push(MailQueue, reset()).await?;
            Err(QueueError::backend(std::io::Error::other(
                "changed its mind",
            )))
        })
        .await;
    rolled_back.expect_err("the unit rolls back");
    let receipt = orders
        .system_unit(|| async { jobs.push(MailQueue, reset()).await })
        .await
        .expect("the unit commits");
    let kept_now = kept(&orders).await;
    let [(job, sealed)] = kept_now.as_slice() else {
        panic!("one record: {kept_now:?}");
    };
    assert_eq!(*job, receipt.id().to_string());
    assert!(!sealed.contains("marked"), "{sealed}");

    orders
        .spawn_transport(OutboxRelay::new())
        .await
        .expect("the relay serves");
    orders
        .spawn_transport(QueueWorker::new())
        .await
        .expect("the worker serves");
    wait_until(PATIENCE, || !received(&peer, &to).is_empty()).await;
    tokio::time::sleep(LEASE).await;
    assert_eq!(received(&peer, &to), [message_id(&receipt)]);
    let mails = peer.messages();
    let mail = mails.iter().find(|mail| mail.to.contains(&to));
    let text = &mail.expect("accepted").data;
    assert!(text.contains("https://acme.test/reset/marked"), "{text}");
    assert!(kept(&orders).await.is_empty(), "every record was filed");

    orders.close().await;
}
