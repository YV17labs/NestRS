use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::async_trait;
use nest_rs_mail::{
    MailConfig, MailDelivery, MailError, MailMessage, MailSecretMessage, MailTransport, Mailer,
};
use nest_rs_testing::{HeadlessApp, LogCapture};
use serde_json::json;

use crate::{Recorder, WELCOME, over, sending};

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
    WELCOME.to("ada@acme.test").expect("a mail")
}

#[tokio::test]
async fn a_mail_leaves_from_the_configured_sender_or_its_own() {
    let transport = Arc::new(Recorder::default());
    let (_app, mailer) = booted(transport.clone(), sending()).await;

    let first = mailer.send(welcome()).await.expect("accepted");
    let own = welcome()
        .with_from("news@letters.test")
        .expect("an address");
    let second = mailer
        .send(MailSecretMessage::from(own))
        .await
        .expect("accepted");

    assert_ne!(first, second);
    for (id, domain) in [(&first, "acme.test"), (&second, "letters.test")] {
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
        .with_cc("Bob <bob@acme.test>")
        .and_then(|mail| mail.with_bcc("eve@acme.test"))
        .and_then(|mail| mail.with_bcc("ada@acme.test"))
        .expect("a mail");
    let id = mailer.send(mail).await.expect("accepted");

    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.level, "debug");
    assert_eq!(line.field("mail").as_deref(), Some("WelcomeMail"));
    assert_eq!(line.field("backend").as_deref(), Some("Recorder"));
    assert_eq!(line.field("recipients").as_deref(), Some("3"));
    assert_eq!(line.field("message_id"), Some(id.to_string()));
    for marked in ["ada@", "bob@", "eve@", "no-reply", "marked"] {
        assert!(!logs.quotes(marked), "a line quotes {marked}");
    }
}

/// A transport that never answers.
struct Silent;

#[async_trait]
impl MailTransport for Silent {
    async fn deliver(&self, _: &MailDelivery) -> Result<(), MailError> {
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
        "v": 2, "mail": "WelcomeMail", "to": { "address": "ada@acme.test" },
        "subject": "Hello", "text": "Hello", "html": "<p>Hello</p>",
    }))
    .expect("a newer format decodes");
    let refused = mailer.send(newer).await.expect_err("not whole");
    assert!(matches!(refused, MailError::NewerFormat), "{refused:?}");
    assert!(transport.accepted().is_empty());
}
