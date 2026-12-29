use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use nest_rs_core::{Correlation, async_trait, injectable, module, with_request_scope};
use nest_rs_events::{EventsModule, listeners};
use nest_rs_mail::{
    MailConfig, MailDelivery, MailError, MailFailedEvent, MailMessage, MailModule, MailReceipt,
    MailSentEvent, MailTransport, Mailer,
};
use nest_rs_queue::__private::nest_rs_database::__private::with_executor;
use nest_rs_queue::__private::nest_rs_database::{
    AtomicBlock, Deferred, Executor, HeldTransaction, Holds, Outbox,
};
use nest_rs_testing::{HeadlessApp, LogCapture};
use serde_json::json;

use crate::queue::processor::{SlowListener, SlowModule, Slowness};
use crate::{HearingModule, MailsListener, Recorder, WELCOME, heard, over, sending, stopped};

async fn booted(
    transport: Arc<dyn MailTransport>,
    config: MailConfig,
) -> (HeadlessApp, Arc<Mailer>) {
    let app = over(transport, config)
        .build_headless()
        .await
        .expect("a seeded transport boots with no server named");
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

fn welcome() -> MailMessage {
    WELCOME.to("ada@home.test").expect("a mail")
}

#[tokio::test]
async fn a_mail_leaves_from_the_configured_sender_or_its_own() {
    let transport = Arc::new(Recorder::default());
    let (_app, mailer) = booted(transport.clone(), sending()).await;

    let first = mailer.send(welcome()).await.expect("accepted");
    let own = welcome()
        .with_from("news@letters.test")
        .expect("an address");
    let second = mailer.send(own).await.expect("accepted");

    let (first, second) = (first.message_id(), second.message_id());
    assert_ne!(first, second);
    for (id, domain) in [(first, "acme.test"), (second, "letters.test")] {
        let shown = id.to_string();
        let (minted, at) = shown
            .strip_circumfix('<', '>')
            .and_then(|id| id.split_once('@'))
            .unwrap_or_else(|| panic!("no Message-ID: {shown}"));
        assert_eq!(at, domain);
        let minted: uuid::Uuid = minted.parse().expect("a UUID");
        assert_eq!(minted.get_version_num(), 7, "{shown}");
    }
    assert_eq!(
        transport.accepted(),
        [
            (first.to_string(), "no-reply@acme.test".to_owned()),
            (second.to_string(), "news@letters.test".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_mail_sent_is_one_line_naming_no_one() {
    let logs = LogCapture::install();
    let (_app, mailer) = booted(Arc::new(Recorder::default()), sending()).await;
    let mail = welcome()
        .with_cc("Bob <bob@home.test>")
        .and_then(|mail| mail.with_bcc("eve@home.test"))
        .and_then(|mail| mail.with_bcc("ada@home.test"))
        .expect("a mail");
    let receipt = mailer.send(mail).await.expect("accepted");

    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.level, "debug");
    assert_eq!(line.field("mail").as_deref(), Some("WelcomeMail"));
    assert_eq!(line.field("backend").as_deref(), Some("Recorder"));
    assert_eq!(line.field("recipients").as_deref(), Some("3"));
    assert_eq!(
        line.field("message_id"),
        Some(receipt.message_id().to_string())
    );
    assert_eq!(line.field("backend_id"), None, "the transport gave none");
    for marked in ["home.test", "no-reply", "marked"] {
        assert!(!logs.quotes(marked), "a line quotes {marked}");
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

#[tokio::test(start_paused = true)]
async fn a_transport_that_never_answers_is_cut_at_the_bound() {
    let config = MailConfig {
        send_timeout: Duration::from_secs(7),
        ..sending()
    };
    let (_app, mailer) = booted(Arc::new(Silent), config).await;
    let asked = tokio::time::Instant::now();
    let refused = mailer.send(welcome()).await.expect_err("no answer");
    assert!(
        matches!(refused, MailError::Unanswered { within } if within == Duration::from_secs(7)),
        "{refused:?}"
    );
    assert_eq!(asked.elapsed(), Duration::from_secs(7));

    let refused = mailer.check().await.expect_err("no answer");
    assert!(
        matches!(refused, MailError::Unanswered { within } if within == Duration::from_secs(7)),
        "{refused:?}"
    );
    assert_eq!(asked.elapsed(), Duration::from_secs(14));
}

#[tokio::test]
async fn a_transport_that_panics_is_contained_and_filed_once() {
    let logs = LogCapture::install();
    let transport = Recorder::answering(|| panic!("the driver lost its socket"));
    let (_app, mailer) = booted(transport, sending()).await;
    let refused = mailer.send(welcome()).await.expect_err("it panicked");
    assert!(matches!(refused, MailError::Panicked), "{refused:?}");
    let filed = logs.events_at(tracing::Level::ERROR);
    assert_eq!(filed.len(), 1, "{filed:?}");
    logs.expect_one(nest_rs_mail::TARGET, "the mail transport panicked");
    logs.expect_none(nest_rs_mail::TARGET, "mail sent");
}

#[tokio::test]
async fn a_failure_is_answered_as_the_transport_said_it_and_logged_by_no_one() {
    let logs = LogCapture::install();
    let transport = Recorder::answering(|| Err(MailError::permanent("550")));
    let (_app, mailer) = booted(transport, sending()).await;
    let refused = mailer.send(welcome()).await.expect_err("refused");
    assert!(refused.is_permanent(), "{refused:?}");
    assert!(
        logs.events()
            .iter()
            .all(|event| event.target != nest_rs_mail::TARGET),
        "{:?}",
        logs.events()
    );
}

#[tokio::test]
async fn a_mail_of_a_newer_format_is_left_to_a_newer_release() {
    let transport = Arc::new(Recorder::default());
    let (_app, mailer) = booted(transport.clone(), sending()).await;
    let newer: MailMessage = serde_json::from_value(json!({
        "v": 2, "mail": "WelcomeMail", "to": [{ "address": "ada@home.test" }],
        "subject": "Hello", "text": "Hello", "html": "<p>Hello</p>",
    }))
    .expect("a newer format decodes");
    let refused = mailer.send(newer).await.expect_err("not whole");
    assert!(matches!(refused, MailError::NewerFormat), "{refused:?}");
    assert!(transport.accepted().is_empty());
}

/// An app hearing its mails, over a transport answering `answer`.
async fn hearing(
    answer: impl Fn() -> Result<(), MailError> + Send + Sync + 'static,
) -> (HeadlessApp, Arc<Mailer>) {
    let app = over(Recorder::answering(answer), sending())
        .module::<HearingModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

#[tokio::test]
async fn a_mail_sent_is_heard_by_its_name_and_its_message_id() {
    let (app, mailer) = hearing(|| Ok(())).await;
    let receipt = mailer.send(welcome()).await.expect("accepted");
    let id = receipt.message_id();
    assert_eq!(
        heard(app).await,
        [format!(
            "MailSentEvent {{ mail: \"WelcomeMail\", message_id: {id:?}, backend_id: None }}"
        )]
    );
}

#[tokio::test]
async fn the_identifier_a_transport_gives_is_answered_told_and_said() {
    let logs = LogCapture::install();
    let transport = Arc::new(Recorder {
        backend_id: Some("acme-42"),
        ..Recorder::default()
    });
    let app = over(transport.clone(), sending())
        .module::<HearingModule>()
        .build_headless()
        .await
        .expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let receipt = mailer.send(welcome()).await.expect("accepted");
    assert_eq!(receipt.backend_id(), Some("acme-42"));
    let id = receipt.message_id();
    assert_eq!(id.to_string(), transport.accepted()[0].0);
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend_id").as_deref(), Some("acme-42"));
    assert_eq!(line.field("message_id"), Some(id.to_string()));
    assert_eq!(
        heard(app).await,
        [format!(
            "MailSentEvent {{ mail: \"WelcomeMail\", message_id: {id:?}, \
             backend_id: Some(\"acme-42\") }}"
        )]
    );
}

#[tokio::test]
async fn a_mail_given_up_is_heard_and_whether_for_good() {
    let refusals: [(fn() -> MailError, bool); 2] = [
        (|| MailError::unavailable("the server is down"), false),
        (|| MailError::permanent("unknown sender"), true),
    ];
    for (refusal, permanent) in refusals {
        let (app, mailer) = hearing(move || Err(refusal())).await;
        mailer.send(welcome()).await.expect_err("refused");
        let heard = heard(app).await;
        let [event] = &heard[..] else {
            panic!("{heard:?}");
        };
        assert!(
            event.starts_with("MailFailedEvent { mail: \"WelcomeMail\", message_id: MessageId("),
            "{event}"
        );
        assert!(
            event.ends_with(&format!("@acme.test>\"), permanent: {permanent} }}")),
            "{event}"
        );
    }
}

/// Sends two mails at each end it hears of, one of them from a task of its own, until
/// its third.
#[injectable]
struct AgainListener {
    #[inject]
    mailer: Arc<Mailer>,
    heard: AtomicUsize,
}

impl AgainListener {
    async fn again(&self) {
        if self.heard.fetch_add(1, Ordering::SeqCst) < 2 {
            drop(self.mailer.send(welcome()).await);
            let (mailer, mail) = (Arc::clone(&self.mailer), welcome());
            let spawned = tokio::spawn(async move { mailer.send(mail).await });
            drop(spawned.await.expect("joined"));
        }
    }
}

#[listeners]
impl AgainListener {
    #[on_event]
    async fn on_sent(&self, _: MailSentEvent) {
        self.again().await;
    }

    #[on_event]
    async fn on_failed(&self, _: MailFailedEvent) {
        self.again().await;
    }
}

#[module(imports = [EventsModule, MailModule], providers = [AgainListener])]
struct AgainModule;

#[tokio::test]
async fn a_listener_sending_by_the_mailer_it_hears_is_heard_once() {
    let answers: [fn() -> Result<(), MailError>; 2] =
        [|| Ok(()), || Err(MailError::permanent("550"))];
    for answer in answers {
        let recorder = Recorder::answering(answer);
        let app = over(recorder.clone(), sending())
            .module::<AgainModule>()
            .build_headless()
            .await
            .expect("boots");
        let mailer = app.container().get::<Mailer>().expect("provided");
        assert_eq!(mailer.send(welcome()).await.is_ok(), answer().is_ok());
        let listener = app.container().get::<AgainListener>().expect("provided");
        stopped(app).await;
        assert_eq!(listener.heard.load(Ordering::SeqCst), 1);
        assert_eq!(recorder.asked(), 3);
    }
}

/// A job of the app's own waiting for them would be cut by its bound, and the mail sent
/// again.
#[tokio::test(start_paused = true)]
async fn a_send_answers_before_its_listeners_which_outlive_whoever_sent() {
    let transport = Arc::new(Recorder::default());
    let app = over(transport.clone(), sending())
        .provide(Slowness(Duration::from_mins(1)))
        .module::<SlowModule>()
        .build_headless()
        .await
        .expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    let job = async move { mailer.send(welcome()).await };
    let bounded = tokio::time::timeout(Duration::from_secs(1), job).await;
    bounded.expect("nothing holds the job").expect("accepted");
    tokio::time::sleep(Duration::from_mins(2)).await;
    let listener = app.container().get::<SlowListener>().expect("provided");
    assert_eq!(listener.heard.load(Ordering::SeqCst), 1);
    assert_eq!(transport.asked(), 1);
}

/// A transaction that rolls back: what waits for its commit never runs.
pub(crate) struct RolledBack;

impl Executor for RolledBack {
    fn holds(&self) -> Holds<'_> {
        Holds::Transaction(self)
    }
}

impl HeldTransaction for RolledBack {
    fn after_commit(&self, _: Deferred) {}

    fn savepoint(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no test opens a savepoint on this unit")
    }

    fn outbox(&self) -> Option<&dyn Outbox> {
        None
    }
}

#[tokio::test]
async fn a_mail_is_heard_in_its_sender_s_trace_and_whatever_its_unit_ends_in() {
    let (app, mailer) = hearing(|| Ok(())).await;
    let listener = app.container().get::<MailsListener>().expect("provided");
    let correlation = Correlation::minted(None);
    let sent = with_executor(Arc::new(RolledBack), mailer.send(welcome()));
    let sent = with_request_scope(None, correlation.clone(), sent).await;
    sent.expect("accepted");
    assert_eq!(heard(app).await.len(), 1, "the mail left all the same");
    let trace = *listener.trace.lock().expect("lock");
    assert_eq!(trace, Some(correlation.trace_id()));
}
