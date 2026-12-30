//! One attempt at a job through the port — the envelope, the handler, the
//! budget — and discovery, whose refusals every backend owes: a queue name
//! outside the rule, two methods on one queue, and each `#[process]` declaration
//! a backend without its capability cannot honour.

use std::any::TypeId;
use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_core::__private::field;
use nest_rs_core::{App, Collecting, Container, ContainerBuilder, Module, Registering};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_queue::__private::{
    HandlerContext, attach_process_method, nest_rs_database, process_method,
};
use nest_rs_queue::{
    ENCRYPTED_WIRE_FORMAT_VERSION, JobError, JobId, ProcessMethod, ProcessOptions, QueueBackend,
    QueueName, Throttle, UNREAD_PATIENCE, UNREAD_WAIT, WIRE_FORMAT_VERSION, processor, queue,
};
use serde_json::json;

/// A job id as a push mints it: a UUID v7.
const JOB_ID: &str = "01890a5d-ac96-774b-bcce-b302099a8057";

use crate::{
    BARE, FULL, TRANSCODED, TranscodeCommand, TranscodeProcessor, TranscodeQueue, honours, method,
    reaching,
};

fn transcode_delivery(file: &str) -> Delivery {
    Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": { "file": file } }),
    )
}

#[tokio::test]
async fn an_enveloped_job_reaches_its_method_through_an_attempt() {
    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = transcode_delivery("drained.wav");

    let outcome = consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut delivery,
        container,
        None,
    )
    .await;

    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(
        TRANSCODED.lock().expect("lock").as_slice(),
        &["drained.wav"]
    );
}

#[tokio::test]
async fn an_unversioned_payload_runs_and_warns_naming_its_queue() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({ "file": "legacy.wav" }),
    );

    let outcome = consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut delivery,
        container,
        None,
    )
    .await;

    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(TRANSCODED.lock().expect("lock").as_slice(), &["legacy.wav"]);
    let event = logs.expect_one(
        nest_rs_queue::TARGET,
        "processed an unversioned job payload",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("queue").as_deref(), Some("transcode"));
    assert!(
        event.field("hint").is_some(),
        "a bare warn is the defect — the hint says what to do about it: {:?}",
        event.fields,
    );

    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut delivery,
        container,
        None,
    )
    .await;
    assert_eq!(
        logs.find(
            nest_rs_queue::TARGET,
            "processed an unversioned job payload"
        )
        .len(),
        1,
        "one warn per delivery, not one per attempt",
    );
}

#[tokio::test]
async fn a_missing_provider_and_an_undecodable_payload_dead_letter_without_panicking() {
    let missing = consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut transcode_delivery("x.wav"),
        Container::builder().build().expect("the container builds"),
        None,
    )
    .await;
    let AttemptOutcome::DeadLetter(error) = missing else {
        panic!("a missing provider stays missing on every attempt: {missing:?}");
    };
    assert!(
        error.to_string().contains("not registered"),
        "names the wiring defect: {error}"
    );

    let mut drifted = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": { "wrong_field": "nope" } }),
    );
    let undecodable = consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut drifted,
        Container::builder()
            .provide(TranscodeProcessor)
            .build()
            .expect("the container builds"),
        None,
    )
    .await;
    let AttemptOutcome::DeadLetter(error) = undecodable else {
        panic!("the same bytes never decode on a retry: {undecodable:?}");
    };
    assert!(
        error.to_string().contains("failed to deserialize job"),
        "names the decode failure: {error}",
    );
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
enum CardKind {
    Visa,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
struct ChargeCommand {
    amount: u64,
    card: CardKind,
}

#[queue(name = "charges", job = ChargeCommand)]
struct ChargeQueue;

struct ChargeProcessor;

impl nest_rs_core::ProviderResidency for ChargeProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl ChargeProcessor {
    #[process(queue = ChargeQueue)]
    async fn charge(&self, _job: ChargeCommand) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn an_undecodable_payload_is_dead_lettered_without_its_values() {
    for (payload, said) in [
        (
            json!({ "amount": "sk_live_51HsecretTOKEN", "card": "Visa" }),
            "failed to deserialize job for queue `charges` at `amount`: invalid type: a string, expected u64",
        ),
        (
            json!({ "amount": 1, "card": "4242424242424242" }),
            "failed to deserialize job for queue `charges` at `card`: unknown variant, expected `Visa`",
        ),
    ] {
        let logs = nest_rs_testing::LogCapture::install();
        let mut delivery = Delivery::new(
            &BARE,
            QueueName::new("charges").expect("a valid name"),
            json!({ "v": WIRE_FORMAT_VERSION, "payload": payload }),
        );
        let outcome = consume::attempt(
            method("ChargeProcessor::charge"),
            &mut delivery,
            Container::builder()
                .provide(ChargeProcessor)
                .build()
                .expect("the container builds"),
            None,
        )
        .await;
        let AttemptOutcome::DeadLetter(error) = outcome else {
            panic!("the same bytes never decode on a retry: {outcome:?}");
        };
        assert_eq!(error.to_string(), said, "the dead-letter record's reason");
        let logged = logs.expect_one(
            nest_rs_queue::TARGET,
            "job dead-lettered: non-retryable failure",
        );
        assert_eq!(logged.field("error").as_deref(), Some(said));
    }
}

/// What every receipt handler below decodes its body as: a number, sent a secret.
const SECRET_BODY: &str = r#""sk_live_51HsecretTOKEN""#;

/// serde's sentence for that body, as the report every line and record carries.
const BODY_REPORT: &str = "invalid type: a string, expected u64 at line 1 column 24";

#[queue(name = "receipts-anyhow", job = String)]
struct ReceiptsAnyhowQueue;

#[queue(name = "receipts-serde", job = String)]
struct ReceiptsSerdeQueue;

#[queue(name = "receipts-context", job = String)]
struct ReceiptsContextQueue;

struct ReceiptProcessor;

impl nest_rs_core::ProviderResidency for ReceiptProcessor {
    const SINGLETON: bool = true;
}

/// A body decoding something of its own, in the three shapes a handler returns
/// it: the documented `anyhow::Result` with `?`, serde's error itself, and a
/// `.context(…)` over it.
#[processor]
impl ReceiptProcessor {
    #[process(queue = ReceiptsAnyhowQueue)]
    async fn with_question_mark(&self, body: String) -> anyhow::Result<()> {
        let _amount: u64 = serde_json::from_str(&body)?;
        Ok(())
    }

    #[process(queue = ReceiptsSerdeQueue, retries = 1)]
    async fn returning_serde(&self, body: String) -> Result<(), serde_json::Error> {
        serde_json::from_str::<u64>(&body).map(drop)
    }

    #[process(queue = ReceiptsContextQueue)]
    async fn with_context(&self, body: String) -> anyhow::Result<()> {
        use anyhow::Context;
        let _amount: u64 = serde_json::from_str(&body).context("upstream reply")?;
        Ok(())
    }
}

/// No event this capture holds carries `needle` in any field.
fn assert_never_quoted(logs: &nest_rs_testing::LogCapture, needle: &str) {
    let quoting: Vec<String> = logs
        .events()
        .into_iter()
        .filter(|event| event.fields.values().any(|value| value.contains(needle)))
        .map(|event| format!("{} {:?}", event.message, event.fields))
        .collect();
    assert!(quoting.is_empty(), "lines quoting the value: {quoting:#?}");
}

async fn receipt_attempt(
    method_name: &str,
    queue: &str,
) -> (AttemptOutcome, nest_rs_testing::LogCapture) {
    let logs = nest_rs_testing::LogCapture::install();
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new(queue.to_owned()).expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": SECRET_BODY }),
    );
    let outcome = consume::attempt(
        method(method_name),
        &mut delivery,
        Container::builder()
            .provide(ReceiptProcessor)
            .build()
            .expect("the container builds"),
        None,
    )
    .await;
    (outcome, logs)
}

#[tokio::test]
async fn a_decode_failure_a_handler_returns_is_said_without_its_value_in_every_shape() {
    for (method_name, queue, said) in [
        (
            "ReceiptProcessor::with_question_mark",
            "receipts-anyhow",
            BODY_REPORT.to_owned(),
        ),
        (
            "ReceiptProcessor::with_context",
            "receipts-context",
            format!("upstream reply: {BODY_REPORT}"),
        ),
    ] {
        let (outcome, logs) = receipt_attempt(method_name, queue).await;
        let AttemptOutcome::DeadLetter(error) = outcome else {
            panic!("no retry is declared, so the failure dead-letters: {outcome:?}");
        };
        assert_eq!(
            nest_rs_core::error_message(&error),
            said,
            "the record an adapter keeps"
        );
        let line = logs.expect_one(
            nest_rs_queue::TARGET,
            "job dead-lettered: retry budget spent",
        );
        assert_eq!(line.field("error").as_deref(), Some(said.as_str()));
        assert_never_quoted(&logs, "sk_live");
    }

    let (outcome, logs) =
        receipt_attempt("ReceiptProcessor::returning_serde", "receipts-serde").await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    let warned = logs.expect_one(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    assert_eq!(
        warned.field("error").as_deref(),
        Some(BODY_REPORT),
        "said once, as its report — not serde's sentence and then the report",
    );
    assert_never_quoted(&logs, "sk_live");
}

static TRIMMED: Mutex<Option<String>> = Mutex::new(None);

// The pipe carrier is the handler's type; the queue's `job` is the wire payload
// the pipe runs on.
#[queue(name = "trimmed", job = String)]
struct TrimmedQueue;

struct TrimProcessor;

impl nest_rs_core::ProviderResidency for TrimProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl TrimProcessor {
    #[process(queue = TrimmedQueue)]
    async fn trim(&self, name: nest_rs_pipes::Piped<nest_rs_pipes::Trim>) -> anyhow::Result<()> {
        *TRIMMED.lock().expect("lock") = Some(name.into_inner());
        Ok(())
    }
}

#[tokio::test]
async fn a_piped_job_argument_runs_its_pipe_before_the_handler() {
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("trimmed").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": "  hi  " }),
    );

    let outcome = consume::attempt(
        method("TrimProcessor::trim"),
        &mut delivery,
        Container::builder()
            .provide(TrimProcessor)
            .build()
            .expect("the container builds"),
        None,
    )
    .await;

    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(
        TRIMMED.lock().expect("lock").as_deref(),
        Some("hi"),
        "the handler saw the trimmed value, not the raw payload",
    );
}

#[queue(name = "id-lists", job = String)]
struct IdListsQueue;

struct IdListProcessor;

impl nest_rs_core::ProviderResidency for IdListProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl IdListProcessor {
    #[process(queue = IdListsQueue)]
    async fn ids(
        &self,
        _ids: nest_rs_pipes::Piped<nest_rs_pipes::ParseArray<u64>>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_list_a_pipe_refuses_is_dead_lettered_without_the_refused_item() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("id-lists").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": "1,sk_live_51HsecretTOKEN,3" }),
    );

    let outcome = consume::attempt(
        method("IdListProcessor::ids"),
        &mut delivery,
        Container::builder()
            .provide(IdListProcessor)
            .build()
            .expect("the container builds"),
        None,
    )
    .await;

    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("a refusal repeats on every attempt, so it dead-letters: {outcome:?}");
    };
    let recorded = format!("{} {error:?}", nest_rs_core::error_message(&error));
    assert!(
        !recorded.contains("sk_live"),
        "the dead-letter record quotes the item: {recorded}",
    );
    logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: non-retryable failure",
    );
    assert_never_quoted(&logs, "sk_live");
}

/// A signup the processor validates itself, the way its service does.
#[nest_rs_core::input]
#[derive(Clone)]
struct Signup {
    #[validate(length(min = 32))]
    password: String,
}

/// A developer's own error: a constant sentence, the validation failure kept as
/// its source.
#[derive(Debug, thiserror::Error)]
enum SignupError {
    #[error("validation failed")]
    Validation(#[from] nest_rs_core::__private::validator::ValidationErrors),
}

#[queue(name = "signups", job = String)]
struct SignupsQueue;

struct SignupProcessor;

impl nest_rs_core::ProviderResidency for SignupProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl SignupProcessor {
    #[process(queue = SignupsQueue, retries = 1)]
    async fn sign_up(&self, password: String) -> Result<(), SignupError> {
        use nest_rs_core::__private::validator::Validate;
        Signup { password }.validate()?;
        Ok(())
    }
}

/// validator's own `Display` prints every rule's parameters, the submitted value among them.
#[tokio::test]
async fn a_validation_failure_a_handler_returns_is_said_without_the_submitted_value() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(SignupProcessor)
        .build()
        .expect("the container builds");
    let sign_up = method("SignupProcessor::sign_up");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("signups").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": "sk_live_51HsecretTOKEN" }),
    );

    let first = consume::attempt(sign_up, &mut delivery, container.clone(), None).await;
    assert!(matches!(first, AttemptOutcome::Retry { .. }), "{first:?}");
    let last = consume::attempt(sign_up, &mut delivery, container, None).await;

    let AttemptOutcome::DeadLetter(error) = last else {
        panic!("the second attempt spends the budget: {last:?}");
    };
    let record = nest_rs_core::error_message(&error);
    assert!(
        !record.contains("sk_live"),
        "the dead-letter record quotes the submitted value: {record}",
    );
    logs.expect_one(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: retry budget spent",
    );
    assert_never_quoted(&logs, "sk_live");
}

/// The signups the processor below reached.
static SIGNED_UP: AtomicU32 = AtomicU32::new(0);

#[queue(name = "signup-forms", job = Signup)]
struct SignupFormsQueue;

struct SignupFormProcessor;

impl nest_rs_core::ProviderResidency for SignupFormProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl SignupFormProcessor {
    #[process(queue = SignupFormsQueue, retries = 3)]
    async fn sign_up(&self, _signup: Signup) -> anyhow::Result<()> {
        SIGNED_UP.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A job whose type declares rules is validated after it decodes, before the
/// handler: the same payload fails every attempt, so it dead-letters at once.
#[tokio::test]
async fn a_job_whose_type_declares_rules_is_refused_before_the_handler() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("signup-forms").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": { "password": "sk_live_51Hsecret" } }),
    );

    let outcome = consume::attempt(
        method("SignupFormProcessor::sign_up"),
        &mut delivery,
        Container::builder()
            .provide(SignupFormProcessor)
            .build()
            .expect("the container builds"),
        None,
    )
    .await;

    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("a refusal repeats on every attempt, so it dead-letters: {outcome:?}");
    };
    assert_eq!(SIGNED_UP.load(Ordering::SeqCst), 0, "the handler ran");
    let recorded = format!("{} {error:?}", nest_rs_core::error_message(&error));
    assert!(recorded.contains("validation failed"), "{recorded}");
    assert!(
        recorded.contains("password"),
        "the field is named: {recorded}"
    );
    assert!(
        !recorded.contains("sk_live"),
        "the value is quoted: {recorded}"
    );
    logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: non-retryable failure",
    );
    assert_never_quoted(&logs, "sk_live");
}

/// Signups sent at once.
#[nest_rs_core::input]
#[derive(Clone)]
struct TeamSignup {
    members: std::collections::BTreeMap<String, Signup>,
}

#[queue(name = "team-signups", job = TeamSignup)]
struct TeamSignupsQueue;

struct TeamSignupProcessor;

impl nest_rs_core::ProviderResidency for TeamSignupProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl TeamSignupProcessor {
    #[process(queue = TeamSignupsQueue)]
    async fn sign_up(&self, _team: TeamSignup) -> anyhow::Result<()> {
        panic!("a member breaks the rule of its type");
    }
}

#[tokio::test]
async fn a_jobs_fields_are_held_to_the_rules_of_their_types() {
    let team = json!({ "members": { "ada": { "password": "short" } } });
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("team-signups").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": team }),
    );
    let container = Container::builder().provide(TeamSignupProcessor).build();

    let outcome = consume::attempt(
        method("TeamSignupProcessor::sign_up"),
        &mut delivery,
        container.expect("the container builds"),
        None,
    )
    .await;

    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("a refusal repeats on every attempt, so it dead-letters: {outcome:?}");
    };
    let recorded = nest_rs_core::error_message(&error);
    assert!(recorded.contains("validation failed"), "{recorded}");
}

/// A unit of work that reports it could not honour the attempt, carrying the
/// classification a driver reaches from the database's own error.
struct Unsettleable(nest_rs_database::UnhonouredError);

struct UnsettleableUnit(nest_rs_database::UnhonouredError);

/// The handle an unsettleable unit installs.
struct Nowhere;

impl nest_rs_database::Executor for Nowhere {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Pool(self)
    }
}

impl nest_rs_database::HeldPool for Nowhere {
    fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
        unreachable!("no test opens a block on this handle")
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
        None
    }
}

impl nest_rs_database::UnitOfWork for Unsettleable {
    fn open(
        &self,
        _: &nest_rs_database::UnitSpec,
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::UnhonouredError> {
        Ok(Box::new(UnsettleableUnit(self.0)))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl nest_rs_database::OpenUnit for UnsettleableUnit {
    fn executor(&self) -> Arc<dyn nest_rs_database::Executor> {
        Arc::new(Nowhere)
    }

    fn settle(
        self: Box<Self>,
        _ok: bool,
    ) -> Pin<Box<dyn Future<Output = nest_rs_database::Settlement> + Send>> {
        let why = self.0;
        Box::pin(async move { nest_rs_database::Settlement::Unhonoured(why) })
    }
}

async fn settle(why: nest_rs_database::UnhonouredError) -> AttemptOutcome {
    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut transcode_delivery("drained.wav"),
        container,
        Some(Arc::new(Unsettleable(why))),
    )
    .await
}

#[tokio::test]
async fn an_attempt_its_unit_could_not_settle_carries_the_classification() {
    let transient = settle(nest_rs_database::UnhonouredError::retryable(
        "the job's transaction could not be committed",
    ))
    .await;
    assert!(
        matches!(transient, AttemptOutcome::Retry { .. }),
        "a serialization conflict is what the retry budget is for: {transient:?}",
    );

    let deterministic = settle(nest_rs_database::UnhonouredError::deterministic(
        "the job's transaction could not be committed",
    ))
    .await;
    let AttemptOutcome::DeadLetter(error) = deterministic else {
        panic!("a failure that repeats identically dead-letters at once: {deterministic:?}");
    };
    assert_eq!(
        error.to_string(),
        "the job's transaction could not be committed",
        "the sentence the driver wrote is what the dead-letter record carries",
    );
}

/// A unit of work recording the job each unit it opens names, and settling
/// nothing.
#[derive(Default)]
struct Recording(Mutex<Vec<Option<nest_rs_database::JobRef>>>);

struct Recorded;

impl nest_rs_database::UnitOfWork for Recording {
    fn open(
        &self,
        spec: &nest_rs_database::UnitSpec,
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::UnhonouredError> {
        self.0.lock().expect("lock").push(spec.job.clone());
        Ok(Box::new(Recorded))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl nest_rs_database::OpenUnit for Recorded {
    fn executor(&self) -> Arc<dyn nest_rs_database::Executor> {
        Arc::new(Nowhere)
    }

    fn settle(
        self: Box<Self>,
        _ok: bool,
    ) -> Pin<Box<dyn Future<Output = nest_rs_database::Settlement> + Send>> {
        Box::pin(async { nest_rs_database::Settlement::Settled })
    }
}

/// The identity each attempt handed `IdentifiedProcessor`: its job id and number.
static IDENTIFIED: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

struct IdentifiedProcessor;

impl nest_rs_core::ProviderResidency for IdentifiedProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl IdentifiedProcessor {
    #[process(queue = TranscodeQueue, retries = 1)]
    async fn identified(
        &self,
        _job: TranscodeCommand,
        attempt: nest_rs_queue::Attempt,
    ) -> anyhow::Result<()> {
        IDENTIFIED
            .lock()
            .expect("lock")
            .push((attempt.job_id().to_string(), attempt.number()));
        anyhow::bail!("failing, so the job is attempted again")
    }
}

#[tokio::test]
async fn the_unit_an_attempt_opens_names_the_job_and_attempt_its_method_is_handed() {
    let container = Container::builder()
        .provide(IdentifiedProcessor)
        .build()
        .expect("the container builds");
    let recording = Arc::new(Recording::default());
    let mut delivery = transcode_delivery("x.wav");
    for _ in 1..=2 {
        consume::attempt(
            method("IdentifiedProcessor::identified"),
            &mut delivery,
            container.clone(),
            Some(Arc::clone(&recording) as Arc<dyn nest_rs_database::UnitOfWork>),
        )
        .await;
    }
    let handed = IDENTIFIED.lock().expect("lock").clone();
    let named: Vec<(String, u32)> = recording
        .0
        .lock()
        .expect("lock")
        .iter()
        .map(|job| {
            let job = job.as_ref().expect("a queue attempt names its job");
            assert_eq!(job.queue, "transcode");
            (job.id.to_string(), job.attempt)
        })
        .collect();
    assert_eq!(handed.len(), 2, "{handed:?}");
    assert_eq!((handed[0].1, handed[1].1), (1, 2), "counted from 1");
    assert_eq!(handed[0].0, handed[1].0, "one id across attempts");
    assert_eq!(
        named, handed,
        "the driver and the method agree on one identity"
    );
}

/// A unit of work settling the way a driver owes it — on a task of its own —
/// that answers after `takes`, never when `takes` is `None`, declaring `net`,
/// and recording how each unit it opened was settled.
struct Settling {
    takes: Option<Duration>,
    net: Duration,
    settled: Arc<Mutex<Vec<bool>>>,
}

struct SettlingUnit {
    takes: Option<Duration>,
    settled: Arc<Mutex<Vec<bool>>>,
}

impl nest_rs_database::UnitOfWork for Settling {
    fn open(
        &self,
        _: &nest_rs_database::UnitSpec,
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::UnhonouredError> {
        Ok(Box::new(SettlingUnit {
            takes: self.takes,
            settled: Arc::clone(&self.settled),
        }))
    }

    fn settle_net(&self) -> Duration {
        self.net
    }
}

impl nest_rs_database::OpenUnit for SettlingUnit {
    fn executor(&self) -> Arc<dyn nest_rs_database::Executor> {
        Arc::new(Nowhere)
    }

    fn settle(
        self: Box<Self>,
        ok: bool,
    ) -> Pin<Box<dyn Future<Output = nest_rs_database::Settlement> + Send>> {
        self.settled.lock().expect("lock").push(ok);
        let takes = self.takes;
        let settling = tokio::spawn(async move {
            match takes {
                Some(takes) => tokio::time::sleep(takes).await,
                None => std::future::pending().await,
            }
        });
        Box::pin(async move {
            drop(settling.await);
            nest_rs_database::Settlement::Settled
        })
    }
}

struct TimedProcessor;

impl nest_rs_core::ProviderResidency for TimedProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl TimedProcessor {
    /// Answers within its timeout when the file says so, else outlives it.
    #[process(queue = TranscodeQueue, retries = 1, timeout = "1s")]
    async fn timed(&self, job: TranscodeCommand) -> anyhow::Result<()> {
        let took = if job.file == "quick.wav" { 500 } else { 5_000 };
        tokio::time::sleep(Duration::from_millis(took)).await;
        Ok(())
    }
}

async fn timed_attempt(
    file: &str,
    takes: Option<Duration>,
    net: Duration,
) -> (AttemptOutcome, Vec<bool>) {
    let settled = Arc::new(Mutex::new(Vec::new()));
    let unit = Settling {
        takes,
        net,
        settled: Arc::clone(&settled),
    };
    let outcome = consume::attempt(
        method("TimedProcessor::timed"),
        &mut transcode_delivery(file),
        Container::builder()
            .provide(TimedProcessor)
            .build()
            .expect("the container builds"),
        Some(Arc::new(unit)),
    )
    .await;
    let settled = settled.lock().expect("lock").clone();
    (outcome, settled)
}

#[tokio::test(start_paused = true)]
async fn an_attempt_whose_body_answered_in_time_is_never_cut_while_it_commits() {
    let started = tokio::time::Instant::now();
    let (outcome, settled) = timed_attempt(
        "quick.wav",
        Some(Duration::from_secs(2)),
        Duration::from_secs(16),
    )
    .await;
    assert!(
        matches!(outcome, AttemptOutcome::Ok),
        "a commit outrunning the timeout is no timeout, so nothing is replayed: {outcome:?}"
    );
    assert_eq!(settled, [true]);
    assert_eq!(started.elapsed(), Duration::from_millis(2500));
}

#[tokio::test(start_paused = true)]
async fn an_attempt_whose_body_outran_its_timeout_is_cut_rolled_back_and_retried() {
    let logs = nest_rs_testing::LogCapture::install();
    let started = tokio::time::Instant::now();
    let (outcome, settled) = timed_attempt(
        "slow.wav",
        Some(Duration::from_secs(3)),
        Duration::from_secs(16),
    )
    .await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    assert_eq!(settled, [false], "the cut body's unit rolls back");
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(1),
        "answered at the timeout, its rollback left to the driver"
    );
    let line = logs.expect_one(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert!(
        line.field("error")
            .is_some_and(|error| error.contains("1s timeout")),
        "{line:?}"
    );
    assert_eq!(
        span.field("otel.status_description"),
        line.field("error"),
        "the cut's own sentence describes its span: {:?}",
        span.fields,
    );
}

#[tokio::test(start_paused = true)]
async fn an_attempt_whose_commit_never_answers_is_dead_lettered_in_doubt_past_the_net() {
    let logs = nest_rs_testing::LogCapture::install();
    let started = tokio::time::Instant::now();
    let (outcome, _) = timed_attempt("quick.wav", None, Duration::from_secs(1)).await;
    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("what may have landed is never run again: {outcome:?}");
    };
    assert!(!error.retryable);
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(2),
        "the timeout, then the unit's net"
    );
    let line = logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: its commit did not answer in time, and what it wrote may have landed",
    );
    assert_eq!(line.level, "error");
    assert_eq!(line.field("outcome").as_deref(), Some("in_doubt"));
}

static FLAKY_RUNS: AtomicU32 = AtomicU32::new(0);

struct FlakyProcessor;

impl nest_rs_core::ProviderResidency for FlakyProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl FlakyProcessor {
    #[process(queue = TranscodeQueue, retries = 2)]
    async fn flaky(&self, _job: TranscodeCommand) -> anyhow::Result<()> {
        FLAKY_RUNS.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("the upstream API timed out")
    }
}

#[tokio::test]
async fn a_retryable_failure_runs_again_while_the_budget_lasts_then_dead_letters() {
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let mut delivery = transcode_delivery("x.wav");

    let mut outcomes = Vec::new();
    let mut attempts = Vec::new();
    for _ in 1..=3 {
        attempts.push(delivery.attempt());
        outcomes.push(consume::attempt(flaky, &mut delivery, container.clone(), None).await);
    }
    assert_eq!(
        attempts,
        [1, 2, 3],
        "the delivery counts, so no adapter does"
    );

    assert!(
        matches!(outcomes[0], AttemptOutcome::Retry { .. }),
        "{outcomes:?}"
    );
    assert!(
        matches!(outcomes[1], AttemptOutcome::Retry { .. }),
        "{outcomes:?}"
    );
    assert!(
        matches!(outcomes[2], AttemptOutcome::DeadLetter(_)),
        "{outcomes:?}"
    );
    assert_eq!(
        FLAKY_RUNS.load(Ordering::SeqCst),
        3,
        "three attempts ran, and the stored job survived the two that were followed by another",
    );
}

/// Told when the stuck method has started, so its attempt is dropped mid-run.
static STUCK_STARTED: tokio::sync::Notify = tokio::sync::Notify::const_new();

struct StuckProcessor;

impl nest_rs_core::ProviderResidency for StuckProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl StuckProcessor {
    #[process(queue = TranscodeQueue)]
    async fn stuck(&self, _job: TranscodeCommand) -> anyhow::Result<()> {
        STUCK_STARTED.notify_one();
        std::future::pending::<()>().await;
        Ok(())
    }
}

#[tokio::test]
async fn an_attempt_its_driver_drops_files_its_line_cancelled_in_the_jobs_trace() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(StuckProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = transcode_delivery("stuck.wav");

    {
        let attempt = consume::attempt(
            method("StuckProcessor::stuck"),
            &mut delivery,
            container,
            None,
        );
        tokio::select! {
            outcome = attempt => panic!("the stuck method settled: {outcome:?}"),
            () = STUCK_STARTED.notified() => {}
        }
    }

    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_queue::unit::JOB.name(),
    );
    assert_eq!(
        line.field("outcome").as_deref(),
        Some(nest_rs_core::operation_log::CANCELLED),
        "{line:#?}",
    );
    assert_eq!(line.field("attempt").as_deref(), Some("1"));
    assert_eq!(line.field("queue").as_deref(), Some("transcode"));
    assert_eq!(line.field("host").as_deref(), Some("StuckProcessor"));
    assert_eq!(line.field("method").as_deref(), Some("stuck"));
    assert_eq!(line.field("processor"), None, "{line:#?}");
    assert!(line.field("duration_ms").is_some(), "{line:#?}");
    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert_eq!(span.field("host").as_deref(), Some("StuckProcessor"));
    assert_eq!(span.field("method").as_deref(), Some("stuck"));
    assert_eq!(span.field("processor"), None, "{:?}", span.fields);
    assert!(
        line.trace_id.is_some(),
        "the line carries the job's trace: {line:#?}"
    );
    assert_eq!(line.trace_id, span.field("trace_id"), "{line:#?}");
    assert_eq!(
        span.field("error.type").as_deref(),
        Some(nest_rs_core::operation_log::CANCELLED),
        "{:?}",
        span.fields,
    );
    assert_eq!(span.field("otel.status_code").as_deref(), Some("error"));
    assert!(
        logs.events()
            .iter()
            .all(|event| !event.message.starts_with("job dead-lettered")
                && !event.message.starts_with("job failed")),
        "a dropped attempt is neither failed nor dead-lettered here",
    );
}

/// The `queue.job` spans an attempt opened, in creation order.
fn job_spans(logs: &nest_rs_testing::LogCapture) -> Vec<nest_rs_testing::CapturedSpan> {
    logs.spans()
        .into_iter()
        .filter(|span| {
            span.target == nest_rs_queue::TARGET && span.name == nest_rs_queue::unit::JOB.name()
        })
        .collect()
}

/// Two attempts at one delivery of `value`, both failing retryably.
async fn two_attempts(value: serde_json::Value) -> nest_rs_testing::LogCapture {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        value,
    );
    for _ in 1..=2 {
        let outcome = consume::attempt(flaky, &mut delivery, container.clone(), None).await;
        assert!(
            matches!(outcome, AttemptOutcome::Retry { .. }),
            "{outcome:?}"
        );
    }
    logs
}

#[tokio::test]
async fn every_attempt_at_a_delivery_without_a_usable_trace_runs_in_the_first_attempts_trace() {
    let cases = [
        ("no envelope", json!({ "file": "x.wav" }), None),
        (
            "an actor alone",
            json!({ "v": WIRE_FORMAT_VERSION, "payload": { "file": "x.wav" }, "actor_id": "user-7" }),
            Some("user-7"),
        ),
        (
            "a corrupt traceparent",
            json!({ "v": WIRE_FORMAT_VERSION, "payload": { "file": "x.wav" }, "traceparent": "00-zz" }),
            None,
        ),
    ];
    for (case, value, actor) in cases {
        let logs = two_attempts(value).await;
        let spans = job_spans(&logs);
        assert_eq!(spans.len(), 2, "{case}: {spans:#?}");
        let (first, second) = (&spans[0], &spans[1]);
        assert!(first.field("trace_id").is_some(), "{case}: {first:#?}");
        assert_eq!(
            first.field("trace_id"),
            second.field("trace_id"),
            "{case}: the attempts at one delivery share one trace",
        );
        assert_eq!(
            second.field("parent_span_id"),
            first.field("span_id"),
            "{case}: a later attempt is a child of the first",
        );
        for span in &spans {
            assert_eq!(
                span.field("continued_trace").as_deref(),
                Some("false"),
                "{case}: nothing was continued from the producer",
            );
            assert_eq!(span.field(field::ENDUSER_ID).as_deref(), actor, "{case}");
        }
        let started = logs.find(nest_rs_queue::TARGET, "job started");
        assert_eq!(started.len(), 2, "{case}: {started:#?}");
        for (line, span) in started.iter().zip(&spans) {
            assert_eq!(line.trace_id, span.field("trace_id"), "{case}: {line:#?}");
            assert_eq!(line.span_id, span.field("span_id"), "{case}: {line:#?}");
            assert_eq!(line.actor_id.as_deref(), actor, "{case}: {line:#?}");
        }
        if case == "no envelope" {
            let warned = logs.expect_one(
                nest_rs_queue::TARGET,
                "processed an unversioned job payload",
            );
            assert_eq!(
                warned.trace_id,
                spans[0].field("trace_id"),
                "{case}: the warn is filed inside the first attempt's trace: {warned:#?}",
            );
        }
    }
}

#[tokio::test]
async fn every_attempt_at_a_continued_delivery_is_a_child_of_the_enqueue() {
    let enqueue = nest_rs_core::Correlation::minted(None);
    let logs = two_attempts(json!({
        "v": WIRE_FORMAT_VERSION,
        "payload": { "file": "x.wav" },
        "traceparent": enqueue.traceparent().to_string(),
    }))
    .await;

    let spans = job_spans(&logs);
    assert_eq!(spans.len(), 2, "{spans:#?}");
    for span in &spans {
        assert_eq!(span.field("trace_id"), Some(enqueue.trace_id().to_string()));
        assert_eq!(
            span.field("parent_span_id"),
            Some(enqueue.span_id().to_string()),
        );
        assert_eq!(span.field("continued_trace").as_deref(), Some("true"));
    }
    logs.expect_none(
        nest_rs_queue::TARGET,
        "job envelope carries keys this consumer cannot use",
    );
}

#[tokio::test]
async fn an_envelope_carrying_an_unusable_trace_context_runs_and_says_so_once() {
    let logs = two_attempts(json!({
        "v": WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "payload": { "file": "x.wav" },
        "traceparent": "garbage",
        "actor_id": 7,
    }))
    .await;

    let event = logs.expect_one(
        nest_rs_queue::TARGET,
        "job envelope carries keys this consumer cannot use",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("queue").as_deref(), Some("transcode"));
    assert_eq!(
        event.field("job_id").as_deref(),
        Some(JOB_ID),
        "the id the envelope carries"
    );
    assert_eq!(
        event.field("unusable").as_deref(),
        Some("traceparent, actor_id")
    );
    let hint = event.field("hint").unwrap_or_default();
    assert!(
        hint.contains("runs under a trace of its own") && hint.contains("runs for no actor"),
        "{event:#?}"
    );
    assert!(
        !event.fields.contains_key("actor_id"),
        "a field named `actor_id` would read as the actor the line names: {event:#?}",
    );
    let spans = job_spans(&logs);
    assert_eq!(
        event.trace_id,
        spans[0].field("trace_id"),
        "the warn is filed inside the first attempt's trace: {event:#?}",
    );
    assert_eq!(
        spans[0].field(field::ENDUSER_ID),
        None,
        "a number names no actor"
    );
}

#[tokio::test]
async fn a_usable_trace_beside_an_actor_naming_nobody_says_only_what_the_job_lost() {
    for (case, actor) in [("a number", json!(7)), ("an empty string", json!(""))] {
        let enqueue = nest_rs_core::Correlation::minted(None);
        let logs = two_attempts(json!({
            "v": WIRE_FORMAT_VERSION,
            "payload": { "file": "x.wav" },
            "traceparent": enqueue.traceparent().to_string(),
            "actor_id": actor,
        }))
        .await;

        let event = logs.expect_one(
            nest_rs_queue::TARGET,
            "job envelope carries keys this consumer cannot use",
        );
        assert_eq!(
            event.field("unusable").as_deref(),
            Some("actor_id"),
            "{case}"
        );
        let hint = event.field("hint").unwrap_or_default();
        assert!(
            hint.contains("runs for no actor") && !hint.contains("trace of its own"),
            "{case}: {hint}"
        );
        let spans = job_spans(&logs);
        assert_eq!(
            spans[0].field("continued_trace").as_deref(),
            Some("true"),
            "{case}"
        );
        assert_eq!(spans[0].field(field::ENDUSER_ID), None, "{case}");
    }
}

#[tokio::test]
async fn an_unusable_tracestate_beside_a_usable_trace_is_dropped_and_said() {
    let enqueue = nest_rs_core::Correlation::minted(None);
    let logs = two_attempts(json!({
        "v": WIRE_FORMAT_VERSION,
        "payload": { "file": "x.wav" },
        "traceparent": enqueue.traceparent().to_string(),
        "tracestate": 7,
    }))
    .await;

    let event = logs.expect_one(
        nest_rs_queue::TARGET,
        "job envelope carries keys this consumer cannot use",
    );
    assert_eq!(event.field("unusable").as_deref(), Some("tracestate"));
    assert!(
        event
            .field("hint")
            .is_some_and(|hint| hint.contains("without the vendor state")),
        "{event:#?}"
    );
}

/// Two attempts at `value` the way a backend declaring `DelayedPush` runs them:
/// the first on the stored value, the second on the record the first re-filed —
/// each a delivery of its own, as Redis makes them.
async fn two_refiled_attempts(
    value: serde_json::Value,
) -> (nest_rs_testing::LogCapture, serde_json::Value) {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let queue = || QueueName::new("transcode").expect("a valid name");
    let mut first = Delivery::new(&FULL, queue(), value);
    let outcome = consume::attempt(flaky, &mut first, container.clone(), None).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    let refiled = first.retry_envelope().into_json();
    let mut second = Delivery::new(&FULL, queue(), refiled.clone());
    let outcome = consume::attempt(flaky, &mut second, container, None).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    (logs, refiled)
}

#[tokio::test]
async fn a_minted_trace_refiled_for_a_later_attempt_is_never_read_as_the_producers() {
    for (case, value) in [
        ("no envelope", json!({ "file": "x.wav" })),
        (
            "a corrupt traceparent",
            json!({ "v": WIRE_FORMAT_VERSION, "payload": { "file": "x.wav" }, "traceparent": "00-zz" }),
        ),
    ] {
        let (logs, refiled) = two_refiled_attempts(value).await;
        assert_eq!(refiled["trace_minted"], json!(true), "{case}: {refiled}");
        let spans = job_spans(&logs);
        assert_eq!(spans.len(), 2, "{case}: {spans:#?}");
        let (first, second) = (&spans[0], &spans[1]);
        assert_eq!(
            first.field("trace_id"),
            second.field("trace_id"),
            "{case}: one trace per job"
        );
        assert_eq!(
            second.field("parent_span_id"),
            first.field("span_id"),
            "{case}: a later attempt is a child of the first",
        );
        for span in &spans {
            assert_eq!(
                span.field("continued_trace").as_deref(),
                Some("false"),
                "{case}: nothing was continued from the producer: {span:#?}",
            );
        }
    }

    let enqueue = nest_rs_core::Correlation::minted(None);
    let (logs, refiled) = two_refiled_attempts(json!({
        "v": WIRE_FORMAT_VERSION,
        "payload": { "file": "x.wav" },
        "traceparent": enqueue.traceparent().to_string(),
    }))
    .await;
    assert!(refiled.get("trace_minted").is_none(), "{refiled}");
    for span in job_spans(&logs) {
        assert_eq!(span.field("continued_trace").as_deref(), Some("true"));
        assert_eq!(
            span.field("parent_span_id"),
            Some(enqueue.span_id().to_string())
        );
    }
}

#[tokio::test]
async fn the_keys_a_delivery_could_not_use_are_said_once_per_job_not_per_attempt() {
    let enqueue = nest_rs_core::Correlation::minted(None);
    let (logs, refiled) = two_refiled_attempts(json!({
        "v": WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "payload": { "file": "x.wav" },
        "traceparent": enqueue.traceparent().to_string(),
        "tracestate": 7,
        "actor_id": 7,
        "unique_key": "a\nb",
    }))
    .await;

    let warned = logs.find(
        nest_rs_queue::TARGET,
        "job envelope carries keys this consumer cannot use",
    );
    assert_eq!(warned.len(), 1, "{warned:#?}");
    assert_eq!(
        warned[0].field("unusable").as_deref(),
        Some("tracestate, actor_id, unique_key")
    );
    for dropped in ["tracestate", "actor_id", "unique_key"] {
        assert!(refiled.get(dropped).is_none(), "`{dropped}`: {refiled}");
    }
    assert_eq!(
        refiled["traceparent"],
        json!(enqueue.traceparent().to_string()),
        "what was usable travels on",
    );
}

/// A W3C `traceparent` a newer release's producer sealed, spelled as this
/// release spells it.
const NEWER_TRACEPARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

/// What a newer release's push stored: an envelope of the next version, under
/// `id`, carrying the producer's trace.
fn sealed_by_a_newer_release(id: &str) -> serde_json::Value {
    let newer = u64::from(ENCRYPTED_WIRE_FORMAT_VERSION) + 1;
    json!({
        "v": newer,
        "id": id,
        "attempt": 3,
        "traceparent": NEWER_TRACEPARENT,
        "payload": { "file": "x.wav" },
    })
}

/// A UUID v7 minted now — a job pushed a moment ago.
fn fresh_job_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// One attempt at `delivery` of the flaky method, which a newer release's job
/// never reaches.
async fn attempt_newer(delivery: &mut Delivery) -> AttemptOutcome {
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    consume::attempt(method("FlakyProcessor::flaky"), delivery, container, None).await
}

#[tokio::test]
async fn a_newer_releases_job_carrying_a_key_this_release_never_wrote_is_handed_back() {
    let id = fresh_job_id();
    let mut stored = sealed_by_a_newer_release(&id);
    stored["priority"] = json!(5);
    let mut delivery = Delivery::new(
        &FULL,
        QueueName::new("transcode").expect("a valid name"),
        stored.clone(),
    );
    assert_eq!(delivery.id().to_string(), id, "its id is read");
    let runs = FLAKY_RUNS.load(Ordering::SeqCst);
    let outcome = attempt_newer(&mut delivery).await;
    assert!(
        matches!(outcome, AttemptOutcome::Defer { .. }),
        "handed back unread: {outcome:?}"
    );
    assert_eq!(FLAKY_RUNS.load(Ordering::SeqCst), runs, "nothing ran");
    assert_eq!(delivery.retry_envelope().into_json(), stored, "as stored");
}

#[tokio::test]
async fn a_job_a_newer_release_sealed_is_handed_back_unread_within_the_patience() {
    let logs = nest_rs_testing::LogCapture::install();
    let stored = sealed_by_a_newer_release(JOB_ID);
    let mut delivery = Delivery::new(
        &FULL,
        QueueName::new("transcode").expect("a valid name"),
        stored.clone(),
    )
    .with_deferred_for(Duration::from_secs(60 * 60));
    assert_eq!(
        delivery.id().to_string(),
        JOB_ID,
        "the id the push returned finds the job"
    );

    let runs = FLAKY_RUNS.load(Ordering::SeqCst);
    for _ in 1..=2 {
        let outcome = attempt_newer(&mut delivery).await;
        let AttemptOutcome::Defer { after } = outcome else {
            panic!("a job this release cannot read is handed back: {outcome:?}");
        };
        assert_eq!(after, UNREAD_WAIT);
    }
    assert_eq!(FLAKY_RUNS.load(Ordering::SeqCst), runs, "nothing ran");
    assert_eq!(delivery.attempt(), 1, "no attempt is spent");
    assert_eq!(
        delivery.retry_envelope().into_json(),
        stored,
        "the record goes back as it was stored",
    );

    let warned = logs.expect_one(
        nest_rs_queue::TARGET,
        "job sealed by a newer release handed back unread",
    );
    assert_eq!(warned.level, "warn");
    assert_eq!(warned.field("job_id").as_deref(), Some(JOB_ID));
    assert_eq!(
        warned.field("version"),
        Some((u64::from(ENCRYPTED_WIRE_FORMAT_VERSION) + 1).to_string())
    );
    assert_eq!(
        warned.field("supported"),
        Some(ENCRYPTED_WIRE_FORMAT_VERSION.to_string())
    );
    assert_eq!(warned.field("waited_ms").as_deref(), Some("3600000"));
    assert_eq!(
        warned.field("patience_ms"),
        Some(UNREAD_PATIENCE.as_millis().to_string())
    );
    assert_eq!(
        warned.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736"),
        "the line is filed in the trace the newer producer sealed",
    );
    assert!(
        job_spans(&logs).is_empty(),
        "no attempt ran, so none is reported"
    );
}

#[tokio::test]
async fn a_job_a_newer_release_sealed_is_dead_lettered_once_it_waited_unread_past_the_patience() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut delivery = Delivery::new(
        &FULL,
        QueueName::new("transcode").expect("a valid name"),
        sealed_by_a_newer_release(&fresh_job_id()),
    )
    .with_deferred_for(UNREAD_PATIENCE);

    let runs = FLAKY_RUNS.load(Ordering::SeqCst);
    let outcome = attempt_newer(&mut delivery).await;
    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("past the patience, a newer release's job is dead-lettered: {outcome:?}");
    };
    assert_eq!(FLAKY_RUNS.load(Ordering::SeqCst), runs, "nothing ran");
    assert!(!error.retryable);
    let newer = (u64::from(ENCRYPTED_WIRE_FORMAT_VERSION) + 1).to_string();
    let sentence = error.to_string();
    for named in [
        format!("wire-format version {newer}"),
        format!("(version {ENCRYPTED_WIRE_FORMAT_VERSION})"),
        "kept with the dead letters".to_owned(),
    ] {
        assert!(sentence.contains(&named), "{named:?} in {sentence}");
    }

    let said = logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: a newer release sealed it, and none of its consumers ran it in time",
    );
    assert_eq!(said.level, "error");
    assert_eq!(said.field("version"), Some(newer));
    assert_eq!(
        said.field("waited_ms"),
        Some(UNREAD_PATIENCE.as_millis().to_string())
    );
    assert_eq!(
        said.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    assert!(
        logs.find(
            nest_rs_queue::TARGET,
            "job sealed by a newer release handed back unread"
        )
        .is_empty()
    );
    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_queue::unit::JOB.name(),
    );
    assert_eq!(
        line.field("outcome").as_deref(),
        Some(nest_rs_core::operation_log::ERROR)
    );
    assert_eq!(
        line.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
}

#[tokio::test]
async fn a_newer_release_job_on_a_backend_keeping_no_record_is_aged_from_its_push() {
    let queue = || QueueName::new("transcode").expect("a valid name");
    let mut fresh = Delivery::new(&FULL, queue(), sealed_by_a_newer_release(&fresh_job_id()));
    assert!(matches!(
        attempt_newer(&mut fresh).await,
        AttemptOutcome::Defer { .. }
    ));
    let mut old = Delivery::new(&FULL, queue(), sealed_by_a_newer_release(JOB_ID));
    assert!(matches!(
        attempt_newer(&mut old).await,
        AttemptOutcome::DeadLetter(_)
    ));
}

#[tokio::test]
async fn a_newer_release_job_naming_no_id_is_dead_lettered_at_once() {
    let logs = nest_rs_testing::LogCapture::install();
    let mut stored = sealed_by_a_newer_release("not-a-job-id");
    stored
        .as_object_mut()
        .expect("an envelope")
        .remove("traceparent");
    let mut delivery = Delivery::new(
        &FULL,
        QueueName::new("transcode").expect("a valid name"),
        stored,
    )
    .with_deferred_for(Duration::ZERO);
    let outcome = attempt_newer(&mut delivery).await;
    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("a job no wait can be counted for is dead-lettered: {outcome:?}");
    };
    assert!(error.to_string().contains("names no id"), "{error}");
    let said = logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: a newer release sealed it, and none of its consumers ran it in time",
    );
    assert_eq!(said.field("waited_ms"), None, "no wait was counted");
}

type Handled<'a> = Pin<Box<dyn Future<Output = Result<(), JobError>> + Send + 'a>>;

fn never_runs(_payload: &serde_json::Value, _context: HandlerContext) -> Handled<'_> {
    Box::pin(async { Ok(()) })
}

static NEVER_RUNS: nest_rs_core::Handler = nest_rs_core::__private::declare_handler::<ThrottledHost>(
    nest_rs_core::__private::HandlerDeclaration {
        unit: nest_rs_queue::unit::JOB,
        host_name: "ThrottledHost",
        method: "run",
        address: "throttled",
        posture: nest_rs_core::Posture::System,
        meta: nest_rs_core::__private::MetaLevels::default,
    },
);

/// The site every hand-built entry below declares: discovery reads none of it.
static HAND_BUILT: nest_rs_core::__private::Site = nest_rs_core::__private::declare_site(
    &NEVER_RUNS,
    nest_rs_core::__private::SiteDeclaration {
        layers: nest_rs_core::__private::SiteLayers::default,
        global: nest_rs_core::__private::GlobalLayers::ALL,
        guard_stage: None,
        class_gate: None,
    },
);

struct ThrottledHost;
struct CheckpointHost;
struct FirstClaimant;
struct SecondClaimant;
struct BadlyNamedHost;
struct ZeroWindowHost;
struct SubMillisecondWindowHost;

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "ThrottledHost::run", "throttled",
        ProcessOptions::DEFAULT.with_throttle(Throttle::new(NonZeroU32::MIN, Duration::from_secs(1))),
        TypeId::of::<ThrottledHost>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "CheckpointHost::run", "resumable",
        ProcessOptions::DEFAULT.with_checkpoint(true),
        TypeId::of::<CheckpointHost>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "FirstClaimant::drain", "contested",
        ProcessOptions::DEFAULT,
        TypeId::of::<FirstClaimant>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "SecondClaimant::drain", "contested",
        ProcessOptions::DEFAULT.with_retries(9),
        TypeId::of::<SecondClaimant>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "BadlyNamedHost::run", "nestrs:queue:dead",
        ProcessOptions::DEFAULT,
        TypeId::of::<BadlyNamedHost>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "SubMillisecondWindowHost::run", "half-a-millisecond",
        ProcessOptions::DEFAULT.with_throttle(Throttle::new(NonZeroU32::MIN, Duration::from_micros(500))),
        TypeId::of::<SubMillisecondWindowHost>, &HAND_BUILT, never_runs,
    )
}

nest_rs_core::inventory::submit! {
    nest_rs_queue::__private::process_method(
        module_path!(), "ZeroWindowHost::run", "unwindowed",
        ProcessOptions::DEFAULT.with_throttle(Throttle::new(NonZeroU32::MIN, Duration::ZERO)),
        TypeId::of::<ZeroWindowHost>, &HAND_BUILT, never_runs,
    )
}

/// What discovery answers for an app reaching only `host`, on `backend`.
fn discover_only<H: 'static>(
    backend: &QueueBackend,
) -> anyhow::Result<Vec<&'static ProcessMethod>> {
    consume::discover(&reaching(&[TypeId::of::<H>()]), backend)
}

/// The refusal a backend without `capability` owes a method declaring it, at boot.
fn assert_refused_at_boot<H: 'static>(site: &str, capability: &str) {
    let refusal = discover_only::<H>(&BARE)
        .expect_err("a backend without the capability refuses the declaration at boot")
        .to_string();
    for part in [site, capability, "`bare`"] {
        assert!(
            refusal.contains(part),
            "the refusal names {part}: {refusal}"
        );
    }
    assert!(
        discover_only::<H>(&FULL).is_ok(),
        "a backend declaring the capability serves the method",
    );
}

#[test]
fn throttle_is_refused_at_boot_by_a_backend_without_it() {
    assert_refused_at_boot::<ThrottledHost>("ThrottledHost::run", "throttling");
}

#[test]
fn checkpoint_is_refused_at_boot_by_a_backend_without_it() {
    assert_refused_at_boot::<CheckpointHost>("CheckpointHost::run", "checkpoints");
}

#[test]
fn two_methods_on_one_queue_fail_the_boot_naming_both() {
    let refusal = consume::discover(
        &reaching(&[
            TypeId::of::<FirstClaimant>(),
            TypeId::of::<SecondClaimant>(),
        ]),
        &FULL,
    )
    .expect_err("two claimants on one queue must not boot")
    .to_string();
    for part in ["contested", "FirstClaimant::drain", "SecondClaimant::drain"] {
        assert!(refusal.contains(part), "{refusal}");
    }
}

/// A module attaching from its `register` the method `$name`, on the queue
/// `attached`.
macro_rules! attaching {
    ($module:ident, $name:literal) => {
        struct $module;

        impl Module for $module {
            fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
                builder
            }

            fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
                attach_process_method(
                    builder,
                    process_method(
                        module_path!(),
                        $name,
                        "attached",
                        ProcessOptions::DEFAULT,
                        TypeId::of::<Self>,
                        &HAND_BUILT,
                        never_runs,
                    ),
                )
            }
        }
    };
}

attaching!(FirstAttaching, "FirstAttached::run");
attaching!(SecondAttaching, "SecondAttached::run");

#[nest_rs_core::module(imports = [FirstAttaching])]
struct DrainingModule;

#[nest_rs_core::module(imports = [FirstAttaching, SecondAttaching])]
struct ContestingModule;

#[nest_rs_core::module]
struct IdleModule;

/// What discovery answers for an app booted on `M`.
async fn discovered_by<M: Module>() -> anyhow::Result<Vec<&'static ProcessMethod>> {
    let app = App::builder()
        .module::<M>()
        .build()
        .await
        .expect("the app boots");
    consume::discover(app.container(), &FULL)
}

#[tokio::test]
async fn an_attached_method_is_drained_by_the_app_importing_its_module_alone() {
    let attached = |methods: Vec<&'static ProcessMethod>| {
        methods
            .into_iter()
            .filter(|method| method.queue() == "attached")
            .map(ProcessMethod::name)
            .collect::<Vec<_>>()
    };
    let importing = discovered_by::<DrainingModule>().await.expect("discovered");
    assert_eq!(attached(importing), ["FirstAttached::run"]);
    let neither = discovered_by::<IdleModule>().await.expect("discovered");
    assert!(attached(neither).is_empty());
}

#[tokio::test]
async fn two_attached_methods_on_one_queue_fail_the_boot_naming_both() {
    let refusal = discovered_by::<ContestingModule>()
        .await
        .expect_err("two consumers on one queue must not boot")
        .to_string();
    for part in ["attached", "FirstAttached::run", "SecondAttached::run"] {
        assert!(refusal.contains(part), "{refusal}");
    }
}

#[test]
fn an_entry_draining_a_name_outside_the_rule_fails_the_boot() {
    let refusal = discover_only::<BadlyNamedHost>(&FULL)
        .expect_err("a hand-built entry reaches the boot unchecked, and the boot checks it")
        .to_string();
    assert!(
        refusal.contains("BadlyNamedHost::run") && refusal.contains("nestrs:queue:dead"),
        "{refusal}",
    );
}

#[test]
fn an_entry_with_a_throttle_window_under_a_millisecond_fails_the_boot() {
    for (site, refusal) in [
        (
            "ZeroWindowHost::run",
            discover_only::<ZeroWindowHost>(&FULL),
        ),
        (
            "SubMillisecondWindowHost::run",
            discover_only::<SubMillisecondWindowHost>(&FULL),
        ),
    ] {
        let refusal = refusal
            .expect_err("a window under a millisecond limits nothing")
            .to_string();
        assert!(
            refusal.contains(site) && refusal.contains("under a millisecond"),
            "{refusal}",
        );
    }
}

#[test]
fn a_method_another_app_owns_is_not_this_apps_to_refuse() {
    // Every entry above is linked into this binary; none is reachable here, so
    // none of their refusals is this app's.
    let methods =
        consume::discover(&reaching(&[]), &BARE).expect("nothing reachable, nothing refused");
    assert!(methods.is_empty());
}

#[tokio::test]
async fn an_attempt_is_named_for_its_queue() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = transcode_delivery("named.wav");

    consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut delivery,
        container,
        None,
    )
    .await;

    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert_eq!(
        span.field("otel.name").as_deref(),
        Some("process transcode")
    );
    assert_eq!(
        span.field("messaging.destination.name").as_deref(),
        Some("transcode"),
    );
}

#[tokio::test]
async fn an_undeliverable_record_is_one_unit_of_work_the_port_reports() {
    let logs = nest_rs_testing::LogCapture::install();

    let error = consume::refuse(
        &BARE,
        &QueueName::new("reports").expect("a queue name"),
        Some("backend-9"),
        JobError::abort("the stored entry is not one a producer files"),
    )
    .await;

    assert!(!error.retryable);
    let event = logs.expect_one(nest_rs_queue::TARGET, "job dead-lettered: undeliverable");
    assert_eq!(event.level, "error");
    assert_eq!(event.field("queue").as_deref(), Some("reports"));
    assert_eq!(
        event.field("job_id"),
        None,
        "a record not read that far names no job"
    );
    assert_eq!(event.field("backend_id").as_deref(), Some("backend-9"));
    assert!(
        event
            .field("error")
            .is_some_and(|error| error.contains("not one a producer files")),
        "{event:?}"
    );
    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_queue::unit::JOB.name(),
    );
    assert_eq!(
        line.field("outcome").as_deref(),
        Some(nest_rs_core::operation_log::ERROR)
    );
    assert!(line.trace_id.is_some(), "the line carries its unit's trace");
    logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
}

#[tokio::test]
async fn the_job_id_is_the_envelopes_and_the_backends_own_id_rides_beside_it() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(TranscodeProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "id": JOB_ID, "payload": { "file": "id.wav" } }),
    )
    .with_backend_id("1767225600000-0");
    assert_eq!(delivery.id().to_string(), JOB_ID);

    let outcome = consume::attempt(
        method("TranscodeProcessor::transcode"),
        &mut delivery,
        container,
        None,
    )
    .await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");

    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert_eq!(span.field("messaging.message.id").as_deref(), Some(JOB_ID));
    assert_eq!(span.field("backend_id").as_deref(), Some("1767225600000-0"));
    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_queue::unit::JOB.name(),
    );
    assert_eq!(line.field("job_id").as_deref(), Some(JOB_ID));
    assert_eq!(line.field("backend_id").as_deref(), Some("1767225600000-0"));
}

#[tokio::test]
async fn a_record_naming_no_job_id_runs_under_one_minted_for_its_delivery() {
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = transcode_delivery("x.wav");
    let minted = delivery.id().clone();
    assert!(
        JobId::parse(&minted.to_string()).is_ok(),
        "a v7, as a push mints"
    );

    let outcome = consume::attempt(
        method("FlakyProcessor::flaky"),
        &mut delivery,
        container,
        None,
    )
    .await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    assert_eq!(delivery.id(), &minted);
    assert_eq!(delivery.retry_envelope().id(), &minted);
}

#[tokio::test]
async fn a_retry_says_how_long_to_wait_before_the_next_attempt() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let mut delivery = transcode_delivery("x.wav");

    let mut waits = Vec::new();
    for _ in 1..=2 {
        let AttemptOutcome::Retry { after } =
            consume::attempt(flaky, &mut delivery, container.clone(), None).await
        else {
            panic!("the budget holds two retries");
        };
        waits.push(after);
    }
    assert!(
        waits[0] >= Duration::from_millis(800) && waits[0] <= Duration::from_millis(1200),
        "one second after the first failure, jittered: {waits:?}"
    );
    assert!(
        waits[1] >= Duration::from_millis(1600) && waits[1] <= Duration::from_millis(2400),
        "twice that after the second: {waits:?}"
    );
    let warned = logs.find(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    assert_eq!(
        warned[0].field("retry_after_ms"),
        Some(waits[0].as_millis().to_string()),
        "{warned:#?}"
    );
}

#[tokio::test]
async fn an_envelope_re_filed_for_a_later_attempt_spends_the_budget_from_there() {
    let logs = nest_rs_testing::LogCapture::install();
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({
            "v": WIRE_FORMAT_VERSION,
            "id": JOB_ID,
            "attempt": 3,
            "payload": { "file": "x.wav" },
        }),
    );
    assert_eq!(delivery.attempt(), 3);

    let outcome = consume::attempt(
        method("FlakyProcessor::flaky"),
        &mut delivery,
        container,
        None,
    )
    .await;
    assert!(
        matches!(outcome, AttemptOutcome::DeadLetter(_)),
        "{outcome:?}"
    );
    let spent = logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: retry budget spent",
    );
    assert_eq!(spent.field("attempts").as_deref(), Some("3"));
    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert_eq!(span.field("attempt").as_deref(), Some("3"));
}

#[tokio::test]
async fn the_record_re_filed_after_a_retry_is_delivered_as_the_next_attempt() {
    let logs = nest_rs_testing::LogCapture::install();
    let enqueue = nest_rs_core::Correlation::minted(None);
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let mut first = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        json!({
            "v": WIRE_FORMAT_VERSION,
            "id": JOB_ID,
            "attempt": 1,
            "payload": { "file": "x.wav" },
            "traceparent": enqueue.traceparent().to_string(),
        }),
    );
    let outcome = consume::attempt(flaky, &mut first, container.clone(), None).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );

    let re_filed = first.retry_envelope();
    assert_eq!(re_filed.id().to_string(), JOB_ID);
    let mut second = Delivery::new(
        &BARE,
        QueueName::new("transcode").expect("a valid name"),
        re_filed.into_json(),
    );
    assert_eq!(second.attempt(), 2);
    assert_eq!(second.id().to_string(), JOB_ID);
    consume::attempt(flaky, &mut second, container, None).await;

    let spans = job_spans(&logs);
    assert_eq!(spans.len(), 2, "{spans:#?}");
    assert_eq!(spans[1].field("attempt").as_deref(), Some("2"));
    for span in &spans {
        assert_eq!(
            span.field("parent_span_id"),
            Some(enqueue.span_id().to_string()),
            "each attempt is a child of the enqueue, re-filed or not",
        );
    }
}

// --- what crosses with a job: the tenant it runs for, the baggage it carries on ---

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct RelayCommand {
    hop: u32,
}

#[queue(name = "relay", job = RelayCommand)]
struct RelayQueue;

#[queue(name = "relayed", job = RelayCommand)]
struct RelayedQueue;

/// The tenant each relay ran for. Process-wide, and nextest runs each test in
/// a process of its own.
static RELAYED_FOR: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());

/// Pushes the next hop of every job it runs, as a handler enqueueing follow-up
/// work does.
struct RelayProcessor {
    jobs: nest_rs_queue::Jobs,
}

// Hand-provided: no decorator built this type to state its residency.
impl nest_rs_core::ProviderResidency for RelayProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl RelayProcessor {
    #[process(queue = RelayQueue, retries = 0)]
    async fn relay(&self, job: RelayCommand) -> anyhow::Result<()> {
        RELAYED_FOR
            .lock()
            .expect("lock")
            .push(nest_rs_core::current_tenant_id());
        self.jobs
            .push(RelayedQueue, RelayCommand { hop: job.hop + 1 })
            .await?;
        Ok(())
    }
}

/// Run one attempt at the relay job `stored` is, and answer what it pushed.
async fn relay(stored: serde_json::Value) -> (AttemptOutcome, Vec<serde_json::Value>) {
    let producer = crate::memory::Memory::new(&crate::memory::PLAIN, Duration::from_secs(30));
    let container = Container::builder()
        .provide(RelayProcessor {
            jobs: nest_rs_queue::Jobs::new(
                std::sync::Arc::new(producer.clone()),
                Default::default(),
            ),
        })
        .build()
        .expect("the container builds");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new("relay").expect("a valid name"),
        stored,
    );
    let outcome = consume::attempt(
        method("RelayProcessor::relay"),
        &mut delivery,
        container,
        None,
    )
    .await;
    (outcome, producer.ready("relayed"))
}

#[tokio::test]
async fn a_job_runs_for_its_tenant_and_carries_it_and_its_baggage_into_what_it_pushes() {
    let (outcome, pushed) = relay(json!({
        "v": WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "payload": { "hop": 1 },
        "tenant_id": "acme",
        "baggage": "region=eu;ttl=60",
    }))
    .await;

    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(
        RELAYED_FOR.lock().expect("lock").as_slice(),
        [Some("acme".to_owned())],
        "the handler runs for the tenant its push was served for",
    );
    assert_eq!(pushed.len(), 1, "{pushed:?}");
    assert_eq!(pushed[0]["payload"], json!({ "hop": 2 }));
    assert_eq!(pushed[0]["tenant_id"], json!("acme"));
    assert_eq!(
        pushed[0]["baggage"],
        json!("region=eu;ttl=60"),
        "propagated as it came, understood or not",
    );
}

#[tokio::test]
async fn a_job_pushed_for_no_tenant_runs_for_none_and_pushes_none() {
    let (outcome, pushed) = relay(json!({
        "v": WIRE_FORMAT_VERSION,
        "payload": { "hop": 1 },
    }))
    .await;

    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(RELAYED_FOR.lock().expect("lock").as_slice(), [None]);
    assert!(pushed[0].get("tenant_id").is_none(), "{pushed:?}");
    assert!(pushed[0].get("baggage").is_none(), "{pushed:?}");
}

#[tokio::test]
async fn a_job_whose_tenant_names_no_tenant_dead_letters_without_running() {
    let logs = nest_rs_testing::LogCapture::install();
    let (outcome, pushed) = relay(json!({
        "v": WIRE_FORMAT_VERSION,
        "payload": { "hop": 1 },
        "tenant_id": "",
    }))
    .await;

    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("a job runs for the tenant it was pushed for or not at all: {outcome:?}");
    };
    assert!(!error.retryable);
    assert!(
        RELAYED_FOR.lock().expect("lock").is_empty(),
        "the handler never ran"
    );
    assert!(pushed.is_empty(), "{pushed:?}");
    let event = logs.expect_one(
        nest_rs_queue::TARGET,
        "job dead-lettered: non-retryable failure",
    );
    assert!(
        event
            .field("error")
            .is_some_and(|error| error.contains("`tenant_id`")),
        "{event:#?}"
    );
}

#[tokio::test]
async fn a_baggage_past_the_limits_is_dropped_once_and_quoted_nowhere() {
    let logs = nest_rs_testing::LogCapture::install();
    let oversized = vec!["leak=SECRET"; 65].join(",");
    let (outcome, pushed) = relay(json!({
        "v": WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "payload": { "hop": 1 },
        "baggage": oversized,
    }))
    .await;

    assert!(
        matches!(outcome, AttemptOutcome::Ok),
        "baggage is advisory: the job still runs: {outcome:?}"
    );
    assert!(pushed[0].get("baggage").is_none(), "{pushed:?}");
    let event = logs.expect_one(
        nest_rs_queue::TARGET,
        "job envelope carries keys this consumer cannot use",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("job_id").as_deref(), Some(JOB_ID));
    assert_eq!(event.field("unusable").as_deref(), Some("baggage"));
    assert!(
        event
            .field("hint")
            .is_some_and(|hint| hint.contains("64 list-members")),
        "{event:#?}"
    );
    assert_never_quoted(&logs, "SECRET");
}

#[queue(name = "answers-unprocessable", job = TranscodeCommand)]
struct UnprocessableAnswerQueue;

#[queue(name = "answers-conflict-in-a-chain", job = TranscodeCommand)]
struct ConflictInAChainQueue;

#[queue(name = "answers-request-timeout", job = TranscodeCommand)]
struct RequestTimeoutQueue;

#[queue(name = "answers-rate-limited", job = TranscodeCommand)]
struct RateLimitedQueue;

#[queue(name = "answers-rate-limited-in-a-chain", job = TranscodeCommand)]
struct RateLimitedInAChainQueue;

#[queue(name = "answers-rate-limited-by-choice", job = TranscodeCommand)]
struct RateLimitedByChoiceQueue;

#[queue(name = "answers-throttled", job = TranscodeCommand)]
struct ThrottledAnswerQueue;

#[queue(name = "answers-past-every-bound", job = TranscodeCommand)]
struct PastEveryBoundAnswerQueue;

#[queue(name = "answers-unavailable", job = TranscodeCommand)]
struct UnavailableAnswerQueue;

#[queue(name = "answers-opaquely", job = TranscodeCommand)]
struct OpaqueAnswerQueue;

#[queue(name = "answers-a-job-error", job = TranscodeCommand)]
struct JobErrorAnswerQueue;

/// A `408`'s code: no framework code names a request that took too long.
const REQUEST_TIMEOUT: nest_rs_core::Code = nest_rs_core::Code::new("REQUEST_TIMEOUT");

/// A domain error that says nothing a client may read.
#[derive(Debug, thiserror::Error)]
#[error("the ledger is unreachable")]
struct LedgerDown;

impl nest_rs_core::ToProblem for LedgerDown {
    fn to_problem(&self) -> Option<nest_rs_core::Problem> {
        None
    }
}

/// A domain error saying the problem it is, as a statement Postgres cancelled
/// says its `503`.
#[derive(Debug, thiserror::Error)]
#[error("the upstream is throttling")]
struct Throttled;

impl nest_rs_core::ToProblem for Throttled {
    fn to_problem(&self) -> Option<nest_rs_core::Problem> {
        Some(rate_limited().with_retry_after(ASKED_SECS))
    }
}

/// What the answers asking a wait ask for.
const ASKED_SECS: u32 = 30;

fn rate_limited() -> nest_rs_core::Problem {
    nest_rs_core::Problem::new(429, nest_rs_core::code::RATE_LIMITED)
}

/// Every answer a `#[process]` method can give its attempt, one per method.
struct AnsweringProcessor;

// Hand-provided: no decorator built this type to state its residency.
impl nest_rs_core::ProviderResidency for AnsweringProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl AnsweringProcessor {
    #[process(queue = UnprocessableAnswerQueue, retries = 3)]
    async fn unprocessable(&self, job: TranscodeCommand) -> Result<(), nest_rs_core::Problem> {
        let _ = job;
        Err(nest_rs_core::Problem::new(
            422,
            nest_rs_core::code::INVALID_ARGUMENT,
        ))
    }

    #[process(queue = ConflictInAChainQueue, retries = 3)]
    async fn conflicting(&self, job: TranscodeCommand) -> anyhow::Result<()> {
        Err(anyhow::Error::new(nest_rs_core::Problem::new(
            409,
            nest_rs_core::code::CONFLICT,
        ))
        .context(format!("importing {}", job.file)))
    }

    #[process(queue = RequestTimeoutQueue, retries = 3)]
    async fn timed_out(&self, job: TranscodeCommand) -> Result<(), nest_rs_core::Problem> {
        let _ = job;
        Err(nest_rs_core::Problem::new(408, REQUEST_TIMEOUT))
    }

    #[process(queue = RateLimitedQueue, retries = 3)]
    async fn rate_limited(&self, job: TranscodeCommand) -> Result<(), nest_rs_core::Problem> {
        let _ = job;
        Err(rate_limited().with_retry_after(ASKED_SECS))
    }

    #[process(queue = RateLimitedInAChainQueue, retries = 3)]
    async fn rate_limited_in_a_chain(&self, job: TranscodeCommand) -> anyhow::Result<()> {
        Err(
            anyhow::Error::new(rate_limited().with_retry_after(ASKED_SECS))
                .context(format!("importing {}", job.file)),
        )
    }

    #[process(queue = RateLimitedByChoiceQueue, retries = 3)]
    async fn rate_limited_by_choice(&self, job: TranscodeCommand) -> Result<(), JobError> {
        let _ = job;
        Err(JobError::retry(rate_limited().with_retry_after(ASKED_SECS)))
    }

    #[process(queue = ThrottledAnswerQueue, retries = 3)]
    async fn throttled(&self, job: TranscodeCommand) -> Result<(), Throttled> {
        let _ = job;
        Err(Throttled)
    }

    #[process(queue = PastEveryBoundAnswerQueue, retries = 3)]
    async fn past_every_bound(&self, job: TranscodeCommand) -> Result<(), nest_rs_core::Problem> {
        let _ = job;
        Err(rate_limited().with_retry_after(u32::MAX))
    }

    #[process(queue = UnavailableAnswerQueue, retries = 3)]
    async fn unavailable(&self, job: TranscodeCommand) -> Result<(), nest_rs_core::Problem> {
        let _ = job;
        Err(nest_rs_core::Problem::new(
            503,
            nest_rs_core::code::UNAVAILABLE,
        ))
    }

    #[process(queue = OpaqueAnswerQueue, retries = 3)]
    async fn opaque(&self, job: TranscodeCommand) -> Result<(), LedgerDown> {
        let _ = job;
        Err(LedgerDown)
    }

    #[process(queue = JobErrorAnswerQueue, retries = 3)]
    async fn deliberate(&self, job: TranscodeCommand) -> Result<(), JobError> {
        let _ = job;
        Err(JobError::abort("the clip was withdrawn"))
    }
}

/// What the first attempt of `name`, draining `queue`, comes to.
async fn first_answer(name: &str, queue: &'static str) -> AttemptOutcome {
    let container = Container::builder()
        .provide(AnsweringProcessor)
        .build()
        .expect("the container builds");
    let mut delivery = Delivery::new(
        &BARE,
        QueueName::new(queue).expect("a valid name"),
        json!({ "v": WIRE_FORMAT_VERSION, "payload": { "file": "a.wav" } }),
    );
    consume::attempt(method(name), &mut delivery, container, None).await
}

#[tokio::test]
async fn a_method_answering_a_client_error_dead_letters_its_job_at_the_first_attempt() {
    for (name, queue) in [
        ("AnsweringProcessor::unprocessable", "answers-unprocessable"),
        (
            "AnsweringProcessor::conflicting",
            "answers-conflict-in-a-chain",
        ),
    ] {
        let outcome = first_answer(name, queue).await;
        let AttemptOutcome::DeadLetter(error) = outcome else {
            panic!("{name}: a 4xx is the client's error, which no retry clears: {outcome:?}");
        };
        assert!(!error.retryable, "{name}");
    }
}

#[tokio::test]
async fn a_method_answering_a_problem_another_attempt_may_clear_retries_its_job() {
    for (name, queue) in [
        ("AnsweringProcessor::timed_out", "answers-request-timeout"),
        ("AnsweringProcessor::rate_limited", "answers-rate-limited"),
        ("AnsweringProcessor::unavailable", "answers-unavailable"),
        ("AnsweringProcessor::opaque", "answers-opaquely"),
    ] {
        let outcome = first_answer(name, queue).await;
        assert!(
            matches!(outcome, AttemptOutcome::Retry { .. }),
            "{name}: 408, 429, a 5xx and a problem withheld invite a repeat: {outcome:?}",
        );
    }
}

/// The wait a retrying `outcome` holds its next attempt back for.
fn waited(outcome: AttemptOutcome) -> Duration {
    let AttemptOutcome::Retry { after } = outcome else {
        panic!("a problem another attempt may clear retries: {outcome:?}");
    };
    after
}

#[tokio::test]
async fn a_problem_asking_a_wait_holds_the_next_attempt_back_however_the_method_says_it() {
    for (name, queue) in [
        ("AnsweringProcessor::rate_limited", "answers-rate-limited"),
        (
            "AnsweringProcessor::rate_limited_in_a_chain",
            "answers-rate-limited-in-a-chain",
        ),
        (
            "AnsweringProcessor::rate_limited_by_choice",
            "answers-rate-limited-by-choice",
        ),
        ("AnsweringProcessor::throttled", "answers-throttled"),
    ] {
        let waited = waited(first_answer(name, queue).await);
        assert!(
            honours(waited, Duration::from_secs(ASKED_SECS.into())),
            "{name}: {waited:?}",
        );
    }
}

#[tokio::test]
async fn a_wait_asked_past_every_bound_holds_the_next_attempt_back_for_an_hour() {
    let outcome = first_answer(
        "AnsweringProcessor::past_every_bound",
        "answers-past-every-bound",
    )
    .await;
    let waited = waited(outcome);
    assert!(honours(waited, Duration::from_secs(60 * 60)), "{waited:?}");
}

#[tokio::test]
async fn a_problem_asking_no_wait_keeps_the_backoff_of_its_job() {
    let outcome = first_answer("AnsweringProcessor::unavailable", "answers-unavailable").await;
    let waited = waited(outcome);
    assert!(
        waited >= Duration::from_millis(800) && waited <= Duration::from_millis(1200),
        "the first attempt's wait, within its jitter: {waited:?}",
    );
}

#[tokio::test]
async fn the_line_reporting_a_failure_says_the_wait_it_chose_and_the_one_asked() {
    let logs = nest_rs_testing::LogCapture::install();
    first_answer(
        "AnsweringProcessor::past_every_bound",
        "answers-past-every-bound",
    )
    .await;
    let line = logs.expect_one(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    let chosen = line
        .field("retry_after_ms")
        .and_then(|millis| millis.parse::<u64>().ok())
        .map(Duration::from_millis)
        .expect("the wait chosen, in milliseconds");
    assert!(honours(chosen, Duration::from_secs(60 * 60)), "{chosen:?}");
    assert_eq!(
        line.field("retry_after_asked_ms").as_deref(),
        Some("4294967295000"),
    );
}

#[tokio::test]
async fn a_method_answering_a_job_error_keeps_its_disposition() {
    let outcome = first_answer("AnsweringProcessor::deliberate", "answers-a-job-error").await;
    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("an abort the method chose is never retried: {outcome:?}");
    };
    assert_eq!(error.to_string(), "the clip was withdrawn");
}

/// Every field a job's duration is keyed by is one a failed attempt's span
/// fills: one it never filled would key every duration without it.
#[tokio::test]
async fn every_field_a_jobs_duration_is_keyed_by_is_one_its_span_fills() {
    let logs = two_attempts(json!({ "file": "x.wav" })).await;

    for span in job_spans(&logs) {
        assert_eq!(
            span.duration_keys_left_empty(&nest_rs_queue::unit::JOB),
            Some(vec![]),
            "{:?}",
            span.fields,
        );
    }
}

/// An attempt its handler failed says why on its span, in the words its
/// failure line says it.
#[tokio::test]
async fn a_failed_attempts_span_describes_its_status_as_its_line_says_the_failure() {
    let container = Container::builder()
        .provide(FlakyProcessor)
        .build()
        .expect("the container builds");
    let flaky = method("FlakyProcessor::flaky");
    let mut delivery = transcode_delivery("x.wav");
    let logs = nest_rs_testing::LogCapture::install();

    consume::attempt(flaky, &mut delivery, container, None).await;

    let line = logs.expect_one(
        nest_rs_queue::TARGET,
        "job failed; will retry within the budget",
    );
    let span = logs.expect_span(nest_rs_queue::TARGET, nest_rs_queue::unit::JOB.name());
    assert_eq!(span.field("otel.status_description"), line.field("error"));
}
