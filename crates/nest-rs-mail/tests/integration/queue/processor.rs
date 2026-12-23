use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::async_trait;
use nest_rs_mail::{MailDelivery, MailError, MailMessage, MailQueueModule, MailTransport};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_queue::__private::nest_rs_database::TransactionPolicy;
use nest_rs_testing::HeadlessApp;
use serde_json::{Value, json};

use crate::{JOB, Recorder, WELCOME, delivered, method, sending};

async fn worker(transport: Arc<dyn MailTransport>) -> HeadlessApp {
    HeadlessApp::builder()
        .provide(sending())
        .provide_dyn::<dyn MailTransport>(transport)
        .module::<MailQueueModule>()
        .build_headless()
        .await
        .expect("a worker draining the mail queue boots")
}

fn welcome() -> Value {
    let mail: MailMessage = WELCOME.to("ada@acme.test").expect("a mail");
    serde_json::to_value(mail).expect("it serializes")
}

async fn attempt(app: &HeadlessApp, delivery: &mut Delivery) -> AttemptOutcome {
    consume::attempt(method(), delivery, app.container().clone(), None).await
}

#[test]
fn the_mail_queue_is_drained_five_at_a_time_for_eleven_minutes_and_twenty_retries() {
    let options = method().options();
    assert_eq!(options.retries(), 20);
    assert_eq!(options.concurrency().get(), 5);
    assert_eq!(options.timeout(), Duration::from_mins(11));
    assert_eq!(options.transaction(), TransactionPolicy::Pool);
}

#[tokio::test]
async fn every_attempt_at_a_mail_says_the_message_id_of_its_job() {
    let transport = Arc::new(Recorder::default());
    let app = worker(transport.clone()).await;
    for _ in 0..2 {
        let outcome = attempt(&app, &mut delivered(welcome())).await;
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
    let outcome = attempt(&refused, &mut delivered(welcome())).await;
    assert!(
        matches!(outcome, AttemptOutcome::DeadLetter(_)),
        "{outcome:?}"
    );

    let later = worker(Recorder::answering(|| Err(MailError::transient("451")))).await;
    let mut delivery = delivered(welcome());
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
    let mut newer = welcome();
    newer["v"] = json!(2);
    let outcome = attempt(&app, &mut delivered(newer)).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    assert!(transport.accepted().is_empty());
}

/// A transport that never answers.
struct Silent;

#[async_trait]
impl MailTransport for Silent {
    async fn deliver(&self, _: &MailDelivery) -> Result<(), MailError> {
        pending().await
    }
}

/// No one waits on a queued mail, so its server is given the time RFC 5321 gives
/// one to answer rather than a request's.
#[tokio::test(start_paused = true)]
async fn a_queued_mail_waits_ten_minutes_for_its_server() {
    let app = worker(Arc::new(Silent)).await;
    let asked = tokio::time::Instant::now();
    let outcome = attempt(&app, &mut delivered(welcome())).await;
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
