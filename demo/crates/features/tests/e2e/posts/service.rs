use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use features::authz::AuthzAbility;
use features::notifications::{
    Entity as Notifications, NotificationsQueue, NotificationsQueueModule,
};
use features::posts::{
    ActiveModel as PostActive, Entity as Posts, Model, Post, PostError, PostPublishedMail,
    PostStatus, PostsModule, PostsService,
};
use features::testing::{RedisDatabase, connection, seed_org, seed_user};
use features::users::{ActiveModel as UserActive, UserRole};
use features::{Claims, Role, Subject};
use nest_rs::authz::{Ability, AbilityBuilder, AbilityFactory, with_ability};
use nest_rs::core::{async_trait, module, with_ambient};
use nest_rs::database::{
    ExecutorScope, Settlement, TransactionPolicy, UnitOfWork, UnitSpec, run_unit,
};
use nest_rs::encryption::{Encrypter, EncryptionConfig, EncryptionKey};
use nest_rs::i18n::SavedLocale;
use nest_rs::mail::{MailQueue, MailQueueModule};
use nest_rs::queue::{
    Capabilities, Envelope, JobProducer, Jobs, OutboxRelay, PushOptions, Queue, QueueBackend,
    QueueError, QueueName, QueueWorker,
};
use nest_rs::redis::RedisQueueModule;
use nest_rs::seaorm::SeaOrmDatabaseModule;
use nest_rs::testing::{HeadlessApp, LogCapture, TestAppBuilder, locale, wait_until};
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, Set,
    Statement,
};
use uuid::Uuid;

#[module(
    imports = [
        SeaOrmDatabaseModule,
        RedisQueueModule,
        PostsModule,
    ],
)]
struct PublishingHarness;

#[module(
    imports = [
        SeaOrmDatabaseModule,
        RedisQueueModule,
        NotificationsQueueModule,
        MailQueueModule,
    ],
)]
struct NotifyingWorkerHarness;

static REFUSING: QueueBackend = QueueBackend::new("refusing", Capabilities::NONE);

struct RefusingProducer {
    refused: &'static str,
}

#[async_trait]
impl JobProducer for RefusingProducer {
    fn backend(&self) -> &'static QueueBackend {
        &REFUSING
    }

    async fn enqueue(
        &self,
        queue: &QueueName,
        _envelopes: Vec<Envelope>,
        _options: &PushOptions,
    ) -> Result<(), QueueError> {
        if queue.as_str() == self.refused {
            return Err(QueueError::backend(std::io::Error::other(self.refused)));
        }
        Ok(())
    }
}

async fn author(conn: &DatabaseConnection, email: &str) -> (Uuid, Uuid) {
    let org_id = seed_org(conn, "Acme").await;
    let author_id = seed_user(conn, org_id, "Ada", email, UserRole::User).await;
    (org_id, author_id)
}

async fn draft(conn: &DatabaseConnection, org_id: Uuid, author_id: Uuid, title: &str) -> Uuid {
    let id = Uuid::now_v7();
    let now = Utc::now().fixed_offset();
    PostActive {
        id: Set(id),
        org_id: Set(org_id),
        author_id: Set(author_id),
        title: Set(title.into()),
        body: Set("Body".into()),
        status: Set(PostStatus::Draft),
        created_at: Set(now),
        updated_at: Set(now),
        deleted_at: Set(None),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed a draft");
    id
}

async fn stored(conn: &DatabaseConnection, id: Uuid) -> Model {
    Posts::find_by_id(id)
        .one(conn)
        .await
        .expect("read the post")
        .expect("the post exists")
}

async fn status(conn: &DatabaseConnection, id: Uuid) -> PostStatus {
    stored(conn, id).await.status
}

fn publisher(org_id: Uuid, user: Uuid) -> Arc<Ability> {
    let claims = Claims {
        sub: Subject::User(user),
        client_id: "publish-web".into(),
        org_id,
        roles: vec![Role::Admin],
        scopes: Vec::new(),
    };
    let mut rules = AbilityBuilder::new();
    AuthzAbility.define(&claims, &mut rules);
    Arc::new(rules.build().expect("the rules build"))
}

async fn publish_in_an_attempt(
    unit_of_work: &Arc<dyn UnitOfWork>,
    svc: &PostsService,
    conn: &DatabaseConnection,
    id: Uuid,
    actor: Arc<Ability>,
    attempt_succeeds: bool,
) -> Settlement {
    let model = stored(conn, id).await;
    let spec = UnitSpec::new(
        nest_rs::queue::unit::JOB,
        ExecutorScope::Job,
        TransactionPolicy::PerUnit,
    );
    let ran = run_unit(
        Some(unit_of_work),
        spec,
        async move {
            with_ability(actor, svc.publish(model))
                .await
                .expect("the post publishes inside the attempt");
            attempt_succeeds.ok_or(None)
        },
        Result::is_ok,
        |why| Err(Some(why)),
    )
    .await;
    match ran {
        Err(Some(why)) => Settlement::Unhonoured(why),
        Ok(()) | Err(None) => Settlement::Settled,
    }
}

async fn publish_outside_a_transaction(
    unit_of_work: &Arc<dyn UnitOfWork>,
    svc: &PostsService,
    model: Model,
    actor: Arc<Ability>,
) -> Result<Post, PostError> {
    let spec = UnitSpec::new(
        nest_rs::queue::unit::JOB,
        ExecutorScope::Job,
        TransactionPolicy::Pool,
    );
    run_unit(
        Some(unit_of_work),
        spec,
        with_ability(actor, svc.publish(model)),
        Result::is_ok,
        |why| panic!("the pool honours the unit: {why}"),
    )
    .await
}

async fn publishing(
    builder: TestAppBuilder,
) -> (
    HeadlessApp,
    Arc<DatabaseConnection>,
    Arc<PostsService>,
    Arc<dyn UnitOfWork>,
) {
    let app = builder
        .module::<PublishingHarness>()
        .ephemeral_database::<migrations::Migrator>()
        .mail_capture()
        .build_headless()
        .await
        .expect("the publishing app boots against a throwaway database");
    app.init().await.expect("the init hooks run");
    let conn = connection(app.container());
    let svc = app
        .container()
        .get::<PostsService>()
        .expect("PostsService is provided");
    let unit_of_work = app
        .container()
        .get_dyn::<dyn UnitOfWork>()
        .expect("SeaOrmDatabaseModule binds the unit of work");
    (app, conn, svc, unit_of_work)
}

async fn notifications(conn: &DatabaseConnection) -> Vec<String> {
    Notifications::find()
        .all(conn)
        .await
        .expect("read the notifications")
        .into_iter()
        .map(|notification| notification.message)
        .collect()
}

async fn queues_pushed_to(conn: &DatabaseConnection) -> Vec<String> {
    conn.query_all_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT queue FROM nestrs_outbox ORDER BY seq",
    ))
    .await
    .expect("read the outbox")
    .iter()
    .map(|row| row.try_get("", "queue").expect("a queue's name"))
    .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_publish_whose_transaction_rolls_back_notifies_and_mails_nobody() {
    let app = HeadlessApp::builder()
        .module::<PublishingHarness>()
        .ephemeral_database::<migrations::Migrator>()
        .provide(RedisDatabase::PostsRollback.config())
        .build_headless()
        .await
        .expect("the publishing app boots against a throwaway database and Redis");
    let conn = connection(app.container());
    let email = format!("ada.{}@acme.test", Uuid::now_v7().simple());
    let (org_id, author_id) = author(&conn, &email).await;
    let rolled_back = draft(&conn, org_id, author_id, "Rolled back").await;
    let committed = draft(&conn, org_id, author_id, "Committed").await;
    let relaying = app
        .spawn_transport(OutboxRelay::new())
        .await
        .expect("the relay arms the outbox over the throwaway database");
    app.init().await.expect("the init hooks run");
    let svc = app
        .container()
        .get::<PostsService>()
        .expect("PostsService is provided");
    let unit_of_work = app
        .container()
        .get_dyn::<dyn UnitOfWork>()
        .expect("SeaOrmDatabaseModule binds the unit of work");

    assert_eq!(
        publish_in_an_attempt(
            &unit_of_work,
            &svc,
            &conn,
            rolled_back,
            publisher(org_id, author_id),
            false,
        )
        .await,
        Settlement::Settled,
    );
    assert_eq!(
        publish_in_an_attempt(
            &unit_of_work,
            &svc,
            &conn,
            committed,
            publisher(org_id, author_id),
            true,
        )
        .await,
        Settlement::Settled,
    );
    assert_eq!(status(&conn, rolled_back).await, PostStatus::Draft);
    assert_eq!(status(&conn, committed).await, PostStatus::Published);

    let worker = HeadlessApp::builder()
        .module::<NotifyingWorkerHarness>()
        .provide_arc(conn.clone())
        .provide(RedisDatabase::PostsRollback.config())
        .mail_capture()
        .build_headless()
        .await
        .expect("the notifications worker boots against the same database and Redis");
    let draining = worker
        .spawn_transport(QueueWorker::new())
        .await
        .expect("the QueueWorker drains the notifications queue");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut seen = notifications(&conn).await;
    while !seen.iter().any(|message| message.contains("Committed"))
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(100)).await;
        seen = notifications(&conn).await;
    }
    assert!(
        seen.iter().any(|message| message.contains("Committed")),
        "the committed publish's notification arrives within 20s: {seen:?}",
    );
    wait_until(Duration::from_secs(20), || {
        worker
            .mail()
            .sent::<PostPublishedMail>()
            .iter()
            .any(|mail| mail.to()[0].address() == email)
    })
    .await;
    draining
        .shutdown()
        .await
        .expect("the worker's QueueWorker stops cleanly");
    relaying
        .shutdown()
        .await
        .expect("the publishing app's relay stops cleanly");

    assert_eq!(
        notifications(&conn).await,
        ["Post \"Committed\" was published"],
        "the queue is drained in order, one job at a time, so the committed publish's \
         notification lands after any job the rolled-back one could have left",
    );
    let mail = worker.mail().assert_sent::<PostPublishedMail>(&email);
    assert!(
        mail.text().contains("Committed is now online"),
        "the mail names the committed post: {}",
        mail.text(),
    );
}

#[tokio::test]
async fn an_author_reads_their_saved_language_whoever_publishes_their_post() {
    let (app, conn, svc, unit_of_work) = publishing(HeadlessApp::builder()).await;
    let org_id = seed_org(&conn, "Acme").await;
    let admin = seed_user(&conn, org_id, "Eve", "eve@acme.test", UserRole::Admin).await;

    for (saved, speaking, subject) in [
        (Some("fr-FR"), "en", "Votre article est publié"),
        (None, "fr", "Your post is published"),
        (Some("de"), "fr", "Your post is published"),
    ] {
        let email = format!("ada.{}@acme.test", Uuid::now_v7().simple());
        let author_id = seed_user(&conn, org_id, "Ada", &email, UserRole::User).await;
        UserActive {
            id: Set(author_id),
            locale: Set(saved.map(str::to_owned)),
            ..Default::default()
        }
        .update(&*conn)
        .await
        .expect("the author's language is saved");
        let post = draft(&conn, org_id, author_id, "Engines").await;
        let publish = publish_in_an_attempt(
            &unit_of_work,
            &svc,
            &conn,
            post,
            publisher(org_id, admin),
            true,
        );
        let sender = SavedLocale(Some(locale(speaking)));
        let settled = with_ambient(Arc::new(sender), publish).await;
        assert_eq!(settled, Settlement::Settled);

        let mail = app.mail().assert_pushed::<PostPublishedMail>(&email);
        assert_eq!(mail.subject(), subject, "{saved:?}");
    }
}

#[tokio::test]
async fn an_author_whose_address_no_mail_takes_is_published_and_only_the_org_is_notified() {
    let (app, conn, svc, unit_of_work) = publishing(HeadlessApp::builder()).await;
    let org_id = seed_org(&conn, "Acme").await;

    for email in ["ada..lovelace@acme.test", "ada@127.0.0.1"] {
        let author_id = seed_user(&conn, org_id, "Ada", email, UserRole::User).await;
        let post = draft(&conn, org_id, author_id, "Engines").await;
        let logs = LogCapture::install();
        assert_eq!(
            publish_in_an_attempt(
                &unit_of_work,
                &svc,
                &conn,
                post,
                publisher(org_id, author_id),
                true,
            )
            .await,
            Settlement::Settled,
            "{email}",
        );
        assert_eq!(status(&conn, post).await, PostStatus::Published, "{email}");

        let line = logs.expect_one(
            features::posts::TARGET,
            "post published with no mail: its mail could not be written",
        );
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("id"), Some(post.to_string()));
        assert_eq!(line.field("user_id"), Some(author_id.to_string()));
        assert!(
            line.field("error")
                .is_some_and(|error| error.starts_with("the mail's address ")),
            "{line:?}",
        );
        assert!(!line.quotes(email), "{line:?}");
    }
    app.mail().assert_nothing_pushed();
    assert_eq!(
        queues_pushed_to(&conn).await,
        [NotificationsQueue::NAME; 2],
        "each publish pushes its notification and nothing else",
    );
}

#[tokio::test]
async fn an_author_nobody_can_read_is_published_and_only_the_org_is_notified() {
    let (app, conn, svc, unit_of_work) = publishing(HeadlessApp::builder()).await;
    let org_id = seed_org(&conn, "Acme").await;
    let elsewhere = seed_org(&conn, "Globex").await;
    let admin = seed_user(&conn, org_id, "Eve", "eve@acme.test", UserRole::Admin).await;
    let gone = seed_user(&conn, org_id, "Ada", "ada@acme.test", UserRole::User).await;
    UserActive {
        id: Set(gone),
        deleted_at: Set(Some(Utc::now().fixed_offset())),
        ..Default::default()
    }
    .update(&*conn)
    .await
    .expect("the author is deleted");
    let foreign = seed_user(&conn, elsewhere, "Bob", "bob@globex.test", UserRole::User).await;

    for (author_id, why) in [(gone, "deleted"), (foreign, "in another org")] {
        let post = draft(&conn, org_id, author_id, "Engines").await;
        let logs = LogCapture::install();
        assert_eq!(
            publish_in_an_attempt(
                &unit_of_work,
                &svc,
                &conn,
                post,
                publisher(org_id, admin),
                true,
            )
            .await,
            Settlement::Settled,
            "{why}",
        );
        assert_eq!(status(&conn, post).await, PostStatus::Published, "{why}");

        let line = logs.expect_one(
            features::posts::TARGET,
            "post published with no mail: its author cannot be read",
        );
        assert_eq!(line.level, "debug");
        assert_eq!(line.field("id"), Some(post.to_string()));
    }
    app.mail().assert_nothing_pushed();
    assert_eq!(
        queues_pushed_to(&conn).await,
        [NotificationsQueue::NAME; 2],
        "each publish pushes its notification and nothing else",
    );
}

#[tokio::test]
async fn a_push_the_queue_refuses_fails_the_publish() {
    let encrypter = Encrypter::new(&EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..Default::default()
    });
    for refused in [NotificationsQueue::NAME, MailQueue::NAME] {
        let jobs = Jobs::new(Arc::new(RefusingProducer { refused }), encrypter.clone());
        let (_app, conn, svc, unit_of_work) =
            publishing(HeadlessApp::builder().provide(jobs)).await;
        let (org_id, author_id) = author(&conn, "ada@acme.test").await;
        let post = draft(&conn, org_id, author_id, "Engines").await;

        let published = publish_outside_a_transaction(
            &unit_of_work,
            &svc,
            stored(&conn, post).await,
            publisher(org_id, author_id),
        )
        .await;
        let Err(PostError::Queue(QueueError::Backend(source))) = published else {
            panic!("{refused}: {published:?}");
        };
        assert_eq!(source.to_string(), refused);
    }
}
