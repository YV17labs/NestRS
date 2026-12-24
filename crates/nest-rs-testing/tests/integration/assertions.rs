//! An assertion of the kit fails at the test's own line, whatever refuses it.

use std::panic::{AssertUnwindSafe, catch_unwind, set_hook, take_hook};
use std::sync::{Arc, Mutex};

use nest_rs_core::module;
use nest_rs_http::Response;
use nest_rs_http::endpoint_fn;
use nest_rs_mail::{MailConfig, MailModule, mail};
use nest_rs_queue::{
    Capabilities, Envelope, JobProducer, Jobs, PushOptions, QueueBackend, QueueError, QueueName,
    queue,
};
use nest_rs_testing::{HeadlessApp, TestClient};

/// The file `failing` panicked in, as the panic says it.
fn refused_in(failing: impl FnOnce()) -> String {
    let said = Arc::new(Mutex::new(String::new()));
    let heard = Arc::clone(&said);
    set_hook(Box::new(move |panic| {
        let at = panic.location().expect("a panic says where it is");
        at.file().clone_into(&mut heard.lock().expect("lock"));
    }));
    let outcome = catch_unwind(AssertUnwindSafe(failing));
    drop(take_hook());
    outcome.expect_err("the assertion fails");
    let said = said.lock().expect("lock");
    said.clone()
}

#[mail(subject = "Welcome", text = "Hello")]
struct WelcomeMail;

#[module(imports = [MailModule])]
struct SendingModule;

static FILING: QueueBackend = QueueBackend::new("filing", Capabilities::NONE);

/// A queue backend accepting every job.
struct Filing;

#[nest_rs_core::async_trait]
impl JobProducer for Filing {
    fn backend(&self) -> &'static QueueBackend {
        &FILING
    }

    async fn enqueue(
        &self,
        _queue: &QueueName,
        _envelopes: Vec<Envelope>,
        _options: &PushOptions,
    ) -> Result<(), QueueError> {
        Ok(())
    }
}

/// The mail queue under a marker of the test's own, so a job it files is no mail.
#[queue(name = "nestrs_mail", job = String)]
struct ImpostorQueue;

#[tokio::test]
async fn an_assertion_on_a_mail_fails_at_the_line_naming_no_address() {
    let app = HeadlessApp::builder()
        .provide(MailConfig {
            from: "no-reply@acme.test".parse().ok(),
            ..MailConfig::default()
        })
        .provide(Jobs::new(Arc::new(Filing), Default::default()))
        .mail_capture()
        .module::<SendingModule>()
        .build_headless()
        .await
        .expect("an app sending mail boots");
    let mails = app.mail();
    let refused: [&dyn Fn(); 4] = [
        &|| drop(mails.assert_sent::<WelcomeMail>("ada")),
        &|| mails.assert_not_sent::<WelcomeMail>("ada"),
        &|| drop(mails.assert_pushed::<WelcomeMail>("ada")),
        &|| mails.assert_not_pushed::<WelcomeMail>("ada"),
    ];
    for (at, failing) in refused.into_iter().enumerate() {
        assert_eq!(refused_in(failing), file!(), "assertion {at}");
    }

    let jobs = app.container().get::<Jobs>().expect("provided");
    jobs.push(ImpostorQueue, "no mail".to_owned())
        .await
        .expect("filed");
    let no_mail: [&dyn Fn(); 3] = [
        &|| drop(mails.pushed::<WelcomeMail>()),
        &|| drop(mails.assert_pushed::<WelcomeMail>("ada@acme.test")),
        &|| mails.assert_not_pushed::<WelcomeMail>("ada@acme.test"),
    ];
    for (at, failing) in no_mail.into_iter().enumerate() {
        assert_eq!(refused_in(failing), file!(), "read {at}");
    }
}

#[tokio::test]
async fn an_assertion_on_a_response_fails_at_its_own_line() {
    let client = TestClient::new(endpoint_fn(|_| async {
        Ok(Response::builder().body(r#"{"ids":[1]}"#))
    }));
    let answered = client.get("/").send().await;
    let refused: [&dyn Fn(); 7] = [
        &|| answered.assert_header("x-absent", "one"),
        &|| answered.assert_header("not a name", "one"),
        &|| answered.assert_header("x-absent", "a\nb"),
        &|| answered.assert_header_all("not a name", ["one"]),
        &|| answered.assert_header_all("x-absent", ["a\nb"]),
        &|| answered.assert_header_exist("not a name"),
        &|| answered.assert_header_is_not_exist("not a name"),
    ];
    for (at, failing) in refused.into_iter().enumerate() {
        assert_eq!(refused_in(failing), file!(), "assertion {at}");
    }

    let json = answered.json().await;
    let refused: [&dyn Fn(); 7] = [
        &|| json.value().object().get("name").assert_string("Ada"),
        &|| {
            json.value()
                .object()
                .get("ids")
                .array()
                .get(1)
                .assert_string("Ada")
        },
        &|| json.value().assert_string("Ada"),
        &|| assert_eq!(json.value().i64(), 1),
        &|| assert!(json.value().array().is_empty()),
        &|| assert!(json.value().object().get("ids").object().is_empty()),
        &|| drop(json.value().deserialize::<Vec<u8>>()),
    ];
    for (at, failing) in refused.into_iter().enumerate() {
        assert_eq!(refused_in(failing), file!(), "read {at}");
    }
}
