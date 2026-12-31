//! `src/error.rs`: a failure of the request's own body answers that body's
//! refusal where the route states none — `.opaque()`, an `anyhow` chain, an
//! error whose `ToProblem` says none — and files no failure line; any other
//! failure stays the opaque `500` with its line.

use std::io::{self, Write};
use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use nest_rs_core::{
    Caught, ExceptionFilter, Interceptor, Layer, Next, Outcome, Problem, ToProblem, UnitContext,
    async_trait, code, injectable, module,
};
use nest_rs_http::{
    Body, Field, FromRequest, HttpConfig, HttpError, HttpView, Multipart, Opaque, Request,
    RequestBody, Result, StatusCode, controller, header, routes,
};
use nest_rs_testing::{LogCapture, TestClient};

const CAP: usize = 4096;

/// Said by each failure below, and by no answer.
const MARKED: &str = "zzqx-peer";

/// A store's upload, failing as its source does, with no problem to say.
#[derive(Debug, thiserror::Error)]
#[error("the upload to zzqx-peer failed")]
struct UploadError(#[source] io::Error);

impl ToProblem for UploadError {
    fn to_problem(&self) -> Option<Problem> {
        None
    }
}

/// The same failure, converting into no HTTP error of its own.
#[derive(Debug, thiserror::Error)]
#[error("the upload to zzqx-peer failed")]
struct PlainUploadError(#[source] io::Error);

/// The same failure, which its app answers as a conflict.
#[derive(Debug, thiserror::Error)]
#[error("the upload is refused")]
struct RefusedUpload(#[source] io::Error);

impl ToProblem for RefusedUpload {
    fn to_problem(&self) -> Option<Problem> {
        Some(Problem::new(409, code::CONFLICT))
    }
}

/// What an upstream this server called failed with, its body read here.
#[derive(Debug, thiserror::Error)]
#[error("the upstream zzqx-peer failed")]
struct UpstreamError(#[source] nest_rs_http::BodyError);

impl ToProblem for UpstreamError {
    fn to_problem(&self) -> Option<Problem> {
        None
    }
}

async fn stored(source: impl Stream<Item = io::Result<Bytes>>) -> io::Result<String> {
    let mut source = std::pin::pin!(source);
    let mut seen = 0;
    while let Some(chunk) = source.next().await {
        seen += chunk?.len();
    }
    Ok(format!("{seen} bytes"))
}

async fn upstream() -> std::result::Result<String, nest_rs_http::BodyError> {
    let cut = stream::iter([Err::<Bytes, _>(io::Error::other(MARKED))]);
    Body::from_stream(cut).into_string().await
}

/// The first part of the form, read as an extractor reads it.
struct FirstPart(Field);

impl<'a> FromRequest<'a> for FirstPart {
    async fn from_request(req: &'a Request, body: &mut RequestBody) -> Result<Self> {
        let mut form = Multipart::from_request(req, body).await?;
        match form.next_field().await? {
            Some(part) => Ok(Self(part)),
            None => Err(HttpError::from_status(StatusCode::BAD_REQUEST)),
        }
    }
}

/// The whole form, as an extractor hands it on.
struct Form(Multipart);

impl<'a> FromRequest<'a> for Form {
    async fn from_request(req: &'a Request, body: &mut RequestBody) -> Result<Self> {
        Multipart::from_request(req, body).await.map(Self)
    }
}

/// Asks for a second part with the first still held, which no form allows.
async fn both(mut form: Multipart) -> Result<String> {
    let held = form.next_field().await?;
    let second = form.next_field().await?;
    Ok(format!("{held:?} {second:?}"))
}

/// Answers the plain upload's failure as the caller's `409`.
#[injectable]
#[derive(Default, Layer)]
struct AsConflict;

#[async_trait]
impl ExceptionFilter for AsConflict {
    type Exception = PlainUploadError;

    async fn catch(&self, _: &PlainUploadError, _: &mut UnitContext<'_>) -> Caught {
        Caught::Problem(Problem::new(409, code::CONFLICT))
    }
}

/// Claims a failure no route below raises, so the route runs its layers.
#[injectable]
#[derive(Default, Layer)]
struct NoneOfThem;

#[async_trait]
impl ExceptionFilter for NoneOfThem {
    type Exception = std::fmt::Error;

    async fn catch(&self, _: &std::fmt::Error, _: &mut UnitContext<'_>) -> Caught {
        Caught::Problem(Problem::new(409, code::CONFLICT))
    }
}

/// Reads the body before its route does, answering its failure opaquely.
#[injectable]
#[derive(Default, Layer)]
struct ReadsTheBodyOpaquely;

#[async_trait]
impl Interceptor for ReadsTheBodyOpaquely {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let body = cx
            .switch_to_mut::<HttpView>()
            .expect("a request")
            .request_mut()
            .take_body();
        stored(body.into_stream())
            .await
            .map_err(UploadError)
            .opaque()?;
        next.run(cx).await
    }
}

/// Reads the body before its route does.
#[injectable]
#[derive(Default, Layer)]
struct ReadsTheBody;

#[async_trait]
impl Interceptor for ReadsTheBody {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        let body = cx
            .switch_to_mut::<HttpView>()
            .expect("a request")
            .request_mut()
            .take_body();
        stored(body.into_stream()).await.map_err(UploadError)?;
        next.run(cx).await
    }
}

#[controller(path = "/uploads")]
struct UploadsController;

#[routes]
impl UploadsController {
    #[post("/opaque")]
    #[public]
    async fn opaque(&self, body: Body) -> Result<String> {
        stored(body.into_stream())
            .await
            .map_err(UploadError)
            .opaque()
    }

    #[post("/opaque-layered")]
    #[public]
    #[use_exception_filters(NoneOfThem)]
    async fn opaque_layered(&self, body: Body) -> Result<String> {
        stored(body.into_stream())
            .await
            .map_err(UploadError)
            .opaque()
    }

    #[post("/opaque-buffered")]
    #[public]
    async fn opaque_buffered(&self, body: Body) -> Result<String> {
        body.into_string().await.opaque()
    }

    #[post("/anyhow")]
    #[public]
    async fn anyhow(&self, body: Body) -> anyhow::Result<String> {
        stored(body.into_stream())
            .await
            .map_err(PlainUploadError)
            .context("storing the cover")
    }

    #[post("/anyhow-layered")]
    #[public]
    #[use_exception_filters(NoneOfThem)]
    async fn anyhow_layered(&self, body: Body) -> anyhow::Result<String> {
        stored(body.into_stream())
            .await
            .map_err(PlainUploadError)
            .context("storing the cover")
    }

    #[post("/anyhow-over-opaque")]
    #[public]
    async fn anyhow_over_opaque(&self, body: Body) -> anyhow::Result<String> {
        stored(body.into_stream())
            .await
            .opaque()
            .context("storing the cover")
    }

    #[post("/plain")]
    #[public]
    async fn plain(&self, body: Body) -> std::result::Result<String, PlainUploadError> {
        stored(body.into_stream()).await.map_err(PlainUploadError)
    }

    #[post("/unsaid")]
    #[public]
    async fn unsaid(&self, body: Body) -> std::result::Result<String, UploadError> {
        stored(body.into_stream()).await.map_err(UploadError)
    }

    #[post("/intercepted")]
    #[public]
    #[use_interceptors(ReadsTheBody)]
    async fn intercepted(&self) -> String {
        String::new()
    }

    #[post("/intercepted-opaque")]
    #[public]
    #[use_interceptors(ReadsTheBodyOpaquely)]
    async fn intercepted_opaque(&self) -> String {
        String::new()
    }

    #[post("/parts/opaque")]
    #[public]
    async fn parts_opaque(&self, form: Form) -> Result<String> {
        both(form.0).await.opaque()
    }

    #[post("/parts/anyhow")]
    #[public]
    async fn parts_anyhow(&self, form: Form) -> anyhow::Result<String> {
        Ok(both(form.0).await?)
    }

    #[post("/parts/returned")]
    #[public]
    async fn parts_returned(&self, form: Form) -> Result<String> {
        both(form.0).await
    }

    #[post("/part/opaque")]
    #[public]
    async fn part_opaque(&self, part: FirstPart) -> Result<String> {
        stored(part.0.into_byte_stream())
            .await
            .map_err(UploadError)
            .opaque()
    }

    #[post("/part/opaque-buffered")]
    #[public]
    async fn part_opaque_buffered(&self, part: FirstPart) -> Result<String> {
        part.0.text().await.opaque()
    }

    #[post("/part/anyhow")]
    #[public]
    async fn part_anyhow(&self, part: FirstPart) -> anyhow::Result<String> {
        stored(part.0.into_byte_stream())
            .await
            .context("storing the cover")
    }

    #[post("/part/anyhow-buffered")]
    #[public]
    async fn part_anyhow_buffered(&self, part: FirstPart) -> anyhow::Result<String> {
        Ok(part.0.text().await?)
    }

    #[post("/part/unsaid")]
    #[public]
    async fn part_unsaid(&self, part: FirstPart) -> std::result::Result<String, UploadError> {
        stored(part.0.into_byte_stream()).await.map_err(UploadError)
    }

    #[post("/upstream/opaque")]
    #[public]
    async fn upstream_opaque(&self) -> Result<String> {
        upstream().await.opaque()
    }

    #[post("/upstream/anyhow")]
    #[public]
    async fn upstream_anyhow(&self) -> anyhow::Result<String> {
        Ok(upstream().await?)
    }

    #[post("/upstream/unsaid")]
    #[public]
    async fn upstream_unsaid(&self) -> std::result::Result<String, UpstreamError> {
        upstream().await.map_err(UpstreamError)
    }

    #[post("/stated/problem")]
    #[public]
    async fn stated_problem(&self, body: Body) -> std::result::Result<String, RefusedUpload> {
        stored(body.into_stream()).await.map_err(RefusedUpload)
    }

    #[post("/stated/bad-gateway")]
    #[public]
    async fn stated_bad_gateway(&self, body: Body) -> Result<String> {
        stored(body.into_stream())
            .await
            .map_err(|failed| HttpError::new(failed, StatusCode::BAD_GATEWAY))
    }

    #[post("/stated/server-error")]
    #[public]
    async fn stated_server_error(&self, body: Body) -> Result<String> {
        stored(body.into_stream())
            .await
            .map_err(|failed| HttpError::new(failed, StatusCode::INTERNAL_SERVER_ERROR))
    }

    #[post("/stated/filter")]
    #[public]
    #[use_exception_filters(AsConflict)]
    async fn stated_filter(&self, body: Body) -> anyhow::Result<String> {
        Ok(stored(body.into_stream()).await.map_err(PlainUploadError)?)
    }
}

#[module(providers = [AsConflict, NoneOfThem, ReadsTheBody, ReadsTheBodyOpaquely, UploadsController])]
struct UploadsModule;

async fn uploads() -> TestClient {
    crate::boot_on::<UploadsModule>(HttpConfig {
        max_body_bytes: CAP,
        compression: true,
        ..HttpConfig::default()
    })
    .await
}

/// Every route reading the body whole or as it arrives, stating no status.
const UNSTATED: [&str; 10] = [
    "/uploads/opaque",
    "/uploads/opaque-layered",
    "/uploads/opaque-buffered",
    "/uploads/anyhow",
    "/uploads/anyhow-layered",
    "/uploads/anyhow-over-opaque",
    "/uploads/plain",
    "/uploads/unsaid",
    "/uploads/intercepted",
    "/uploads/intercepted-opaque",
];

/// Every route reading a form's part, stating no status.
const UNSTATED_PARTS: [&str; 5] = [
    "/uploads/part/opaque",
    "/uploads/part/opaque-buffered",
    "/uploads/part/anyhow",
    "/uploads/part/anyhow-buffered",
    "/uploads/part/unsaid",
];

/// A body whose connection is reset past its first bytes.
fn cut() -> Body {
    Body::from_stream(stream::iter([
        Ok(Bytes::from_static(b"abc")),
        Err(io::Error::new(io::ErrorKind::ConnectionReset, MARKED)),
    ]))
}

/// `path` sent a body it cannot read answers `status` and `code`, saying
/// `detail`, and files no failure.
async fn refuses(
    path: &str,
    request: nest_rs_testing::TestRequestBuilder<'_>,
    (status, code, detail): (StatusCode, &str, &str),
) {
    let logs = LogCapture::install();
    let (answered, _, body) = crate::answered(request.send().await).await;
    assert_eq!(answered, status.as_u16(), "{path}: {body}");
    assert!(!body.contains(MARKED), "{path}: {body}");
    let problem: serde_json::Value = serde_json::from_str(&body).expect("a problem document");
    assert_eq!(problem["status"], status.as_u16(), "{path}: {body}");
    assert_eq!(problem["code"], code, "{path}: {body}");
    assert_eq!(problem["detail"], detail, "{path}: {body}");
    logs.expect_none(nest_rs_http::target::HTTP, "request failed");
    logs.expect_none(nest_rs_http::target::HTTP, "request unavailable");
}

const FAILED: (StatusCode, &str, &str) = (
    StatusCode::BAD_REQUEST,
    "INVALID_ARGUMENT",
    "the body stream failed",
);

#[tokio::test]
async fn a_cut_body_is_400_where_the_route_states_no_status() {
    let client = uploads().await;
    for path in UNSTATED {
        refuses(path, client.post(path).body(cut()), FAILED).await;
    }
}

#[tokio::test]
async fn a_body_that_does_not_decode_is_400_where_the_route_states_no_status() {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
    encoder.write_all(&[b'x'; 1024]).expect("gzip the payload");
    let mut truncated = encoder.finish().expect("finish the gzip stream");
    truncated.truncate(512);

    let client = uploads().await;
    for path in UNSTATED {
        let request = client
            .post(path)
            .header(header::CONTENT_ENCODING, "gzip")
            .body(truncated.clone());
        refuses(path, request, FAILED).await;
    }
}

#[tokio::test]
async fn a_body_past_the_cap_is_413_and_files_no_failure() {
    let client = uploads().await;
    for path in UNSTATED {
        let past = Body::from_stream(stream::iter(
            [CAP, 1].map(|len| Ok::<_, io::Error>(Bytes::from(vec![b'x'; len]))),
        ));
        refuses(
            path,
            client.post(path).body(past),
            (
                StatusCode::PAYLOAD_TOO_LARGE,
                "CONTENT_TOO_LARGE",
                "the body is larger than 4096 bytes",
            ),
        )
        .await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_stalled_body_is_408_and_files_no_failure() {
    let client = uploads().await;
    for path in UNSTATED {
        let stalled = Body::from_stream(
            stream::iter([Ok::<_, io::Error>(Bytes::from_static(b"abc"))]).chain(stream::pending()),
        );
        refuses(
            path,
            client.post(path).body(stalled),
            (
                StatusCode::REQUEST_TIMEOUT,
                "REQUEST_TIMEOUT",
                &format!(
                    "no part of the body arrived for {:?}",
                    HttpConfig::default().body_read_timeout
                ),
            ),
        )
        .await;
    }
}

const PART: &[u8] =
    b"--x\r\ncontent-disposition: form-data; name=\"file\"; filename=\"zzqx-peer\"\r\n\r\nabc";

#[tokio::test]
async fn a_part_cut_before_its_boundary_is_400_where_the_route_states_no_status() {
    let client = uploads().await;
    for path in UNSTATED_PARTS {
        let request = client
            .post(path)
            .content_type("multipart/form-data; boundary=x")
            .body(PART);
        refuses(
            path,
            request,
            (
                StatusCode::BAD_REQUEST,
                "INVALID_ARGUMENT",
                "the multipart body is malformed: a part's data ends before its boundary",
            ),
        )
        .await;
    }
}

/// The body fails while a part of it is read.
#[tokio::test(start_paused = true)]
async fn a_part_whose_body_is_cut_is_400_where_the_route_states_no_status() {
    let client = uploads().await;
    for path in UNSTATED_PARTS {
        // The clock moves once every task waits, so the part is reached before the cut.
        let cut = stream::iter([
            Ok(Bytes::from_static(PART)),
            Err(io::Error::new(io::ErrorKind::ConnectionReset, MARKED)),
        ])
        .then(|frame| async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            frame
        });
        let request = client
            .post(path)
            .content_type("multipart/form-data; boundary=x")
            .body(Body::from_stream(cut));
        refuses(path, request, FAILED).await;
    }
}

/// What the client sent is whole, and what failed is this server's own call.
#[tokio::test]
async fn an_upstreams_broken_body_stays_the_opaque_500_with_its_line() {
    let client = uploads().await;
    for path in [
        "/uploads/upstream/opaque",
        "/uploads/upstream/anyhow",
        "/uploads/upstream/unsaid",
    ] {
        let logs = LogCapture::install();
        let (status, _, body) = crate::answered(client.post(path).body("abc").send().await).await;
        assert_eq!(status, 500, "{path}: {body}");
        assert!(!body.contains("body stream"), "{path}: {body}");
        let line = logs.expect_one(nest_rs_http::target::HTTP, "request failed");
        assert!(
            line.field("error")
                .is_some_and(|error| error.contains(MARKED)),
            "{path}: {:?}",
            line.fields
        );
    }
}

/// A form read wrong is this server's own mistake, whatever the client sent.
#[tokio::test]
async fn a_part_held_as_the_next_is_asked_for_is_the_opaque_500_with_its_line() {
    let client = uploads().await;
    let form = [PART, b"\r\n", PART, b"\r\n--x--\r\n"].concat();
    for path in [
        "/uploads/parts/opaque",
        "/uploads/parts/anyhow",
        "/uploads/parts/returned",
    ] {
        let logs = LogCapture::install();
        let request = client
            .post(path)
            .content_type("multipart/form-data; boundary=x")
            .body(form.clone());
        let (status, _, body) = crate::answered(request.send().await).await;
        assert_eq!(status, 500, "{path}: {body}");
        assert!(!body.contains("part"), "{path}: {body}");
        let line = logs.expect_one(nest_rs_http::target::HTTP, "request failed");
        assert!(
            line.field("error")
                .is_some_and(|error| error.contains("read it or drop it")),
            "{path}: {:?}",
            line.fields
        );
    }
}

/// A status the app states is its own to state, whatever failed beneath it.
#[tokio::test]
async fn a_status_the_app_states_stands_over_the_bodys() {
    let client = uploads().await;
    for (path, status) in [
        ("/uploads/stated/problem", StatusCode::CONFLICT),
        ("/uploads/stated/bad-gateway", StatusCode::BAD_GATEWAY),
        (
            "/uploads/stated/server-error",
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        ("/uploads/stated/filter", StatusCode::CONFLICT),
    ] {
        let resp = client.post(path).body(cut()).send().await;
        assert_eq!(resp.0.status(), status, "{path}");
    }
}
