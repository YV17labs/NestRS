use std::sync::Arc;
use std::time::Duration;

use features::notifications::{Column, Entity, NotificationsQueue, NotifyCommand};
use features::posts::PostPublishedMail;
use features::testing::{RedisDatabase, connection};
use nest_rs::core::module;
use nest_rs::i18n::current_locale;
use nest_rs::mail::{MailAttachment, MailQueue};
use nest_rs::queue::{Jobs, PushReceipt, QueueWorker};
use nest_rs::redis::RedisQueueModule;
use nest_rs::schedule::Scheduler;
use nest_rs::testing::{HeadlessApp, wait_until};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use uuid::Uuid;
use worker::WorkerModule;

#[module(imports = [RedisQueueModule])]
struct SuitesProducer;

fn jobs(app: &HeadlessApp) -> Arc<Jobs> {
    app.container()
        .get::<Jobs>()
        .expect("RedisQueueModule bound the jobs handle")
}

async fn notify(app: &HeadlessApp, org_id: Uuid) -> PushReceipt {
    jobs(app)
        .push(
            NotificationsQueue,
            NotifyCommand {
                org_id,
                message: format!("for {org_id}"),
            },
        )
        .await
        .expect("enqueue a notification")
}

async fn notifications(conn: &DatabaseConnection, org_id: Uuid) -> u64 {
    Entity::find()
        .filter(Column::OrgId.eq(org_id))
        .count(conn)
        .await
        .expect("count the org's notifications")
}

#[tokio::test]
async fn the_worker_app_runs_the_jobs_on_its_own_database_and_none_from_the_suites() {
    let worker = HeadlessApp::builder()
        .module::<WorkerModule>()
        .ephemeral_database::<migrations::Migrator>()
        .provide(RedisDatabase::WorkerRuns.config())
        .mail_capture()
        .build_headless()
        .await
        .expect("WorkerModule boots against the throwaway database and its own Redis database");
    let queue = worker
        .spawn_transport(QueueWorker::new())
        .await
        .expect("WorkerModule's QueueWorker configures against Redis");

    let suites = HeadlessApp::builder()
        .module::<SuitesProducer>()
        .build_headless()
        .await
        .expect("a producer boots on the suites' Redis database");
    let foreign = Uuid::now_v7();
    let foreign_job = notify(&suites, foreign).await;
    let ours = Uuid::now_v7();
    notify(&worker, ours).await;
    let author = format!("ada.{}@acme.test", Uuid::now_v7().simple());
    let mail = PostPublishedMail {
        locale: current_locale(),
        author: "Ada",
        title: "Launch",
        copy: MailAttachment::new("post.md", "Big news"),
    }
    .to(&author)
    .expect("the mail is written");
    jobs(&worker)
        .push(MailQueue, mail)
        .await
        .expect("enqueue a mail");

    let conn = connection(worker.container());
    let mut ran = false;
    for _ in 0..60 {
        if notifications(&conn, ours).await == 1 {
            ran = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    wait_until(Duration::from_secs(15), || {
        worker
            .mail()
            .sent::<PostPublishedMail>()
            .iter()
            .any(|mail| mail.to()[0].address() == author)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let stolen = notifications(&conn, foreign).await;

    queue
        .shutdown()
        .await
        .expect("WorkerModule's QueueWorker stops cleanly");
    let waiting = jobs(&suites)
        .cancel(&foreign_job)
        .await
        .expect("the suites' database answers the cancel");

    assert!(ran, "the worker ran the job enqueued on its own database");
    let _ = worker.mail().assert_sent::<PostPublishedMail>(&author);
    assert_eq!(
        (stolen, waiting),
        (0, true),
        "the worker ran a job enqueued on the suites' database"
    );
}

#[tokio::test]
async fn worker_app_binds_the_lock_its_one_replica_purge_claims_through() {
    let worker = HeadlessApp::builder()
        .module::<WorkerModule>()
        .ephemeral_database::<migrations::Migrator>()
        .build_headless()
        .await
        .expect("WorkerModule boots against the throwaway database and Redis");
    let scheduler = worker
        .spawn_transport(Scheduler::new())
        .await
        .expect("the scheduler configures: the purge declared replicas = \"one\" has a lock");
    scheduler
        .shutdown()
        .await
        .expect("the scheduler stops cleanly");
}
