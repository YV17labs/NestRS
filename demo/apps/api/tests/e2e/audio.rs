use std::time::Duration;

use features::audio::AudioQueueModule;
use nest_rs::core::module;
use nest_rs::http::{StatusCode, header};
use nest_rs::queue::{OutboxRelay, QueueWorker};
use nest_rs::redis::RedisQueueModule;
use nest_rs::seaorm::SeaOrmDatabaseModule;
use nest_rs::storage::{Put, Storage};
use nest_rs::testing::{HeadlessApp, LogCapture};
use nest_rs::testing::{TestForm, TestFormField};
use serde_json::{Value, json};

use crate::*;

fn quoted_in_a_log(logs: &LogCapture, text: &str) -> bool {
    logs.events().iter().any(|event| event.quotes(text))
}

async fn stored(app: &TestApp, bytes: &'static [u8]) -> Uuid {
    let file = Uuid::now_v7();
    app.container()
        .get::<Storage>()
        .expect("the app opens the audio feature's store")
        .put_bytes(&file.to_string(), bytes, &Put::new("audio/mpeg"))
        .await
        .expect("the object is stored");
    file
}

const SONG: &[u8] = b"ID3\x04a song";

#[tokio::test]
async fn a_transcode_of_a_page_sent_as_audio_or_of_nothing_is_refused_and_queues_nothing() {
    let app = boot().await;
    let bearer = sign(&app, ORG_ID, Role::Admin);
    let logs = LogCapture::install();
    let page = stored(&app, b"<script>alert(1)</script>").await;

    for (file, status, detail) in [
        (page, StatusCode::UNSUPPORTED_MEDIA_TYPE, "audio/mpeg"),
        (
            Uuid::now_v7(),
            StatusCode::NOT_FOUND,
            "nothing was uploaded",
        ),
    ] {
        let refused = app
            .http()
            .post("/audio/transcode")
            .header(header::AUTHORIZATION, &bearer)
            .body_json(&json!({ "file": file }))
            .send()
            .await;
        refused.assert_status(status);
        let body = refused.0.into_body().into_string().await.expect("a body");
        assert!(body.contains(detail), "{body}");
    }
    logs.expect_none(features::audio::TARGET, "enqueued transcode job");
    delete_transcode(app.container(), page).await;
}

#[tokio::test]
async fn audio_transcode_endpoint_enqueues_a_job_for_the_worker() {
    let app = boot().await;
    let uploaded = stored(&app, SONG).await;
    let file = uploaded.to_string();

    app.http()
        .post("/audio/transcode")
        .body_json(&json!({ "file": file }))
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    let bearer = sign(&app, ORG_ID, Role::Admin);
    let logs = LogCapture::install();
    let resp = app
        .http()
        .post("/audio/transcode")
        .header(header::AUTHORIZATION, &bearer)
        .body_json(&json!({ "file": file }))
        .send()
        .await;
    resp.assert_status(StatusCode::ACCEPTED);
    let body = resp.0.into_body().into_string().await.expect("body");
    assert!(
        body.is_empty() && !quoted_in_a_log(&logs, &file),
        "a key the client sends back reaches no reply or log line: {body:?} {:#?}",
        logs.events(),
    );

    app.http()
        .post("/audio/transcode")
        .header(header::AUTHORIZATION, &bearer)
        .body_json(&json!({ "file": "track-1.mp3" }))
        .send()
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    delete_transcode(app.container(), uploaded).await;
}

#[tokio::test]
async fn a_download_whose_file_is_no_uuid_names_the_parameter_and_never_the_value() {
    let app = boot().await;
    let bearer = sign(&app, ORG_ID, Role::Admin);
    let resp = app
        .http()
        .get("/audio/download?file=not-a-uuid")
        .header(header::AUTHORIZATION, &bearer)
        .send()
        .await;
    resp.assert_status(StatusCode::BAD_REQUEST);
    let detail = resp
        .json()
        .await
        .value()
        .object()
        .get("detail")
        .string()
        .to_owned();
    assert!(
        detail.starts_with("query parameter `file`: ") && !detail.contains("not-a-uuid"),
        "{detail}"
    );
}

#[tokio::test]
async fn audio_transcode_rate_limit_answers_429_with_retry_after() {
    let app = boot().await;
    let bearer = sign(&app, ORG_ID, Role::Admin);

    let file = stored(&app, SONG).await;
    for _ in 0..20 {
        app.http()
            .post("/audio/transcode")
            .header(header::AUTHORIZATION, &bearer)
            .body_json(&json!({ "file": file }))
            .send()
            .await
            .assert_status(StatusCode::ACCEPTED);
    }
    let denied = app
        .http()
        .post("/audio/transcode")
        .header(header::AUTHORIZATION, &bearer)
        .body_json(&json!({ "file": file }))
        .send()
        .await;
    denied.assert_status(StatusCode::TOO_MANY_REQUESTS);
    denied.assert_header_exist("retry-after");
    delete_transcode(app.container(), file).await;
}

#[tokio::test]
async fn an_anonymous_caller_stays_refused_and_spends_no_one_s_rate_limit() {
    let app = boot().await;
    let file = stored(&app, SONG).await;

    for _ in 0..=20 {
        app.http()
            .post("/audio/transcode")
            .body_json(&json!({ "file": file }))
            .send()
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }

    let bearer = sign(&app, ORG_ID, Role::Admin);
    app.http()
        .post("/audio/transcode")
        .header(header::AUTHORIZATION, &bearer)
        .body_json(&json!({ "file": file }))
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED);
    delete_transcode(app.container(), file).await;
}

#[module(
    imports = [
        SeaOrmDatabaseModule,
        RedisQueueModule,
        AudioQueueModule,
    ],
)]
struct AudioWorkerHarness;

async fn transcoded(app: &TestApp, bearer: &str, key: &str, route: &str) -> TestResponse {
    app.http()
        .post("/audio/transcode")
        .header(header::AUTHORIZATION, bearer)
        .body_json(&json!({ "file": key }))
        .send()
        .await
        .assert_status(StatusCode::ACCEPTED);
    let served = async {
        loop {
            let answer = app
                .http()
                .get(format!("/audio/{route}?file={key}"))
                .header(header::AUTHORIZATION, bearer)
                .send()
                .await;
            if answer.0.status() == StatusCode::OK {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(HANGS, served)
        .await
        .expect("the worker produced the derived object and the api served it")
}

#[tokio::test]
async fn audio_upload_transcode_and_result_round_trips_through_real_storage() {
    let app = boot_on(RedisDatabase::AudioUpload).await;
    let http = reqwest::Client::new();

    let worker = HeadlessApp::builder()
        .module::<AudioWorkerHarness>()
        .provide_arc(connection(app.container()))
        .provide(RedisDatabase::AudioUpload.config())
        .build_headless()
        .await
        .expect("the audio worker boots against the throwaway database, Redis and storage");
    let relaying = worker
        .spawn_transport(OutboxRelay::new())
        .await
        .expect("the worker's relay files what the api committed");
    let worker_queue = worker
        .spawn_transport(QueueWorker::new())
        .await
        .expect("the worker's QueueWorker drains the audio queue");

    let bearer = sign(&app, ORG_ID, Role::Admin);

    let ticket = app
        .http()
        .post("/audio/uploads")
        .header(header::AUTHORIZATION, &bearer)
        .send()
        .await;
    ticket.assert_status_is_ok();
    let ticket: Value = ticket.json().await.value().deserialize();
    let key = ticket["key"].as_str().expect("the minted key").to_owned();
    let put_url = ticket["url"].as_str().expect("the signed URL").to_owned();
    assert!(Uuid::parse_str(&key).is_ok(), "the key is minted: {key}");
    assert_eq!(ticket["method"], "PUT");
    assert_eq!(ticket["headers"], json!({ "content-type": "audio/mpeg" }));

    let html = http
        .put(&put_url)
        .header("content-type", "text/html")
        .body(b"<script>alert(1)</script>".to_vec())
        .send()
        .await
        .expect("PUT to the presigned upload URL");
    assert_eq!(
        html.status(),
        reqwest::StatusCode::FORBIDDEN,
        "the URL binds the audio type"
    );

    let payload = b"ID3\x04nestrs audio A4 e2e \xf0\x9f\x8e\xb5 payload".to_vec();
    let put = ticket["headers"]
        .as_object()
        .expect("the headers to send")
        .iter()
        .fold(http.put(&put_url), |put, (name, value)| {
            put.header(name, value.as_str().expect("a header value"))
        })
        .body(payload.clone())
        .send()
        .await
        .expect("PUT to the presigned upload URL");
    assert!(
        put.status().is_success(),
        "presigned PUT failed: {} — {}",
        put.status(),
        put.text().await.unwrap_or_default(),
    );

    let result = transcoded(&app, &bearer, &key, "results").await;
    let result_url = result
        .json()
        .await
        .value()
        .object()
        .get("url")
        .string()
        .to_owned();

    let got = http
        .get(&result_url)
        .send()
        .await
        .expect("GET the presigned result URL");
    assert!(
        got.status().is_success(),
        "presigned GET failed: {}",
        got.status(),
    );
    let got_bytes = got.bytes().await.expect("result body").to_vec();
    assert_eq!(
        got_bytes, payload,
        "the derived object's bytes match the uploaded payload",
    );

    worker_queue
        .shutdown()
        .await
        .expect("the worker's QueueWorker stops cleanly");
    relaying
        .shutdown()
        .await
        .expect("the worker's relay stops cleanly");
    delete_transcode(
        app.container(),
        Uuid::parse_str(&key).expect("the minted key"),
    )
    .await;
}

#[tokio::test]
async fn a_page_uploaded_as_audio_is_415_and_nothing_is_stored() {
    let app = boot().await;
    let bearer = sign(&app, ORG_ID, Role::Admin);
    let logs = LogCapture::install();

    let page = TestFormField::bytes("<script>alert(1)</script>")
        .name("file")
        .filename("song.mp3")
        .content_type("audio/mpeg");
    let refused = app
        .http()
        .post("/audio/uploads/direct")
        .header(header::AUTHORIZATION, &bearer)
        .multipart(TestForm::new().field(page))
        .send()
        .await;

    refused.assert_status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    logs.expect_none(features::audio::TARGET, "stored direct multipart upload");
}

#[tokio::test]
async fn an_upload_cut_before_its_end_is_the_clients_400_and_no_failure_of_ours() {
    let app = boot().await;
    let bearer = sign(&app, ORG_ID, Role::Admin);
    let logs = LogCapture::install();

    let cut = app
        .http()
        .post("/audio/uploads/direct")
        .header(header::AUTHORIZATION, &bearer)
        .content_type("multipart/form-data; boundary=x")
        .body("--x\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a\"\r\n\r\nabc")
        .send()
        .await;

    cut.assert_status(StatusCode::BAD_REQUEST);
    logs.expect_none(nest_rs::http::target::HTTP, "request failed");
}

#[tokio::test]
async fn audio_multipart_upload_and_streamed_download_round_trip() {
    let app = boot_on(RedisDatabase::AudioMultipart).await;

    let worker = HeadlessApp::builder()
        .module::<AudioWorkerHarness>()
        .provide_arc(connection(app.container()))
        .provide(RedisDatabase::AudioMultipart.config())
        .build_headless()
        .await
        .expect("the audio worker boots against the throwaway database, Redis and storage");
    let relaying = worker
        .spawn_transport(OutboxRelay::new())
        .await
        .expect("the worker's relay files what the api committed");
    let worker_queue = worker
        .spawn_transport(QueueWorker::new())
        .await
        .expect("the worker's QueueWorker drains the audio queue");

    let bearer = sign(&app, ORG_ID, Role::Admin);
    let filename = "../../escape.mp3";
    let payload = b"ID3\x04nestrs multipart + streaming payload \xf0\x9f\x8e\xa7".to_vec();

    let form = TestForm::new().field(
        TestFormField::bytes(payload.clone())
            .name("file")
            .filename(filename),
    );
    let up = app
        .http()
        .post("/audio/uploads/direct")
        .header(header::AUTHORIZATION, &bearer)
        .multipart(form)
        .send()
        .await;
    up.assert_status_is_ok();
    let key = up
        .json()
        .await
        .value()
        .object()
        .get("key")
        .string()
        .to_owned();
    assert!(
        Uuid::parse_str(&key).is_ok(),
        "the key is minted, never the part's filename: {key}"
    );

    let downloaded = transcoded(&app, &bearer, &key, "download").await;
    let downloaded = downloaded.0.into_body().into_bytes().await;
    let downloaded = downloaded.expect("stream body").to_vec();
    assert_eq!(
        downloaded, payload,
        "the streamed bytes match the multipart upload",
    );

    let events = app
        .http()
        .get(format!("/audio/events?file={key}"))
        .header(header::AUTHORIZATION, &bearer)
        .send()
        .await;
    events.assert_status_is_ok();
    events.assert_content_type("text/event-stream");
    let body = events.0.into_body().into_bytes().await.expect("sse body");
    let body = String::from_utf8(body.to_vec()).expect("sse is utf-8");
    assert!(
        body.contains("event: transcode") && body.contains("\"state\":\"ready\""),
        "the SSE feed emits a ready transcode event: {body:?}",
    );
    assert!(
        body.contains("id: 0"),
        "each event carries its poll attempt as the SSE id — what a browser \
         echoes back as Last-Event-ID: {body:?}",
    );

    let resumed = app
        .http()
        .get(format!("/audio/events?file={key}"))
        .header(header::AUTHORIZATION, &bearer)
        .header("Last-Event-ID", "9")
        .send()
        .await;
    resumed.assert_status_is_ok();
    let resumed = resumed.0.into_body().into_bytes().await.expect("sse body");
    let resumed = String::from_utf8(resumed.to_vec()).expect("sse is utf-8");
    assert!(
        resumed.contains("\"state\":\"ready\""),
        "a resumed stream still delivers the terminal state, whatever the \
         reconnecting client last saw: {resumed:?}",
    );

    let never = Uuid::now_v7().to_string();
    let logs = LogCapture::install();
    let skipped = app
        .http()
        .get(format!("/audio/events?file={never}"))
        .header(header::AUTHORIZATION, &bearer)
        .header("Last-Event-ID", "5")
        .send()
        .await;
    skipped.assert_status_is_ok();
    let skipped = skipped.0.into_body().into_bytes().await.expect("sse body");
    let skipped = String::from_utf8(skipped.to_vec()).expect("sse is utf-8");
    assert!(
        !skipped.contains("id: 0") && skipped.contains("id: 6"),
        "the progress ticks the client already has are not replayed: {skipped:?}",
    );
    assert!(
        !skipped.contains(&never) && !quoted_in_a_log(&logs, &never),
        "a poll for an unknown key replies and logs none of it: {skipped:?} {:#?}",
        logs.events(),
    );
    drop(logs);

    let malformed = app
        .http()
        .get(format!("/audio/events?file={key}"))
        .header(header::AUTHORIZATION, &bearer)
        .header("Last-Event-ID", "soon")
        .send()
        .await;
    malformed.assert_status(StatusCode::BAD_REQUEST);
    let malformed = malformed.0.into_body().into_bytes().await.expect("body");
    let malformed = String::from_utf8(malformed.to_vec()).expect("utf-8");
    assert!(
        malformed.contains("Last-Event-ID") && !malformed.contains("soon"),
        "a header rejection names the header and never echoes its value: {malformed:?}",
    );

    worker_queue
        .shutdown()
        .await
        .expect("the worker's QueueWorker stops cleanly");
    relaying
        .shutdown()
        .await
        .expect("the worker's relay stops cleanly");
    delete_transcode(
        app.container(),
        Uuid::parse_str(&key).expect("the minted key"),
    )
    .await;
}
