//! The mail port in process: its declaration, its sender and its transports,
//! against doubles of the test's own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod mail;
mod mailer;
mod message;
mod module;
mod queue;
#[path = "../harness/smtp_peer.rs"]
mod smtp_peer;
mod transports;

use std::sync::{Arc, Mutex};

use nest_rs_core::async_trait;
use nest_rs_mail::{MailConfig, MailDelivery, MailError, MailQueue, MailTransport, mail};
use nest_rs_queue::__private::consume::Delivery;
use nest_rs_queue::{
    Capabilities, ProcessMethod, Queue as _, QueueBackend, QueueName, WIRE_FORMAT_VERSION,
};
use nest_rs_testing::{HeadlessApp, TestAppBuilder};
use serde_json::{Value, json};

#[mail(subject = "Subject-marked {name}", text = "Text-marked {name}")]
struct WelcomeMail {
    name: &'static str,
}

const WELCOME: WelcomeMail = WelcomeMail {
    name: "Name-marked",
};

/// What a transport double answers the next mail.
type Answer = Box<dyn Fn() -> Result<(), MailError> + Send + Sync>;

/// A transport keeping each delivery it accepted.
#[derive(Default)]
struct Recorder {
    accepted: Mutex<Vec<(String, String)>>,
    answer: Option<Answer>,
    closed: Mutex<bool>,
}

impl Recorder {
    fn answering(answer: impl Fn() -> Result<(), MailError> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            answer: Some(Box::new(answer)),
            ..Self::default()
        })
    }

    /// The Message-ID and the sender of each mail accepted.
    fn accepted(&self) -> Vec<(String, String)> {
        self.accepted.lock().expect("lock").clone()
    }
}

#[async_trait]
impl MailTransport for Recorder {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError> {
        if let Some(answer) = &self.answer {
            answer()?;
        }
        self.accepted.lock().expect("lock").push((
            delivery.message_id().to_string(),
            delivery.from().address().to_owned(),
        ));
        Ok(())
    }

    async fn close(&self) -> Result<(), MailError> {
        *self.closed.lock().expect("lock") = true;
        Ok(())
    }
}

/// A config naming a sender and no server.
fn sending() -> MailConfig {
    MailConfig {
        from: Some("Acme <no-reply@acme.test>".parse().expect("an address")),
        ..MailConfig::default()
    }
}

/// An app whose transport is `transport`, seeded, under `config`.
fn over(transport: Arc<dyn MailTransport>, config: MailConfig) -> TestAppBuilder {
    HeadlessApp::builder()
        .provide(config)
        .provide_dyn::<dyn MailTransport>(transport)
        .module::<nest_rs_mail::MailModule>()
}

/// The attempt runs in process, so the backend it names only labels the span.
static IN_PROCESS: QueueBackend = QueueBackend::new("in-process", Capabilities::NONE);

fn method() -> &'static ProcessMethod {
    nest_rs_core::inventory::iter::<ProcessMethod>()
        .find(|method| method.queue() == MailQueue::NAME)
        .expect("the port drains its own queue")
}

/// The id the job was pushed under.
const JOB: &str = "01997c5e-0000-7000-8000-000000000001";

fn delivered(payload: Value) -> Delivery {
    Delivery::new(
        &IN_PROCESS,
        QueueName::new(MailQueue::NAME).expect("a queue's name"),
        json!({ "v": WIRE_FORMAT_VERSION, "id": JOB, "payload": payload }),
    )
}
