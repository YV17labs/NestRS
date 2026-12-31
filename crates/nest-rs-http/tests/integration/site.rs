//! What a site makes of an answer no client is sent: an interim status is its
//! unit's failure, answered `500` and rolled back, whoever wrote it; and of a reply
//! whose row refused, answered with the refusal's status whatever its wrapper set.

use std::sync::{Mutex, PoisonError};

use nest_rs_core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, UnitContext, async_trait,
};
use nest_rs_core::{injectable, interceptor, module};
use nest_rs_http::{
    Created, HttpConfig, HttpCors, HttpError, HttpView, IntoResponse, Json, Response, StatusCode,
    controller, header, routes,
};
use nest_rs_testing::LogCapture;

use crate::{boot, boot_on};

/// The line a refused interim answer files.
const REFUSED: &str = "a response carried an interim status; answered 500";

/// What the ledger refused with, the operator's words alone.
const LEDGER: &str = "the ledger at the eu-west warehouse refused";

/// An error whose status is interim, over a chain the client is never told.
fn hinted() -> HttpError {
    HttpError::new(std::io::Error::other(LEDGER), StatusCode::EARLY_HINTS)
}

/// How each unit of work settled, in order: `true` for a commit.
static SETTLED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

/// The settlements since the last read.
fn settled() -> Vec<bool> {
    std::mem::take(&mut *SETTLED.lock().unwrap_or_else(PoisonError::into_inner))
}

/// What each layer read once the unit's tail ran, in order: the layer, whether
/// the outcome it was handed is a success, the status the view held.
static READ: Mutex<Vec<(&'static str, bool, Option<u16>)>> = Mutex::new(Vec::new());

/// What the layers read since the last read.
fn read() -> Vec<(&'static str, bool, Option<u16>)> {
    std::mem::take(&mut *READ.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Record what `layer` read of `cx`, handed an outcome that is `ok` or not.
fn note(layer: &'static str, cx: &mut UnitContext<'_>, ok: bool) {
    let held = HttpView::of(cx)
        .ok()
        .and_then(|view| view.response().map(|response| response.status().as_u16()));
    READ.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((layer, ok, held));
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
    ) -> Result<Box<dyn nest_rs_database::OpenUnit>, nest_rs_database::UnhonouredError> {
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

/// Reads what the handler stage made of the handler's answer.
#[injectable]
#[derive(Default, Layer)]
struct Auditing;

#[async_trait]
impl Interceptor for Auditing {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        note("handler", cx, outcome.is_ok());
        outcome
    }
}

/// Reads what the unit answers, around the guards.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct Timing;

#[async_trait]
impl Interceptor for Timing {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        note("unit", cx, outcome.is_ok());
        outcome
    }
}

/// Reads any failure it is handed, and answers none.
#[injectable]
#[derive(Default, Layer)]
struct Witnessing;

#[async_trait]
impl ExceptionFilter for Witnessing {
    type Exception = dyn std::error::Error + Send + Sync;

    async fn catch(&self, _: &Self::Exception, cx: &mut UnitContext<'_>) -> Caught {
        note("filter", cx, false);
        Caught::Declined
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

    #[post("/answered")]
    #[public]
    #[use_interceptors(Auditing)]
    #[use_exception_filters(Witnessing)]
    async fn answered(&self) -> Response {
        Response::builder().status(StatusCode::EARLY_HINTS).finish()
    }

    #[post("/failed")]
    #[public]
    #[use_interceptors(Auditing)]
    #[use_exception_filters(Witnessing)]
    async fn failed(&self) -> nest_rs_http::Result<Response> {
        Err(hinted())
    }
}

#[controller(path = "/plain-hints")]
struct PlainHintsController;

#[routes]
impl PlainHintsController {
    #[post("/failed")]
    #[public]
    async fn failed(&self) -> nest_rs_http::Result<Response> {
        Err(hinted())
    }
}

/// No layer and no unit of work: the edge renders the handler's `Err`.
#[module(providers = [PlainHintsController])]
struct PlainHintsModule;

/// No layer, inside a unit of work: the site renders it for the edge.
#[module(providers = [PlainHintsController, RecordedUnits])]
struct PlainUnitHintsModule;

#[module(providers = [Hinting, Auditing, Timing, Witnessing, HintsController, RecordedUnits])]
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

#[tokio::test]
async fn a_handlers_interim_answer_is_a_failure_every_layer_around_it_reads() {
    let logs = LogCapture::install();
    let client = boot::<HintsModule>().await;

    client
        .post("/hints/answered")
        .send()
        .await
        .assert_status(StatusCode::INTERNAL_SERVER_ERROR);

    assert_eq!(
        read(),
        [
            ("handler", false, Some(500)),
            ("filter", false, Some(500)),
            ("unit", false, Some(500)),
        ]
    );
    assert_eq!(settled(), [false]);
    logs.expect_one(nest_rs_http::target::HTTP, REFUSED);
    logs.expect_none(nest_rs_http::target::HTTP, "request failed");
}

#[tokio::test]
async fn the_chain_behind_an_errors_interim_status_is_filed_naming_its_route() {
    for (sent, units) in [
        ("/plain-hints/failed", false),
        ("/plain-hints/failed", true),
        ("/hints/failed", true),
    ] {
        let client = match (sent, units) {
            ("/hints/failed", _) => boot::<HintsModule>().await,
            (_, true) => boot::<PlainUnitHintsModule>().await,
            _ => boot::<PlainHintsModule>().await,
        };
        let logs = LogCapture::install();

        client
            .post(sent)
            .send()
            .await
            .assert_status(StatusCode::INTERNAL_SERVER_ERROR);

        let failed = logs.expect_one(nest_rs_http::target::HTTP, "request failed");
        assert_eq!(failed.level, "error", "{sent}");
        assert_eq!(failed.field("error").as_deref(), Some(LEDGER), "{sent}");
        assert_eq!(failed.field("verb").as_deref(), Some("POST"), "{sent}");
        assert_eq!(failed.field("path").as_deref(), Some(sent), "{sent}");
        let refusal = logs.expect_one(nest_rs_http::target::HTTP, REFUSED);
        assert_eq!(refusal.field("status").as_deref(), Some("103"), "{sent}");
        if units {
            assert_eq!(settled(), [false], "{sent}");
        }
        if sent == "/hints/failed" {
            assert_eq!(
                read(),
                [
                    ("handler", false, Some(500)),
                    ("filter", false, Some(500)),
                    ("unit", false, Some(500)),
                ]
            );
        }
    }
}

/// A wire row the caller's grants refuse, as one refuses while it is written.
#[derive(schemars::JsonSchema)]
struct Refusing;

impl serde::Serialize for Refusing {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        use nest_rs_core::__private::{AnswerRefusal, RefusedAnswer, refuse_answer};

        refuse_answer(RefusedAnswer::new(
            AnswerRefusal::Withheld,
            "widgets",
            "row_not_granted",
            |_, _, _| {},
        ));
        Err(serde::ser::Error::custom("refused"))
    }
}

/// Answers a refused row in place of the handler.
#[injectable]
#[derive(Default, Layer)]
struct Replacing;

#[async_trait]
impl Interceptor for Replacing {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let _replaced = next.run(cx).await?;
        let created = Created::at(7, Json(Refusing)).into_response();
        Ok(HttpView::of(cx)?.respond(created))
    }
}

/// Answers a refused row over the handler's failure.
#[injectable]
#[derive(Default, Layer)]
struct Recovering;

#[async_trait]
impl ExceptionFilter for Recovering {
    type Exception = dyn std::error::Error + Send + Sync;

    async fn catch(&self, _: &Self::Exception, cx: &mut UnitContext<'_>) -> Caught {
        let created = Created::at(7, Json(Refusing)).into_response();
        HttpView::of(cx).map_or(Caught::Declined, |view| {
            Caught::Answered(view.respond(created))
        })
    }
}

/// Writes a header over whatever the rest of the unit answered, as a session writes its cookie,
/// and a status over a success.
#[interceptor(stage = unit)]
#[derive(Default, Layer)]
struct Heading;

#[async_trait]
impl Interceptor for Heading {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let outcome = next.run(cx).await;
        if let Some(reply) = HttpView::of(cx)?.response_mut() {
            let value = reply.status().as_str().parse().expect("a header's value");
            reply.headers_mut().insert(HEADED, value);
            if outcome.is_ok() {
                reply.set_status(StatusCode::ACCEPTED);
            }
        }
        outcome
    }
}

/// The header an interceptor around the reply writes, holding the status it read.
const HEADED: &str = "x-headed";

/// A refused reply whose route wrote headers naming the row, and had it cached.
fn headed_reply() -> Response {
    let mut reply = Json(Refusing).into_response();
    reply.set_status(StatusCode::SEE_OTHER);
    for (name, value) in [
        (header::LOCATION, "/widgets/7"),
        (header::ETAG, "\"7\""),
        (header::CACHE_CONTROL, "public, max-age=60"),
        (header::SET_COOKIE, "last=7"),
    ] {
        let value = value.parse().expect("a header's value");
        reply.headers_mut().insert(name, value);
    }
    reply
}

#[controller(path = "/refused")]
struct RefusedController;

#[routes]
impl RefusedController {
    #[post("/created")]
    #[public]
    async fn created(&self) -> Created<Json<Refusing>> {
        Created::at(7, Json(Refusing))
    }

    #[post("/coded")]
    #[public]
    #[http_code(202)]
    async fn coded(&self) -> Json<Refusing> {
        Json(Refusing)
    }

    #[post("/paired")]
    #[public]
    async fn paired(&self) -> (StatusCode, Json<Refusing>) {
        (StatusCode::ACCEPTED, Json(Refusing))
    }

    #[post("/layered")]
    #[public]
    #[use_interceptors(Auditing)]
    async fn layered(&self) -> Created<Json<Refusing>> {
        Created::at(7, Json(Refusing))
    }

    #[post("/headed")]
    #[public]
    async fn headed(&self) -> Response {
        headed_reply()
    }

    #[post("/failed")]
    #[public]
    async fn failed(&self) -> Result<&'static str, HttpError> {
        Err(HttpError::from_response(headed_reply()))
    }

    #[post("/failed-layered")]
    #[public]
    #[use_interceptors(Auditing)]
    async fn failed_layered(&self) -> Result<&'static str, HttpError> {
        Err(HttpError::from_response(headed_reply()))
    }

    #[post("/replaced")]
    #[public]
    #[use_interceptors(Replacing)]
    async fn replaced(&self) -> &'static str {
        "written"
    }

    #[post("/recovered")]
    #[public]
    #[use_exception_filters(Recovering)]
    async fn recovered(&self) -> Result<&'static str, HttpError> {
        Err(HttpError::from_status(StatusCode::CONFLICT))
    }
}

#[module(providers = [Auditing, Recovering, Replacing, RefusedController, RecordedUnits])]
struct RefusedModule;

/// No unit of work.
#[module(providers = [Auditing, Recovering, Replacing, RefusedController])]
struct BareRefusedModule;

#[module(imports = [RefusedModule], providers = [Heading])]
struct HeadedRefusedModule;

#[tokio::test]
async fn a_reply_whose_row_refused_answers_403_and_rolls_back_whatever_status_wraps_it() {
    let client = boot::<RefusedModule>().await;
    for shape in [
        "created",
        "coded",
        "paired",
        "layered",
        "headed",
        "failed",
        "failed-layered",
        "replaced",
        "recovered",
    ] {
        let answer = client.post(format!("/refused/{shape}")).send().await;

        assert_eq!(answer.0.status(), StatusCode::FORBIDDEN, "{shape}");
        let heads = answer.0.headers();
        for name in [header::LOCATION, header::ETAG, header::SET_COOKIE] {
            assert_eq!(heads.get(&name), None, "{shape}: {name}");
        }
        // The edge's own: a refusal is kept by no cache.
        assert_eq!(heads[header::CACHE_CONTROL], "no-store", "{shape}");
        assert_eq!(settled(), [false], "{shape}");
    }
}

#[tokio::test]
async fn a_header_a_layer_writes_over_a_refused_reply_goes_out_with_the_refusal() {
    let client = boot::<HeadedRefusedModule>().await;
    for shape in ["layered", "replaced", "recovered"] {
        let answer = client.post(format!("/refused/{shape}")).send().await;

        assert_eq!(answer.0.status(), StatusCode::FORBIDDEN, "{shape}");
        let heads = answer.0.headers();
        assert_eq!(heads.get(header::LOCATION), None, "{shape}");
        // It read the refusal, and not the reply refused.
        assert_eq!(heads.get(HEADED).expect(shape), "403", "{shape}");
        assert_eq!(settled(), [false], "{shape}");
    }
}

/// An `Err` carrying it is rendered by the first layer around the route to need a response: with
/// no unit of work and no layer of the app, CORS.
#[tokio::test]
async fn a_refused_reply_an_error_carries_is_answered_under_the_cors_policy() {
    const ORIGIN: &str = "https://app.example";
    let cors = HttpCors {
        origins: vec![ORIGIN.into()],
        ..HttpCors::default()
    };
    let config = HttpConfig {
        cors: Some(cors),
        ..HttpConfig::default()
    };
    let client = boot_on::<BareRefusedModule>(config).await;
    let asked = client
        .post("/refused/failed")
        .header(header::ORIGIN, ORIGIN);
    let answer = asked.send().await;

    assert_eq!(answer.0.status(), StatusCode::FORBIDDEN);
    let heads = answer.0.headers();
    assert_eq!(heads[header::ACCESS_CONTROL_ALLOW_ORIGIN], ORIGIN);
    assert_eq!(heads[header::CACHE_CONTROL], "no-store");
    for name in [header::LOCATION, header::ETAG, header::SET_COOKIE] {
        assert_eq!(heads.get(&name), None, "{name}");
    }
}
