use std::time::Duration;

use features::notifications::{Entity as Notifications, NotificationsQueueModule};
use features::posts::PostPublishedMail;
use nest_rs::core::module;
use nest_rs::http::{StatusCode, header};
use nest_rs::mail::MailQueueModule;
use nest_rs::queue::{OutboxRelay, QueueWorker};
use nest_rs::redis::RedisQueueModule;
use nest_rs::seaorm::SeaOrmDatabaseModule;
use nest_rs::testing::{HeadlessApp, wait_for, wait_until};
use sea_orm::{ActiveModelTrait, EntityTrait, PaginatorTrait, Set};
use serde_json::json;
use uuid::Uuid;

use crate::*;

#[tokio::test]
async fn posts_graphql_scopes_reads_and_publish_transitions() {
    let app = boot().await;
    let bootstrap = sign(&app, ORG_ID, Role::Admin);
    let org_a = create_org(&app, &bootstrap, "PostAcme").await;
    let org_b = create_org(&app, &bootstrap, "PostGlobex").await;

    let admin_a = sign(&app, org_a, Role::Admin);
    let author_id =
        Uuid::parse_str(&create_user(&app, &admin_a, "Author", "author@postacme.test").await)
            .expect("valid user uuid");
    let author_a = sign_as(&app, org_a, Role::Admin, author_id);
    let admin_b = sign(&app, org_b, Role::Admin);

    let post_a = create_post(&app, &author_a, "Launch", "Big news").await;

    let list = json!({ "query": "{ posts { id status } }" });

    let b = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &admin_b)
        .body_json(&list)
        .send()
        .await;
    b.assert_status_is_ok();
    let b_body = b.json().await;
    assert!(
        b_body.value().object().get_opt("errors").is_none(),
        "org B list must not error",
    );
    assert!(
        b_body
            .value()
            .object()
            .get("data")
            .object()
            .get("posts")
            .array()
            .iter()
            .next()
            .is_none(),
        "org B sees no posts of org A",
    );

    let a = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &author_a)
        .body_json(&list)
        .send()
        .await;
    a.assert_status_is_ok();
    let a_body = a.json().await;
    let a_status = a_body
        .value()
        .object()
        .get("data")
        .object()
        .get("posts")
        .array()
        .iter()
        .find(|p| p.object().get("id").string() == post_a.as_str())
        .expect("org A sees its own post")
        .object()
        .get("status")
        .string()
        .to_owned();
    assert_eq!(a_status, "DRAFT", "a freshly created post is a draft");

    let publish = |id: &str| json!({ "query": format!("mutation {{ publishPost(id: \"{id}\") {{ id status }} }}") });

    let denied = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &admin_b)
        .body_json(&publish(&post_a))
        .send()
        .await;
    denied.assert_status_is_ok();
    assert!(
        denied
            .json()
            .await
            .value()
            .object()
            .get_opt("errors")
            .is_some(),
        "org B is forbidden publishing org A's post",
    );

    let published = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &author_a)
        .body_json(&publish(&post_a))
        .send()
        .await;
    published.assert_status_is_ok();
    let pub_body = published.json().await;
    assert!(
        pub_body.value().object().get_opt("errors").is_none(),
        "publish must not error",
    );
    assert_eq!(
        pub_body
            .value()
            .object()
            .get("data")
            .object()
            .get("publishPost")
            .object()
            .get("status")
            .string(),
        "PUBLISHED",
    );

    let republished = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &author_a)
        .body_json(&publish(&post_a))
        .send()
        .await;
    republished.assert_status_is_ok();
    let republished = republished.json().await;
    let extensions = republished
        .value()
        .object()
        .get("errors")
        .array()
        .get(0)
        .object()
        .get("extensions")
        .object();
    assert_eq!(extensions.get("code").string(), "CONFLICT");
    assert_eq!(
        extensions.get("type").string(),
        "https://publish.example/problems/post-already-published",
    );
    assert_eq!(extensions.get("title").string(), "Post already published");

    let by_id = json!({ "query": format!("{{ post(id: \"{post_a}\") {{ status }} }}") });
    let again = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &author_a)
        .body_json(&by_id)
        .send()
        .await;
    again.assert_status_is_ok();
    assert_eq!(
        again
            .json()
            .await
            .value()
            .object()
            .get("data")
            .object()
            .get("post")
            .object()
            .get("status")
            .string(),
        "PUBLISHED",
    );
}

#[module(
    imports = [
        SeaOrmDatabaseModule,
        RedisQueueModule,
        NotificationsQueueModule,
        MailQueueModule,
    ],
)]
struct NotificationsWorkerHarness;

#[tokio::test]
async fn a_publish_notifies_its_org_and_mails_its_author_once_after_its_commit_and_never_after_its_rollback()
 {
    let app = boot_with(
        TestApp::builder()
            .provide(RedisDatabase::PostsNotify.config())
            .mail_capture(),
    )
    .await;

    let worker = HeadlessApp::builder()
        .module::<NotificationsWorkerHarness>()
        .provide_arc(connection(app.container()))
        .provide(RedisDatabase::PostsNotify.config())
        .mail_capture()
        .build_headless()
        .await
        .expect("the notifications worker boots against the ephemeral DB and Redis");
    let relaying = worker
        .spawn_transport(OutboxRelay::new())
        .await
        .expect("the worker's relay files what the api committed");
    let worker_queue = worker
        .spawn_transport(QueueWorker::new())
        .await
        .expect("the worker's QueueWorker drains the notifications queue");

    let bootstrap = sign(&app, ORG_ID, Role::Admin);
    let org_a = create_org(&app, &bootstrap, "NotifyAcme").await;
    let org_b = create_org(&app, &bootstrap, "NotifyGlobex").await;
    let admin_a = sign(&app, org_a, Role::Admin);
    let admin_b = sign(&app, org_b, Role::Admin);
    let email = format!("author.{}@notify.test", Uuid::now_v7().simple());
    let author_id = Uuid::parse_str(&create_user(&app, &admin_a, "Author", &email).await)
        .expect("valid user uuid");
    let author_a = sign_as(&app, org_a, Role::Admin, author_id);
    let conn = connection(app.container());
    features::users::ActiveModel {
        id: Set(author_id),
        locale: Set(Some("fr".to_owned())),
        ..Default::default()
    }
    .update(conn.as_ref())
    .await
    .expect("the author's language is saved");

    let launched = create_post(&app, &author_a, "Launch", "Big news").await;
    let refused = create_post(&app, &author_a, "Refused", "Never").await;
    features::posts::publication::ActiveModel {
        id: Set(Uuid::now_v7()),
        post_id: Set(Uuid::parse_str(&refused).expect("valid post uuid")),
        actor_id: Set(author_id),
        published_at: Set(nest_rs::seaorm::now()),
    }
    .insert(conn.as_ref())
    .await
    .expect("seed the publication row the refused publish conflicts with");

    let publish = |id: &str| {
        app.http()
            .post(format!("/posts/{id}/publish"))
            .header(header::AUTHORIZATION, &author_a)
            .header(header::ACCEPT_LANGUAGE, "fr-FR, en;q=0.5")
            .send()
    };
    publish(&refused).await.assert_status(StatusCode::CONFLICT);
    publish(&launched).await.assert_status_is_ok();
    let republished = publish(&launched).await;
    republished.assert_status(StatusCode::CONFLICT);
    republished.assert_header(header::CONTENT_LANGUAGE, "fr");
    let republished = republished.json().await;
    assert_eq!(
        republished.value().object().get("detail").string(),
        format!("L’article {launched} est déjà publié."),
    );

    let pushed = app.mail().assert_pushed::<PostPublishedMail>(&email);
    assert_eq!(
        pushed.text(),
        "Votre article est publié\n\nBonjour Author,\n\nLaunch est en ligne. Une copie accompagne \
         ce message.",
        "the refused publish's mail rolled back with its transaction, and the republish was \
         refused before pushing",
    );
    let copy = &pushed.attachments()[0];
    assert_eq!(copy.name(), "post.md");
    assert_eq!(copy.content(), Some(b"Big news".as_slice()));
    wait_until(Duration::from_secs(20), || {
        worker
            .mail()
            .sent::<PostPublishedMail>()
            .iter()
            .any(|mail| mail.to()[0].address() == email)
    })
    .await;
    let _ = worker.mail().assert_sent::<PostPublishedMail>(&email);

    wait_for(Duration::from_secs(20), || async {
        Notifications::find()
            .count(conn.as_ref())
            .await
            .expect("count the notifications")
            >= 1
    })
    .await;
    let notified = |bearer: String| {
        let app = &app;
        async move {
            let listed = app
                .http()
                .get("/notifications")
                .header(header::AUTHORIZATION, &bearer)
                .send()
                .await;
            listed.assert_status_is_ok();
            listed
                .json()
                .await
                .value()
                .array()
                .iter()
                .map(|n| n.object().get("message").string().to_owned())
                .collect::<Vec<String>>()
        }
    };
    assert_eq!(
        notified(admin_a).await,
        ["Post \"Launch\" was published"],
        "one notification: the refused publish's push rolled back with its transaction, and \
         the republish was refused before pushing",
    );
    assert_eq!(
        notified(admin_b).await,
        Vec::<String>::new(),
        "org B must not see org A's notification",
    );

    worker_queue
        .shutdown()
        .await
        .expect("the worker's QueueWorker stops cleanly");
    relaying
        .shutdown()
        .await
        .expect("the worker's relay stops cleanly");
}

#[tokio::test]
async fn a_post_author_denial_files_one_line_on_every_edge() {
    let app = boot().await;
    let client = sign(&app, ORG_ID, Role::Admin);

    let post = Uuid::now_v7();

    let logs = nest_rs::testing::LogCapture::install();
    let refused = app
        .http()
        .post(format!("/posts/{post}/publish"))
        .header(header::AUTHORIZATION, &client)
        .send()
        .await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let mutation = json!({
        "query": format!("mutation {{ publishPost(id: \"{post}\") {{ id }} }}")
    });
    let answered = app
        .http()
        .post("/graphql")
        .header(header::AUTHORIZATION, &client)
        .body_json(&mutation)
        .send()
        .await;
    answered.assert_status_is_ok();
    let answered: serde_json::Value = answered.json().await.value().deserialize();
    assert_eq!(
        answered["errors"][0]["extensions"]["code"], "FORBIDDEN",
        "{answered}"
    );
    assert!(!answered.to_string().contains("Guard"), "{answered}");

    let route = logs.expect_one(features::posts::TARGET, "guard denied the request");
    let field = logs.expect_one(features::posts::TARGET, "guard denied the operation");
    for denied in [route, field] {
        assert_eq!(denied.field("reason").as_deref(), Some("not_a_user"));
    }
    for structural in ["guard denied the request", "guard denied the operation"] {
        logs.expect_none("nest_rs::layers", structural);
    }
}
