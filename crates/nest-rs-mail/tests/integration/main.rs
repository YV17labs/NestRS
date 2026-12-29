//! The mail port in process: its declaration, its sender and its transports,
//! against doubles of the test's own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod carrier;
mod mail;
mod mailer;
mod message;
mod module;
mod page;
mod queue;
mod redirect;
mod signer;
#[path = "../harness/smtp_peer.rs"]
mod smtp_peer;
mod stored_files;
#[path = "../harness/system_store.rs"]
mod system_store;
mod transport;
mod transports;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nest_rs_core::__private::current_correlation;
use nest_rs_core::{Instance, Instanced, TraceId, async_trait, injectable, instance, module};
use nest_rs_encryption::{EncryptionConfig, EncryptionKey};
use nest_rs_events::{EventsModule, listeners};
use nest_rs_mail::{
    MailConfig, MailDelivery, MailError, MailFailedEvent, MailReceipt, MailSentEvent,
    MailTransport, mail,
};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_queue::__private::nest_rs_database::UnitOfWork;
use nest_rs_queue::{Capabilities, ProcessMethod, QueueBackend, QueueName, WIRE_FORMAT_VERSION};
use nest_rs_testing::{HeadlessApp, TestAppBuilder};
use serde_json::{Value, json};

#[mail(subject = "Subject-marked {name}", text = "Text-marked {name}")]
struct WelcomeMail {
    name: &'static str,
}

const WELCOME: WelcomeMail = WelcomeMail {
    name: "Name-marked",
};

/// The mailer an app opens beside the default one.
#[instance]
struct Newsletter;

/// What a transport double answers the next mail.
type Answer = Box<dyn Fn() -> Result<(), MailError> + Send + Sync>;

/// A transport keeping each delivery it accepted.
#[derive(Default)]
struct Recorder {
    asked: AtomicUsize,
    accepted: Mutex<Vec<(String, String)>>,
    answer: Option<Answer>,
    /// What it names each mail by.
    backend_id: Option<&'static str>,
    /// How many times it was closed.
    closed: AtomicUsize,
}

impl Recorder {
    fn answering(answer: impl Fn() -> Result<(), MailError> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            answer: Some(Box::new(answer)),
            ..Self::default()
        })
    }

    /// How many mails it was asked to take, refused ones included.
    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    /// The Message-ID and the sender of each mail accepted.
    fn accepted(&self) -> Vec<(String, String)> {
        self.accepted.lock().expect("lock").clone()
    }

    /// Take `delivery`, unless its answer refuses it.
    fn take(&self, delivery: &MailDelivery) -> Result<(), MailError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.answer()?;
        self.accepted.lock().expect("lock").push((
            delivery.message_id().to_string(),
            delivery.from().address().to_owned(),
        ));
        Ok(())
    }

    fn answer(&self) -> Result<(), MailError> {
        self.answer.as_ref().map_or(Ok(()), |answer| answer())
    }

    fn close(&self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }

    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl<I: Instance> MailTransport<I> for Recorder {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.take(delivery)?;
        let receipt = MailReceipt::new(delivery);
        Ok(match self.backend_id {
            Some(id) => receipt.with_backend_id(id),
            None => receipt,
        })
    }

    async fn check(&self) -> Result<(), MailError> {
        self.answer()
    }

    async fn close(&self) -> Result<(), MailError> {
        Self::close(self);
        Ok(())
    }
}

/// What an app hears of its mails, printed whole.
#[injectable]
#[derive(Default)]
struct MailsListener {
    heard: Mutex<Vec<String>>,
    /// The trace the last one sent was heard under.
    trace: Mutex<Option<TraceId>>,
}

#[listeners]
impl MailsListener {
    #[on_event]
    async fn on_sent(&self, event: MailSentEvent) {
        *self.trace.lock().expect("lock") = current_correlation().map(|it| it.trace_id());
        self.heard.lock().expect("lock").push(format!("{event:?}"));
    }

    #[on_event]
    async fn on_failed(&self, event: MailFailedEvent) {
        self.heard.lock().expect("lock").push(format!("{event:?}"));
    }
}

#[module(imports = [EventsModule], providers = [MailsListener])]
struct HearingModule;

/// Stop `app`, its hooks run: a queued mail's listeners outlive its job.
async fn stopped(app: HeadlessApp) {
    app.init().await.expect("no init hook fails");
    app.close().await;
}

/// Everything `app` heard of its mails until it stopped, oldest first.
async fn heard(app: HeadlessApp) -> Vec<String> {
    let listener = app.container().get::<MailsListener>().expect("provided");
    stopped(app).await;
    let heard = listener.heard.lock().expect("lock").clone();
    for event in &heard {
        for marked in ["home.test", "no-reply", "marked"] {
            assert!(!event.contains(marked), "{event}");
        }
    }
    heard
}

/// A config naming a sender and no server.
fn sending() -> MailConfig {
    MailConfig {
        from: Some("Acme <no-reply@acme.test>".parse().expect("an address")),
        ..MailConfig::default()
    }
}

/// What `Newsletter`'s mailer sends by, under a sender of its own.
fn newsletter(
    app: TestAppBuilder,
    transport: Arc<dyn MailTransport<Newsletter>>,
) -> TestAppBuilder {
    app.provide(Instanced::<Newsletter, MailConfig>::from(MailConfig {
        from: Some("news@letters.test".parse().expect("an address")),
        ..MailConfig::default()
    }))
    .provide_dyn(transport)
}

/// What a mailer's queue is encrypted with.
fn ring() -> EncryptionConfig {
    EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    }
}

/// An app whose transport is `transport`, seeded, under `config`.
fn over(transport: Arc<dyn MailTransport>, config: MailConfig) -> TestAppBuilder {
    HeadlessApp::builder()
        .provide(ring())
        .provide(config)
        .provide_dyn::<dyn MailTransport>(transport)
        .module::<nest_rs_mail::MailModule>()
}

/// The attempt runs in process, so the backend it names only labels the span.
static IN_PROCESS: QueueBackend = QueueBackend::new("in-process", Capabilities::NONE);

/// What `app` drains `queue` with, where it drains it.
fn method(app: &HeadlessApp, queue: &str) -> Option<&'static ProcessMethod> {
    consume::discover(app.container(), &IN_PROCESS)
        .expect("the declared consumers are honoured")
        .into_iter()
        .find(|method| method.queue() == queue)
}

/// One attempt at `delivery`, as the worker of `app` runs it.
async fn attempt(app: &HeadlessApp, delivery: &mut Delivery) -> AttemptOutcome {
    let method = method(app, delivery.queue().as_str()).expect("the app drains the queue");
    let unit_of_work = app.container().get_dyn::<dyn UnitOfWork>();
    consume::attempt(method, delivery, app.container().clone(), unit_of_work).await
}

/// The id the job was pushed under.
const JOB: &str = "01997c5e-0000-7000-8000-000000000001";

fn delivered(queue: &str, payload: Value) -> Delivery {
    Delivery::new(
        &IN_PROCESS,
        QueueName::new(queue.to_owned()).expect("a queue's name"),
        json!({ "v": WIRE_FORMAT_VERSION, "id": JOB, "payload": payload }),
    )
}
