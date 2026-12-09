//! What a site makes of an answer no client is sent: an interim status is its
//! unit's failure, answered `500` and rolled back, whoever wrote it.

use std::sync::{Mutex, PoisonError};

use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
use nest_rs_core::{injectable, module};
use nest_rs_http::{HttpView, Response, StatusCode, controller, routes};
use nest_rs_testing::LogCapture;

use crate::boot;

/// The line a refused interim answer files.
const REFUSED: &str = "a response carried an interim status; answered 500";

/// How each unit of work settled, in order: `true` for a commit.
static SETTLED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

/// The settlements since the last read.
fn settled() -> Vec<bool> {
    std::mem::take(&mut *SETTLED.lock().unwrap_or_else(PoisonError::into_inner))
}

/// A unit of work recording how each unit settled.
struct Recording;

struct RecordedUnit;

struct NoExecutor;

impl nest_rs_database::Executor for NoExecutor {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Pool(self)
    }
}

impl nest_rs_database::HeldPool for NoExecutor {
    fn transaction(&self) -> std::sync::Arc<dyn nest_rs_database::AtomicBlock> {
        unreachable!("no test opens a block on this handle")
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
        None
    }
}

impl nest_rs_database::OpenUnit for RecordedUnit {
    fn executor(&self) -> std::sync::Arc<dyn nest_rs_database::Executor> {
        std::sync::Arc::new(NoExecutor)
    }

    fn settle(
        self: Box<Self>,
        ok: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = nest_rs_database::Settlement> + Send>>
    {
        SETTLED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ok);
        Box::pin(std::future::ready(nest_rs_database::Settlement::Settled))
    }
}

impl nest_rs_database::UnitOfWork for Recording {
    fn open(
        &self,
        _: &nest_rs_database::UnitSpec,
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::Unhonoured> {
        Ok(Box::new(RecordedUnit))
    }

    fn settle_net(&self) -> std::time::Duration {
        std::time::Duration::from_secs(16)
    }
}

/// The routes below, over a binding recording each settlement.
struct RecordedUnits;

impl nest_rs_core::Discoverable for RecordedUnits {
    fn register(builder: nest_rs_core::ContainerBuilder) -> nest_rs_core::ContainerBuilder {
        builder.provide_dyn::<dyn nest_rs_database::UnitOfWork>(std::sync::Arc::new(Recording))
    }
}

/// Answers `103` in place of the handler.
#[injectable]
#[derive(Default, Layer)]
struct Hinting;

#[async_trait]
impl Interceptor for Hinting {
    async fn intercept(&self, cx: &mut UnitContext<'_>, _next: Next<'_>) -> Outcome {
        let hint = Response::builder().status(StatusCode::EARLY_HINTS).finish();
        Ok(HttpView::of(cx)?.respond(hint))
    }
}

#[controller(path = "/hints")]
struct HintsController;

#[routes]
impl HintsController {
    #[post("/layer")]
    #[public]
    #[use_interceptors(Hinting)]
    async fn layer(&self) -> &'static str {
        "written"
    }
}

#[module(providers = [Hinting, HintsController, RecordedUnits])]
struct HintsModule;

#[tokio::test]
async fn an_interim_status_a_layer_answers_is_refused_and_its_unit_rolled_back() {
    let logs = LogCapture::install();
    let client = boot::<HintsModule>().await;

    client
        .post("/hints/layer")
        .send()
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR);

    assert_eq!(settled(), [false]);
    let refusal = logs.expect_one(nest_rs_http::target::HTTP, REFUSED);
    assert_eq!(refusal.field("status").as_deref(), Some("103"));
}
