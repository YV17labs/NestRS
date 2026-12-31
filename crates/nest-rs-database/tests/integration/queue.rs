//! What becomes of a job whose timeout cuts it over what an atomic block of its own committed.

use std::sync::Arc;

use nest_rs_core::{Container, inventory};
use nest_rs_database::__private::DatabaseUnitOfWork;
use nest_rs_database::{AtomicError, UnitOfWork, after_commit, atomic};
use nest_rs_queue::__private::consume::{self, AttemptOutcome, Delivery};
use nest_rs_testing::__private::StillClock;
use tokio::sync::Notify;

use crate::postgres_peer::PostgresPeer;
use crate::unit_of_work::write;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct PostCommand;

#[nest_rs_queue::queue(name = "posts-block", job = PostCommand)]
struct BlockQueue;

#[nest_rs_queue::queue(name = "posts-block-then", job = PostCommand)]
struct BlockThenQueue;

#[nest_rs_queue::queue(name = "posts-block-beside", job = PostCommand)]
struct BlockBesideQueue;

static LISTENING: Notify = Notify::const_new();

struct PostsProcessor;

impl nest_rs_core::ProviderResidency for PostsProcessor {
    const SINGLETON: bool = true;
}

/// A block whose listener runs on past any timeout.
async fn posted() -> Result<(), AtomicError> {
    let block = atomic(async {
        write().await;
        let listener = async {
            LISTENING.notify_one();
            std::future::pending().await
        };
        after_commit(listener).await;
        Ok(())
    });
    block.await
}

#[nest_rs_queue::processor]
impl PostsProcessor {
    #[process(queue = BlockQueue, retries = 1, timeout = "1s", transactional = false)]
    async fn post(&self, _job: PostCommand) -> Result<(), AtomicError> {
        posted().await
    }

    #[process(queue = BlockThenQueue, retries = 1, timeout = "1s", transactional = false)]
    async fn post_then_call(&self, _job: PostCommand) -> Result<(), AtomicError> {
        posted().await?;
        std::future::pending().await
    }

    #[process(queue = BlockBesideQueue, retries = 1, timeout = "1s", transactional = false)]
    async fn post_beside_a_call(&self, _job: PostCommand) -> Result<(), AtomicError> {
        tokio::join!(posted(), std::future::pending::<()>()).0
    }
}

static BARE: nest_rs_queue::QueueBackend =
    nest_rs_queue::QueueBackend::new("bare", nest_rs_queue::Capabilities::NONE);

/// One that ends on its block answered; one that goes on past it, or runs a call beside it, did not,
/// and is dead-lettered over what the block wrote.
#[tokio::test]
async fn a_job_cut_over_what_its_block_committed_is_never_run_again() {
    let clock = StillClock::hold();
    for (queue, name, answered) in [
        ("posts-block", "PostsProcessor::post", true),
        ("posts-block-then", "PostsProcessor::post_then_call", false),
        (
            "posts-block-beside",
            "PostsProcessor::post_beside_a_call",
            false,
        ),
    ] {
        let peer = PostgresPeer::start().await;
        let unit: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(peer.pool()));
        let method = inventory::iter::<nest_rs_queue::ProcessMethod>()
            .find(|method| method.name() == name)
            .expect("the processor's method is submitted");
        let attempt = tokio::spawn(async move {
            let queue = nest_rs_queue::QueueName::new(queue).expect("a valid name");
            let body = serde_json::json!({
                "v": nest_rs_queue::WIRE_FORMAT_VERSION,
                "payload": null,
            });
            let mut delivery = Delivery::new(&BARE, queue, body);
            let container = Container::builder().provide(PostsProcessor).build();
            let container = container.expect("the container builds");
            consume::attempt(method, &mut delivery, container, Some(unit)).await
        });
        LISTENING.notified().await;
        clock.advance_until(|| attempt.is_finished()).await;
        let told = match attempt.await.expect("an attempt that ends") {
            AttemptOutcome::Ok => true,
            AttemptOutcome::DeadLetter(_) => false,
            again => panic!("{name}: run again over what it committed: {again:?}"),
        };
        assert_eq!(told, answered, "{name}");
    }
}
