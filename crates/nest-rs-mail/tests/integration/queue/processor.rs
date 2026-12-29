use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_core::{Secret, async_trait, injectable, module};
use nest_rs_encryption::{Encrypter, EncryptionConfig};
use nest_rs_events::{EventsModule, listeners};
use nest_rs_mail::{
    MailConfig, MailDelivery, MailError, MailMessage, MailQueue, MailQueueModule, MailReceipt,
    MailSentEvent, MailTransport, mail,
};
use nest_rs_queue::__private::consume::AttemptOutcome;
use nest_rs_queue::__private::nest_rs_database::TransactionPolicy;
use nest_rs_queue::{
    Capabilities, Envelope, JobProducer, Jobs, PushOptions, Queue as _, QueueBackend, QueueError,
    QueueName,
};
use nest_rs_testing::{HeadlessApp, LogCapture};
use serde_json::{Value, json};

use crate::module::AcmeMailTransport;
use crate::{
    HearingModule, JOB, Newsletter, Recorder, WELCOME, attempt, delivered, heard, method,
    newsletter, over, ring, sending, stopped,
};

async fn worker(transport: Arc<dyn MailTransport>) -> HeadlessApp {
    over(transport, sending())
        .module::<MailQueueModule>()
        .build_headless()
        .await
        .expect("a worker draining the mail queue boots")
}

fn welcome() -> Value {
    let mail: MailMessage = WELCOME.to("ada@home.test").expect("a mail");
    serde_json::to_value(mail).expect("it serializes")
}

#[tokio::test]
async fn a_queue_is_drained_by_one_mail_fewer_at_once_than_its_mailer_s_pool() {
    for (max_connections, at_once) in [(5, 4), (2, 1), (1, 1), (10, 9)] {
        let config = MailConfig {
            max_connections,
            ..sending()
        };
        let app = over(Arc::new(Recorder::default()), config)
            .module::<MailQueueModule>()
            .build_headless()
            .await
            .expect("boots");
        let options = method(&app, MailQueue::NAME).expect("drained").options();
        assert_eq!(options.concurrency().get(), at_once, "{max_connections}");
        assert_eq!(options.retries(), 20);
        assert_eq!(options.timeout(), Duration::from_mins(11));
        assert_eq!(options.transaction(), TransactionPolicy::Pool);
        assert!(options.encrypted());
    }
}

#[tokio::test]
async fn a_named_mailer_s_job_leaves_by_that_mailer() {
    const LETTERS: &str = "nestrs_mail_newsletter";
    let transports = [(); 2].map(|()| Arc::new(Recorder::default()));
    let app = newsletter(
        over(transports[0].clone(), sending()),
        transports[1].clone(),
    )
    .module::<MailQueueModule<Newsletter>>()
    .build_headless()
    .await
    .expect("boots");
    assert!(method(&app, MailQueue::NAME).is_none(), "no one drains it");
    let outcome = attempt(&app, &mut delivered(LETTERS, welcome())).await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert!(transports[0].accepted().is_empty());
    assert_eq!(
        transports[1].accepted(),
        [(
            format!("<{JOB}@letters.test>"),
            "news@letters.test".to_owned()
        )]
    );

    let default = worker(Arc::new(Recorder::default())).await;
    assert!(method(&default, LETTERS).is_none(), "no one drains it");
}

#[module(imports = [MailQueueModule], providers = [AcmeMailTransport as dyn MailTransport])]
struct ListedWorkerModule;

#[tokio::test]
async fn a_queued_mail_leaves_by_the_transport_the_app_lists() {
    let sent = Arc::new(Recorder::default());
    let app = HeadlessApp::builder()
        .provide(ring())
        .provide(sending())
        .provide_arc(sent.clone())
        .module::<ListedWorkerModule>()
        .build_headless()
        .await
        .expect("a worker over a listed transport boots");
    let outcome = attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(sent.accepted().len(), 1);
}

#[tokio::test]
async fn every_attempt_at_a_mail_says_the_message_id_of_its_job() {
    let transport = Arc::new(Recorder::default());
    let app = worker(transport.clone()).await;
    for _ in 0..2 {
        let outcome = attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
        assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    }
    let expected = format!("<{JOB}@acme.test>");
    assert_eq!(
        transport.accepted(),
        [
            (expected.clone(), "no-reply@acme.test".to_owned()),
            (expected, "no-reply@acme.test".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_mail_refused_for_good_is_dead_at_its_first_attempt_and_any_other_is_tried_again() {
    let refused = worker(Recorder::answering(|| Err(MailError::permanent("550")))).await;
    let outcome = attempt(&refused, &mut delivered(MailQueue::NAME, welcome())).await;
    assert!(
        matches!(outcome, AttemptOutcome::DeadLetter(_)),
        "{outcome:?}"
    );

    let later = worker(Recorder::answering(|| Err(MailError::transient("451")))).await;
    let mut delivery = delivered(MailQueue::NAME, welcome());
    for number in 2..=21 {
        let outcome = attempt(&later, &mut delivery).await;
        assert!(
            matches!(outcome, AttemptOutcome::Retry { .. }),
            "{outcome:?}"
        );
        assert_eq!(delivery.attempt(), number);
    }
    let last = attempt(&later, &mut delivery).await;
    assert!(matches!(last, AttemptOutcome::DeadLetter(_)), "{last:?}");
}

#[tokio::test]
async fn a_mail_of_a_newer_format_waits_for_a_newer_worker() {
    let transport = Arc::new(Recorder::default());
    let app = worker(transport.clone()).await;
    for (part, held) in [
        ("html", json!("<p>Hello</p>")),
        (
            "attachments",
            json!([{ "name": "a", "type": "text/plain", "at": "s3://a" }]),
        ),
        ("headers", json!({ "Sender": "ada@acme.test" })),
    ] {
        let mut newer = welcome();
        newer["v"] = json!(2);
        newer[part] = held;
        let outcome = attempt(&app, &mut delivered(MailQueue::NAME, newer)).await;
        assert!(
            matches!(outcome, AttemptOutcome::Retry { .. }),
            "{part}: {outcome:?}"
        );
    }
    assert!(transport.accepted().is_empty());
}

/// A worker hearing its mails, over a transport answering `answer`.
async fn hearing(
    answer: impl Fn() -> Result<(), MailError> + Send + Sync + 'static,
) -> HeadlessApp {
    over(Recorder::answering(answer), sending())
        .module::<MailQueueModule>()
        .module::<HearingModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"))
}

#[tokio::test]
async fn a_queued_mail_is_heard_failed_once_given_up_and_never_before() {
    let failed = |permanent| {
        format!(
            "MailFailedEvent {{ mail: \"WelcomeMail\", message_id: MessageId(\"<{JOB}@acme.test>\"), \
             permanent: {permanent} }}"
        )
    };
    let later = || hearing(|| Err(MailError::transient("451")));
    let mut delivery = delivered(MailQueue::NAME, welcome());
    let app = later().await;
    for _ in 1..=20 {
        attempt(&app, &mut delivery).await;
    }
    assert_eq!(heard(app).await, [""; 0]);
    let app = later().await;
    let last = attempt(&app, &mut delivery).await;
    assert!(matches!(last, AttemptOutcome::DeadLetter(_)), "{last:?}");
    assert_eq!(heard(app).await, [failed(false)]);

    let app = hearing(|| Err(MailError::permanent("550"))).await;
    attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
    assert_eq!(heard(app).await, [failed(true)]);
}

#[tokio::test]
async fn a_queued_mail_accepted_is_heard_sent_under_its_job_s_message_id() {
    let app = hearing(|| Ok(())).await;
    attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
    assert_eq!(
        heard(app).await,
        [format!(
            "MailSentEvent {{ mail: \"WelcomeMail\", message_id: MessageId(\"<{JOB}@acme.test>\"), \
             backend_id: None }}"
        )]
    );
}

#[tokio::test]
async fn the_identifier_a_transport_gives_a_queued_mail_is_told_and_said() {
    let logs = LogCapture::install();
    let transport = Arc::new(Recorder {
        backend_id: Some("acme-42"),
        ..Recorder::default()
    });
    let app = over(transport, sending())
        .module::<MailQueueModule>()
        .module::<HearingModule>()
        .build_headless()
        .await
        .expect("boots");
    let outcome = attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend_id").as_deref(), Some("acme-42"));
    assert_eq!(
        heard(app).await,
        [format!(
            "MailSentEvent {{ mail: \"WelcomeMail\", message_id: MessageId(\"<{JOB}@acme.test>\"), \
             backend_id: Some(\"acme-42\") }}"
        )]
    );
}

/// Stores a mail at each one it hears was sent, as a push does: one it read back, so
/// written before the listener ran.
#[injectable]
#[derive(Default)]
struct WritingListener {
    written: Mutex<Vec<Value>>,
}

#[listeners]
impl WritingListener {
    #[on_event]
    async fn on_sent(&self, _: MailSentEvent) {
        let kept: MailMessage = serde_json::from_value(json!({
            "v": 1, "mail": "WelcomeMail", "to": [{ "address": "ada@home.test" }],
            "subject": "Hello", "text": "Hello",
        }))
        .expect("a mail");
        let stored = serde_json::to_value(kept).expect("it serializes");
        self.written.lock().expect("lock").push(stored);
    }
}

#[module(imports = [EventsModule], providers = [WritingListener])]
struct WritingModule;

#[tokio::test]
async fn a_mail_a_listener_stores_is_untold_and_tells_nothing() {
    let writing = over(Arc::new(Recorder::default()), sending())
        .module::<MailQueueModule>()
        .module::<WritingModule>()
        .build_headless()
        .await
        .expect("boots");
    attempt(&writing, &mut delivered(MailQueue::NAME, welcome())).await;
    let listener = writing.container().get::<WritingListener>();
    stopped(writing).await;
    let listener = listener.expect("provided");
    let written = listener.written.lock().expect("lock").pop().expect("heard");
    assert_eq!(written["untold"], json!(true));

    let app = hearing(|| Err(MailError::permanent("550"))).await;
    let outcome = attempt(&app, &mut delivered(MailQueue::NAME, written)).await;
    assert!(
        matches!(outcome, AttemptOutcome::DeadLetter(_)),
        "{outcome:?}"
    );
    assert_eq!(heard(app).await, [""; 0]);
}

/// How long the listener below takes.
pub(crate) struct Slowness(pub(crate) Duration);

#[injectable]
pub(crate) struct SlowListener {
    #[inject]
    slowness: Arc<Slowness>,
    pub(crate) heard: AtomicUsize,
}

#[listeners]
impl SlowListener {
    #[on_event]
    async fn on_sent(&self, _: MailSentEvent) {
        tokio::time::sleep(self.slowness.0).await;
        self.heard.fetch_add(1, Ordering::SeqCst);
    }
}

#[module(imports = [EventsModule], providers = [SlowListener])]
pub(crate) struct SlowModule;

/// A job waiting for them would be cut by the stop, and its mail sent again.
#[tokio::test(start_paused = true)]
async fn a_queued_mail_s_job_ends_before_its_listeners_and_a_shutdown_waits_for_them() {
    let cut = "a listener of a mail's end was still running as the app stopped";
    for (slowness, heard) in [(2, 1), (4, 0)] {
        let logs = LogCapture::install();
        let app = over(Arc::new(Recorder::default()), sending())
            .provide(Slowness(Duration::from_secs(slowness)))
            .module::<MailQueueModule>()
            .module::<SlowModule>()
            .build_headless()
            .await
            .expect("boots");
        let listener = app.container().get::<SlowListener>().expect("provided");
        let started = tokio::time::Instant::now();
        let outcome = attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
        assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
        assert_eq!(started.elapsed(), Duration::ZERO);

        stopped(app).await;
        assert_eq!(started.elapsed(), Duration::from_secs(slowness.min(3)));
        assert_eq!(listener.heard.load(Ordering::SeqCst), heard);
        let lines = logs.events_at(tracing::Level::WARN);
        assert_eq!(
            lines.iter().filter(|it| it.message == cut).count(),
            1 - heard
        );
    }
}

/// A transport that never answers.
struct Silent;

#[async_trait]
impl MailTransport for Silent {
    async fn deliver(&self, _: &MailDelivery) -> Result<MailReceipt, MailError> {
        pending().await
    }

    async fn check(&self) -> Result<(), MailError> {
        pending().await
    }
}

/// No one waits on a queued mail, so its server is given the time RFC 5321 gives
/// one to answer rather than a request's.
#[tokio::test(start_paused = true)]
async fn a_queued_mail_waits_ten_minutes_for_its_server() {
    let app = worker(Arc::new(Silent)).await;
    let asked = tokio::time::Instant::now();
    let outcome = attempt(&app, &mut delivered(MailQueue::NAME, welcome())).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    let waited = asked.elapsed();
    assert!(
        (Duration::from_mins(10)..Duration::from_mins(11)).contains(&waited),
        "{waited:?}"
    );
}

#[mail(
    subject = "Reset your password",
    text = "Open https://acme.test/reset/{token}",
    secrets(token)
)]
struct PasswordResetMail {
    token: Secret<String>,
}

static STORING: QueueBackend = QueueBackend::new("storing", Capabilities::NONE);

/// A backend keeping each record as it is handed one.
#[derive(Default)]
struct Storing(Mutex<Vec<(String, Value)>>);

#[async_trait]
impl JobProducer for Storing {
    fn backend(&self) -> &'static QueueBackend {
        &STORING
    }

    async fn enqueue(
        &self,
        queue: &QueueName,
        envelopes: Vec<Envelope>,
        _options: &PushOptions,
    ) -> Result<(), QueueError> {
        let records = envelopes
            .into_iter()
            .map(|envelope| (queue.to_string(), envelope.into_json()));
        self.0.lock().expect("lock").extend(records);
        Ok(())
    }
}

#[tokio::test]
async fn a_reset_mail_waits_on_either_mailer_s_queue_with_no_link_in_clear() {
    let storing = Arc::new(Storing::default());
    let jobs = Jobs::new(storing.clone(), Encrypter::new(&ring()));
    let reset = || {
        PasswordResetMail {
            token: "marked".into(),
        }
        .to("ada@acme.test")
        .expect("a mail")
    };
    jobs.push(MailQueue, reset()).await.expect("filed");
    jobs.push(MailQueue::of(Newsletter), reset())
        .await
        .expect("filed");

    let stored = std::mem::take(&mut *storing.0.lock().expect("lock"));
    let queues: Vec<_> = stored.iter().map(|(queue, _)| queue.as_str()).collect();
    assert_eq!(queues, ["nestrs_mail", "nestrs_mail_newsletter"]);
    for (_, record) in &stored {
        let record = record.to_string();
        for held in ["marked", "acme.test", "Reset"] {
            assert!(!record.contains(held), "{record}");
        }
    }
}

#[tokio::test]
async fn a_worker_sending_mails_with_no_key_is_refused_naming_each_queue() {
    let app = newsletter(
        over(Arc::new(Recorder::default()), sending()),
        Arc::new(Recorder::default()),
    )
    .override_value(EncryptionConfig::default())
    .module::<MailQueueModule>()
    .module::<MailQueueModule<Newsletter>>()
    .build_headless()
    .await
    .expect("the module boots: its worker is refused as it configures");
    let refused = nest_rs_queue::__private::consume::discover(app.container(), &STORING)
        .expect_err("no key to encrypt under")
        .to_string();
    for part in [
        "`nestrs_mail`",
        "`nestrs_mail_newsletter`",
        "NESTRS_ENCRYPTION__KEY",
    ] {
        assert!(refused.contains(part), "{refused}");
    }
}
