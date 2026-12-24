//! Covers `src/push_recorder.rs`: what a handle tells of its pushes, and when —
//! the moment the backend filed them, the commit of the unit keeping them.

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use nest_rs_core::async_trait;
use nest_rs_database::{
    AtomicBlock, Deferred, Executor, HeldTransaction, Holds, Outbox, OutboxError, OutboxKept,
    OutboxRecord,
};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};
use nest_rs_queue::__private::set_push_recorder;
use nest_rs_queue::{
    ENQUEUE_BATCH, Envelope, JobId, JobProducer, Jobs, PushOptions, QueueBackend, QueueError,
    QueueName, queue,
};
use serde_json::{Value, json};

use crate::{BARE, TranscodeCommand, TranscodeQueue};

#[queue(name = "recorded-in-clear", job = TranscodeCommand, encrypted)]
struct EncryptedQueue;

/// A backend accepting its first `batches` calls and refusing the rest.
struct Accepting {
    batches: Mutex<usize>,
}

#[async_trait]
impl JobProducer for Accepting {
    fn backend(&self) -> &'static QueueBackend {
        &BARE
    }

    async fn enqueue(
        &self,
        _queue: &QueueName,
        _envelopes: Vec<Envelope>,
        _options: &PushOptions,
    ) -> Result<(), QueueError> {
        let mut left = self.batches.lock().expect("lock");
        *left = left
            .checked_sub(1)
            .ok_or_else(|| QueueError::backend(std::io::Error::other("the store is full")))?;
        Ok(())
    }
}

/// What the recorder was told: the queue, the job, its payload.
type Told = Arc<Mutex<Vec<(String, JobId, Value)>>>;

/// A handle over a backend accepting `batches` calls, and what it tells.
fn recorded(batches: usize) -> (Jobs, Told) {
    let encrypter = Encrypter::new(&EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..Default::default()
    });
    let producer = Arc::new(Accepting {
        batches: Mutex::new(batches),
    });
    let jobs = Jobs::new(producer, encrypter);
    let told = Told::default();
    let seat = Arc::clone(&told);
    assert!(set_push_recorder(
        &jobs,
        Arc::new(move |receipt, payload| {
            seat.lock().expect("lock").push((
                receipt.queue().to_string(),
                receipt.id().clone(),
                payload.clone(),
            ));
        }),
    ));
    (jobs, told)
}

fn files(told: &Told) -> Vec<Value> {
    let told = told.lock().expect("lock");
    told.iter()
        .map(|(_, _, payload)| payload["file"].clone())
        .collect()
}

fn job(file: &str) -> TranscodeCommand {
    TranscodeCommand { file: file.into() }
}

/// A unit's transaction holding its work until the test settles it, over an
/// outbox when it keeps one.
#[derive(Default)]
struct Unit {
    held: Mutex<Vec<Deferred>>,
    keeps: bool,
}

impl Unit {
    fn keeping() -> Arc<Self> {
        Arc::new(Self {
            keeps: true,
            ..Self::default()
        })
    }

    /// Run `push` with this transaction as the ambient one.
    async fn inside<F: Future>(self: &Arc<Self>, push: F) -> F::Output {
        let executor = Arc::clone(self) as Arc<dyn Executor>;
        nest_rs_database::__private::with_request_executor(executor, push).await
    }

    async fn commit(&self) {
        let held = std::mem::take(&mut *self.held.lock().expect("lock"));
        for work in held {
            work.await;
        }
    }

    fn roll_back(&self) {
        self.held.lock().expect("lock").clear();
    }
}

impl Executor for Unit {
    fn holds(&self) -> Holds<'_> {
        Holds::Transaction(self)
    }
}

impl HeldTransaction for Unit {
    fn after_commit(&self, work: Deferred) {
        self.held.lock().expect("lock").push(work);
    }

    fn savepoint(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no test opens a savepoint on this unit")
    }

    fn outbox(&self) -> Option<&dyn Outbox> {
        self.keeps.then_some(self as _)
    }
}

impl Outbox for Unit {
    fn write(&self, _records: Vec<OutboxRecord>) -> BoxFuture<'_, Result<(), OutboxError>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

impl OutboxKept for Unit {
    fn remove<'a>(
        &'a self,
        _queue: &'a str,
        _id: uuid::Uuid,
    ) -> BoxFuture<'a, Result<bool, OutboxError>> {
        unreachable!("no test cancels")
    }

    fn remove_unique<'a>(
        &'a self,
        _queue: &'a str,
        _key: &'a str,
    ) -> BoxFuture<'a, Result<bool, OutboxError>> {
        unreachable!("no test cancels")
    }
}

#[tokio::test]
async fn a_job_the_backend_filed_is_told_at_once_with_its_receipt_and_payload() {
    let (jobs, told) = recorded(1);
    let receipt = jobs
        .push(TranscodeQueue, job("one.wav"))
        .await
        .expect("filed");
    assert_eq!(
        *told.lock().expect("lock"),
        [(
            "transcode".to_owned(),
            receipt.id().clone(),
            json!({ "file": "one.wav" })
        )]
    );
}

#[tokio::test]
async fn a_job_filed_from_a_transaction_keeping_no_outbox_is_told_at_once() {
    let (jobs, told) = recorded(2);
    let unit = Arc::new(Unit::default());
    unit.inside(async {
        jobs.push(TranscodeQueue, job("one.wav")).await?;
        jobs.push_many(TranscodeQueue, [job("two.wav")]).await
    })
    .await
    .expect("filed");
    assert_eq!(files(&told), ["one.wav", "two.wav"]);
}

#[tokio::test]
async fn a_job_a_unit_keeps_is_told_once_it_committed_and_never_on_a_rollback() {
    let (jobs, told) = recorded(0);
    let push = || async {
        jobs.push(TranscodeQueue, job("one.wav")).await?;
        jobs.push_many(TranscodeQueue, [job("two.wav"), job("three.wav")])
            .await
    };

    let rolled_back = Unit::keeping();
    rolled_back.inside(push()).await.expect("kept");
    rolled_back.roll_back();
    assert!(files(&told).is_empty(), "{:?}", files(&told));

    let committed = Unit::keeping();
    committed.inside(push()).await.expect("kept");
    assert!(
        files(&told).is_empty(),
        "told before the commit: {:?}",
        files(&told)
    );
    committed.commit().await;
    assert_eq!(files(&told), ["one.wav", "two.wav", "three.wav"]);
}

#[tokio::test]
async fn a_push_of_many_tells_the_batches_the_backend_accepted_in_order() {
    let (jobs, told) = recorded(2);
    let pushed: Vec<String> = (0..ENQUEUE_BATCH * 2 + 1).map(|n| n.to_string()).collect();
    let refused = jobs
        .push_many(TranscodeQueue, pushed.iter().map(|file| job(file)))
        .await
        .expect_err("the third batch is refused");
    let QueueError::PartiallyQueued { receipts, .. } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(files(&told), pushed[..ENQUEUE_BATCH * 2]);
    let ids: Vec<JobId> = receipts
        .iter()
        .map(|receipt| receipt.id().clone())
        .collect();
    let told: Vec<JobId> = told
        .lock()
        .expect("lock")
        .iter()
        .map(|(_, id, _)| id.clone())
        .collect();
    assert_eq!(told, ids);
}

#[tokio::test]
async fn a_refused_push_tells_nothing() {
    let (jobs, told) = recorded(0);
    jobs.push(TranscodeQueue, job("one.wav"))
        .await
        .expect_err("refused");
    jobs.push_many(TranscodeQueue, [job("two.wav")])
        .await
        .expect_err("refused");
    assert!(files(&told).is_empty(), "{:?}", files(&told));
}

#[tokio::test]
async fn a_second_recorder_is_refused_and_every_clone_shares_the_first() {
    let (jobs, told) = recorded(1);
    let clone = jobs.clone();
    assert!(!set_push_recorder(
        &clone,
        Arc::new(|_, _| panic!("a second recorder is told"))
    ));
    clone
        .push(TranscodeQueue, job("one.wav"))
        .await
        .expect("filed");
    assert_eq!(files(&told), ["one.wav"]);
}

#[tokio::test]
async fn a_job_of_an_encrypted_queue_is_told_with_its_payload_in_clear() {
    let (jobs, told) = recorded(2);
    jobs.push(EncryptedQueue, job("one.wav"))
        .await
        .expect("filed");
    jobs.push_many(EncryptedQueue, [job("two.wav")])
        .await
        .expect("filed");
    assert_eq!(files(&told), ["one.wav", "two.wav"]);
}
