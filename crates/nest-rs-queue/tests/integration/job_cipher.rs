//! Covers `src/job_cipher.rs` — an encrypted job through an attempt: read with
//! the key it names, refused anywhere but its place, handed back under a key this
//! process does not hold, its checkpoint kept as its payload is — and what a
//! method draining a queue declared `encrypted` is refused and says.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use std::any::TypeId;

use nest_rs_core::{Container, Secret, async_trait};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_queue::__private::{CHECKPOINT, PAYLOAD};
use nest_rs_queue::{
    Checkpoint, CheckpointStore, ENCRYPTED_WIRE_FORMAT_VERSION, NEWER_RELEASE_PATIENCE,
    NEWER_RELEASE_WAIT, QueueError, QueueName, TARGET, WIRE_FORMAT_VERSION, processor, queue,
};
use nest_rs_testing::LogCapture;
use serde_json::{Value, json};

use crate::{FULL, TranscodeCommand, method};

const JOB_ID: &str = "01890a5d-ac96-774b-bcce-b302099a8057";
const TRACEPARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

/// What another implementation wrote of `{"file":"song.wav"}`, for the job
/// `JOB_ID` of queue `exports`, no tenant, under the key `[7; 32]`.
const FROM_NODE: &str = "v1.4bb06f8e4e3a7715.AgICAgICAgICAgICAQEBAQEBAQEBAQEBdJptGDX7Fq1M3_iBu89AuNjEhTkeiZo0olRflQPMsugy7xs";

#[queue(name = "exports", job = TranscodeCommand)]
struct ExportsQueue;

#[queue(name = "encrypted-imports", job = TranscodeCommand)]
struct EncryptedImportsQueue;

/// What each attempt ran on.
static EXPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Where each import started, as its checkpoint said.
static RESUMED_AT: Mutex<Vec<u32>> = Mutex::new(Vec::new());

struct ExportsProcessor;

impl nest_rs_core::ProviderResidency for ExportsProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl ExportsProcessor {
    #[process(queue = ExportsQueue, retries = 1)]
    async fn export(&self, job: TranscodeCommand) -> anyhow::Result<()> {
        EXPORTED.lock().expect("lock").push(job.file.clone());
        anyhow::ensure!(job.file != "flaky", "the export stopped halfway");
        Ok(())
    }

    #[process(queue = EncryptedImportsQueue, retries = 1, transactional = false)]
    async fn import(
        &self,
        _job: TranscodeCommand,
        mut checkpoint: Checkpoint<u32>,
    ) -> anyhow::Result<()> {
        let start = checkpoint.get().copied().unwrap_or(0);
        RESUMED_AT.lock().expect("lock").push(start);
        if start == 0 {
            checkpoint.save(5).await?;
            anyhow::bail!("the import stopped halfway");
        }
        Ok(())
    }
}

fn key(byte: u8) -> EncryptionKey {
    EncryptionKey::new([byte; 32])
}

/// The ring encrypting under `current`, still reading `previous`.
fn ring(current: Option<u8>, previous: &[u8]) -> EncryptionConfig {
    EncryptionConfig {
        key: current.map(key),
        previous_keys: previous.iter().copied().map(key).collect(),
    }
}

fn container(ring: EncryptionConfig) -> Container {
    Container::builder()
        .provide(ExportsProcessor)
        .provide(ring)
        .build()
        .expect("the container builds")
}

fn record(payload: Value) -> Value {
    json!({
        "v": ENCRYPTED_WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "attempt": 1,
        "payload": payload,
        "traceparent": TRACEPARENT,
    })
}

/// `file`'s payload as a push on `queue` stores it for the job `id` of `tenant`,
/// under `byte`'s key.
fn encrypted(byte: u8, queue: &str, id: &str, tenant: &str, file: &str) -> Value {
    Encrypter::new(&ring(Some(byte), &[]))
        .encrypt(PAYLOAD, &[&queue, &id, &tenant], &json!({ "file": file }))
        .map(Value::String)
        .expect("encrypted")
}

fn delivery(queue: &str, record: Value) -> Delivery {
    Delivery::new(
        &FULL,
        QueueName::new(queue.to_owned()).expect("a valid name"),
        record,
    )
}

async fn export(delivery: &mut Delivery, ring: EncryptionConfig) -> AttemptOutcome {
    let method = method("ExportsProcessor::export");
    consume::attempt(method, delivery, container(ring), None).await
}

fn exported() -> Vec<String> {
    EXPORTED.lock().expect("lock").clone()
}

/// The dead letter `outcome` is, said whole.
fn dead_letter(outcome: AttemptOutcome) -> String {
    let AttemptOutcome::DeadLetter(error) = outcome else {
        panic!("dead-lettered at once: {outcome:?}");
    };
    assert!(!error.retryable);
    nest_rs_testing::printed(&error)
}

#[tokio::test]
async fn a_job_another_implementation_encrypted_runs_with_its_payload() {
    let mut delivery = delivery("exports", record(json!(FROM_NODE)));
    let outcome = export(&mut delivery, ring(Some(7), &[])).await;
    assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    assert_eq!(exported(), ["song.wav"]);
}

#[tokio::test]
async fn a_job_runs_whether_the_key_it_names_is_current_or_previous() {
    for ring in [ring(Some(1), &[]), ring(Some(2), &[1]), ring(None, &[1])] {
        let stored = record(encrypted(1, "exports", JOB_ID, "", "a.wav"));
        let outcome = export(&mut delivery("exports", stored), ring).await;
        assert!(matches!(outcome, AttemptOutcome::Ok), "{outcome:?}");
    }
    assert_eq!(exported(), ["a.wav"; 3]);
}

#[tokio::test]
async fn a_payload_filed_under_another_queue_job_or_tenant_dead_letters_at_once() {
    let for_tenant = |tenant: &str, file: &str| {
        let mut stored = record(encrypted(1, "exports", JOB_ID, "acme", file));
        stored["tenant_id"] = json!(tenant);
        stored
    };
    let mut in_its_place = delivery("exports", for_tenant("acme", "a.wav"));
    let ran = export(&mut in_its_place, ring(Some(1), &[])).await;
    assert!(matches!(ran, AttemptOutcome::Ok), "{ran:?}");

    let other = "01890a5d-ac96-774b-bcce-b302099a8058";
    for stored in [
        record(encrypted(1, "imports", JOB_ID, "", "marked")),
        record(encrypted(1, "exports", other, "", "marked")),
        record(encrypted(1, "exports", JOB_ID, "acme", "marked")),
        for_tenant("globex", "marked"),
    ] {
        let said = dead_letter(export(&mut delivery("exports", stored), ring(Some(1), &[])).await);
        assert!(said.contains("queue `exports`"), "{said}");
        assert!(said.contains("the value does not decrypt"), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }
    assert_eq!(exported(), ["a.wav"], "nothing else ran");
}

#[tokio::test]
async fn a_record_that_says_it_is_encrypted_and_is_not_dead_letters_unquoted() {
    let logs = LogCapture::install();
    for payload in [
        json!({ "file": "marked" }),
        json!("marked"),
        json!("v1.marked.AAAA"),
        json!(format!("v2.{}.marked", key(1).id())),
    ] {
        let mut delivery = delivery("exports", record(payload));
        let said = dead_letter(export(&mut delivery, ring(Some(1), &[])).await);
        assert!(said.contains("holds no encrypted value"), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }
    assert!(exported().is_empty(), "nothing ran");
    let lines = format!("{:?}", logs.events());
    assert!(!lines.contains("marked"), "{lines}");
}

#[tokio::test]
async fn a_job_under_a_key_not_held_is_handed_back_unread_as_stored() {
    let logs = LogCapture::install();
    let stored = record(encrypted(1, "exports", JOB_ID, "", "a.wav"));
    let mut waiting = delivery("exports", stored.clone()).with_deferred_for(Duration::ZERO);
    for _ in 1..=2 {
        let outcome = export(&mut waiting, ring(Some(2), &[3])).await;
        let AttemptOutcome::Defer { after } = outcome else {
            panic!("handed back: {outcome:?}");
        };
        assert_eq!(after, NEWER_RELEASE_WAIT);
    }
    assert!(exported().is_empty(), "nothing ran");
    assert_eq!(waiting.attempt(), 1, "no attempt is spent");
    assert_eq!(waiting.retry_envelope().into_json(), stored);

    let said = "job encrypted with a key this process does not hold handed back unread";
    let warned = logs.expect_one(TARGET, said);
    assert_eq!(warned.level, "warn");
    assert_eq!(warned.field("queue").as_deref(), Some("exports"));
    assert_eq!(warned.field("job_id").as_deref(), Some(JOB_ID));
    assert_eq!(warned.field("key_id").as_deref(), Some(key(1).id()));
    assert_eq!(
        warned.field("held_key_ids"),
        Some(format!("{}, {}", key(2).id(), key(3).id()))
    );
    assert_eq!(warned.field("retry_after_ms").as_deref(), Some("60000"));
    assert_eq!(warned.field("waited_ms").as_deref(), Some("0"));
    let hint = warned.field("hint").unwrap_or_default();
    assert!(hint.contains("NESTRS_ENCRYPTION__PREVIOUS_KEYS"), "{hint}");
    assert_eq!(
        warned.trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736"),
        "filed in the job's trace",
    );
}

#[tokio::test]
async fn a_job_under_a_key_none_held_in_time_is_dead_lettered_naming_it() {
    let logs = LogCapture::install();
    let stored = record(encrypted(1, "exports", JOB_ID, "", "a.wav"));
    let mut waited = delivery("exports", stored).with_deferred_for(NEWER_RELEASE_PATIENCE);
    let said = dead_letter(export(&mut waited, EncryptionConfig::default()).await);
    assert!(said.contains(key(1).id()), "{said}");
    assert!(said.contains("kept with the dead letters"), "{said}");
    assert!(exported().is_empty(), "nothing ran");

    let line = "job dead-lettered: it is encrypted with a key none of its consumers held in time";
    let event = logs.expect_one(TARGET, line);
    assert_eq!(event.level, "error");
    assert_eq!(event.field("key_id").as_deref(), Some(key(1).id()));
    assert_eq!(event.field("held_key_ids"), None, "it holds none");
}

#[tokio::test]
async fn a_job_under_a_key_not_held_naming_no_id_is_dead_lettered_saying_it_waited_nothing() {
    let logs = LogCapture::install();
    let mut stored = record(encrypted(1, "exports", JOB_ID, "", "a.wav"));
    stored["id"] = json!("not-a-job-id");
    let mut unnamed = delivery("exports", stored).with_deferred_for(Duration::ZERO);
    let said = dead_letter(export(&mut unnamed, ring(Some(2), &[])).await);
    assert!(said.contains(key(1).id()), "{said}");
    assert!(said.contains("names no id"), "{said}");
    assert!(!said.contains("waited unread"), "{said}");
    assert!(!said.contains("not-a-job-id"), "{said}");

    let line = "job dead-lettered: it is encrypted with a key none of its consumers held in time";
    let event = logs.expect_one(TARGET, line);
    assert_eq!(event.field("waited_ms"), None, "no wait was counted");
}

#[tokio::test]
async fn a_retry_files_the_same_text_again_with_the_next_attempts_number() {
    let mut stored = record(encrypted(1, "exports", JOB_ID, "", "flaky"));
    let mut retried = delivery("exports", stored.clone());
    let outcome = export(&mut retried, ring(Some(2), &[1])).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    stored["attempt"] = json!(2);
    assert_eq!(retried.retry_envelope().into_json(), stored);
}

/// A backend's store, in memory.
#[derive(Default)]
struct MemoryStore(Mutex<Option<Value>>);

#[async_trait]
impl CheckpointStore for MemoryStore {
    async fn load(&self) -> Result<Option<Value>, QueueError> {
        Ok(self.0.lock().expect("lock").clone())
    }

    async fn save(&self, state: Value) -> Result<(), QueueError> {
        *self.0.lock().expect("lock") = Some(state);
        Ok(())
    }
}

async fn import(store: &Arc<MemoryStore>, ring: EncryptionConfig) -> AttemptOutcome {
    let queue = "encrypted-imports";
    let stored = record(encrypted(1, queue, JOB_ID, "", "a.csv"));
    let mut delivery = delivery(queue, stored).with_checkpoint(store.clone());
    let method = method("ExportsProcessor::import");
    consume::attempt(method, &mut delivery, container(ring), None).await
}

#[tokio::test]
async fn an_encrypted_jobs_checkpoint_is_kept_under_its_payloads_key() {
    let store = Arc::new(MemoryStore::default());
    // The ring has rotated since the push: the state follows the job, so
    // whoever opened the one reads the other.
    let first = import(&store, ring(Some(2), &[1])).await;
    assert!(matches!(first, AttemptOutcome::Retry { .. }), "{first:?}");
    let saved = store.0.lock().expect("lock").clone().expect("saved");
    let saved = saved.as_str().expect("a text");
    let read: u32 = Encrypter::new(&ring(None, &[1]))
        .decrypt(CHECKPOINT, &[&"encrypted-imports", &JOB_ID, &""], saved)
        .expect("under the payload's key");
    assert_eq!(read, 5);

    let second = import(&store, ring(Some(1), &[])).await;
    assert!(matches!(second, AttemptOutcome::Ok), "{second:?}");
    assert_eq!(RESUMED_AT.lock().expect("lock").as_slice(), &[0, 5]);
}

#[tokio::test]
async fn a_checkpoint_that_does_not_decrypt_dead_letters_at_once() {
    for saved in [json!(5), json!("marked")] {
        let store = Arc::new(MemoryStore(Mutex::new(Some(saved))));
        let said = dead_letter(import(&store, ring(Some(1), &[])).await);
        assert!(said.contains("does not decrypt"), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }
    assert!(RESUMED_AT.lock().expect("lock").is_empty(), "nothing ran");
}

#[queue(name = "payslips", job = TranscodeCommand, encrypted)]
struct PayslipsQueue;

#[queue(name = "statements", job = TranscodeCommand, encrypted)]
struct StatementsQueue;

struct PayrollProcessor;

impl nest_rs_core::ProviderResidency for PayrollProcessor {
    const SINGLETON: bool = true;
}

#[processor]
impl PayrollProcessor {
    #[process(queue = PayslipsQueue, retries = 1)]
    async fn issue(&self, job: TranscodeCommand) -> anyhow::Result<()> {
        EXPORTED.lock().expect("lock").push(job.file.clone());
        anyhow::ensure!(job.file != "flaky", "the export stopped halfway");
        Ok(())
    }

    /// Resumes from a cursor its provider asks to keep secret.
    #[process(queue = StatementsQueue, retries = 1, transactional = false)]
    async fn state(
        &self,
        _job: TranscodeCommand,
        mut checkpoint: Checkpoint<Secret<String>>,
    ) -> anyhow::Result<()> {
        if let Some(cursor) = checkpoint.get() {
            EXPORTED
                .lock()
                .expect("lock")
                .push(cursor.expose_secret().clone());
            return Ok(());
        }
        checkpoint.save(Secret::new("marked".to_owned())).await?;
        anyhow::bail!("the statement stopped halfway")
    }
}

fn payroll(ring: EncryptionConfig) -> Container {
    Container::builder()
        .provide(PayrollProcessor)
        .provide(ring)
        .provide(nest_rs_core::__private::reachable_providers([
            TypeId::of::<PayrollProcessor>(),
        ]))
        .build()
        .expect("the container builds")
}

#[test]
fn every_method_draining_an_encrypted_queue_with_no_key_is_named_at_boot() {
    for ring in [EncryptionConfig::default(), ring(None, &[1])] {
        let refused = consume::discover(&payroll(ring), &crate::BARE)
            .expect_err("no key to encrypt under")
            .to_string();
        for part in [
            "`PayrollProcessor::issue` drains queue `payslips`, whose payloads are encrypted",
            "`PayrollProcessor::state` drains queue `statements`, whose payloads are encrypted",
            "NESTRS_ENCRYPTION__KEY",
            "checkpoints",
        ] {
            assert!(refused.contains(part), "{part}: {refused}");
        }
    }
    let logs = LogCapture::install();
    consume::discover(&payroll(ring(Some(1), &[])), &FULL).expect("a key is held");
    let mounted = logs.find(TARGET, "mounted");
    assert_eq!(mounted.len(), 2);
    for line in mounted {
        assert_eq!(line.field("encrypted").as_deref(), Some("true"));
    }
}

fn in_clear(file: &str) -> Value {
    json!({
        "v": WIRE_FORMAT_VERSION,
        "id": JOB_ID,
        "attempt": 1,
        "payload": { "file": file },
        "traceparent": TRACEPARENT,
    })
}

#[tokio::test]
async fn a_job_stored_in_clear_on_an_encrypted_queue_runs_and_says_so_once() {
    let logs = LogCapture::install();
    let issue = method("PayrollProcessor::issue");
    let mut delivery = delivery("payslips", in_clear("flaky"));
    for _ in 1..=2 {
        consume::attempt(issue, &mut delivery, payroll(ring(Some(1), &[])), None).await;
    }
    assert_eq!(exported(), ["flaky"; 2], "it runs, and its retry does");
    let said = logs.expect_one(TARGET, "job stored in clear on an encrypted queue");
    assert_eq!(said.level, "warn");
    assert_eq!(said.field("queue").as_deref(), Some("payslips"));
    assert_eq!(said.field("job_id").as_deref(), Some(JOB_ID));
}

#[tokio::test]
async fn a_secret_in_a_checkpoint_is_kept_whole_encrypted_and_refused_in_clear() {
    let state = method("PayrollProcessor::state");
    let encrypted = record(encrypted(1, "statements", JOB_ID, "", "a.csv"));
    let store = Arc::new(MemoryStore::default());
    let mut kept = delivery("statements", encrypted).with_checkpoint(store.clone());
    for _ in 1..=2 {
        consume::attempt(state, &mut kept, payroll(ring(Some(1), &[])), None).await;
    }
    let saved = store.0.lock().expect("lock").clone().expect("saved");
    assert!(!saved.to_string().contains("marked"), "{saved}");
    assert_eq!(exported(), ["marked"], "the retry reads what was saved");

    let logs = LogCapture::install();
    let store = Arc::new(MemoryStore::default());
    let mut clear = delivery("statements", in_clear("a.csv")).with_checkpoint(store.clone());
    let outcome = consume::attempt(state, &mut clear, payroll(ring(Some(1), &[])), None).await;
    assert!(
        matches!(outcome, AttemptOutcome::Retry { .. }),
        "{outcome:?}"
    );
    assert_eq!(*store.0.lock().expect("lock"), None, "nothing is saved");
    let failed = logs.expect_one(TARGET, "job failed; will retry within the budget");
    let error = failed.field("error").unwrap_or_default();
    assert!(error.contains("the value holds a `Secret`"), "{error}");
}
