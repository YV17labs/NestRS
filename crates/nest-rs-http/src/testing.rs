//! Test doubles: a real upgrade request, served by hyper over an in-memory pipe,
//! so its `OnUpgrade` yields a socket once answered; an allocator counting the
//! bytes a thread holds on the heap; a handler whose future weighs what a test
//! asks; the in-process call this crate's units drive an endpoint with, since
//! `nest_rs_testing::TestClient` names the crate's other copy; the `detail` an
//! extractor's `400` says; the document every opaque `500` answers; and what the
//! console prints.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Empty;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::oneshot;

type Answer = http::Response<Empty<Bytes>>;

/// An upgrade request as hyper hands it to a service, and the client across
/// the pipe.
pub(crate) struct Upgrading {
    /// The request, hyper's `OnUpgrade` in its extensions.
    pub(crate) request: http::Request<Incoming>,
    /// The client that sent it.
    pub(crate) peer: Peer,
}

/// The client end of an upgrade, waiting for the server's answer.
pub(crate) struct Peer {
    answer: Option<oneshot::Sender<Answer>>,
    client: DuplexStream,
}

impl Upgrading {
    /// Sends `GET /chat` asking to upgrade to `echo`, and waits for hyper to
    /// hand it over.
    pub(crate) async fn open() -> Self {
        let (mut client, server) = tokio::io::duplex(4096);
        let (request_tx, request_rx) = oneshot::channel();
        let (answer_tx, answer_rx) = oneshot::channel::<Answer>();
        let pending = Arc::new(Mutex::new(Some((request_tx, answer_rx))));
        let service = service_fn(move |request: http::Request<Incoming>| {
            let pending = pending.lock().unwrap().take();
            async move {
                let (request_tx, answer_rx) = pending.expect("one request per pipe");
                request_tx.send(request).expect("the test is waiting");
                Ok::<_, Infallible>(answer_rx.await.expect("the test answers"))
            }
        });
        tokio::spawn(
            http1::Builder::new()
                .serve_connection(TokioIo::new(server), service)
                .with_upgrades(),
        );
        client
            .write_all(
                b"GET /chat HTTP/1.1\r\nhost: api.example\r\nconnection: upgrade\r\nupgrade: echo\r\n\r\n",
            )
            .await
            .unwrap();
        let request = tokio::time::timeout(Duration::from_secs(5), request_rx)
            .await
            .expect("hyper hands the request over")
            .unwrap();
        Self {
            request,
            peer: Peer {
                answer: Some(answer_tx),
                client,
            },
        }
    }
}

impl Peer {
    /// Answers `101 Switching Protocols` and reads the answer's head on the
    /// client side, after which the pipe carries the upgraded protocol.
    pub(crate) async fn switch(&mut self) {
        let answer = http::Response::builder()
            .status(http::StatusCode::SWITCHING_PROTOCOLS)
            .header(http::header::CONNECTION, "upgrade")
            .header(http::header::UPGRADE, "echo")
            .body(Empty::new())
            .unwrap();
        self.answer.take().unwrap().send(answer).unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let byte = tokio::time::timeout(Duration::from_secs(5), self.client.read_u8())
                .await
                .expect("the server answers")
                .unwrap();
            head.push(byte);
        }
        assert!(head.starts_with(b"HTTP/1.1 101"), "{head:?}");
    }

    /// Writes `bytes` from the client into the upgraded protocol.
    pub(crate) async fn send(&mut self, bytes: &[u8]) {
        self.client.write_all(bytes).await.unwrap();
    }
}

/// Reads exactly `len` bytes from an upgraded socket.
pub(crate) async fn read_exactly(socket: &mut (impl AsyncRead + Unpin), len: usize) -> Vec<u8> {
    let mut read = vec![0; len];
    tokio::time::timeout(Duration::from_secs(5), socket.read_exact(&mut read))
        .await
        .expect("the bytes arrive")
        .unwrap();
    read
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The system allocator, counting the bytes a thread holds while it is asked to.
struct Counting;

thread_local! {
    /// The bytes this thread allocated and has not freed since counting began,
    /// `None` while nothing counts.
    static HELD: Cell<Option<isize>> = const { Cell::new(None) };
}

fn held_by(delta: isize) {
    // Off a thread's storage, as it is torn down, nothing is being counted.
    if let Ok(Some(held)) = HELD.try_with(Cell::get) {
        HELD.set(Some(held + delta));
    }
}

fn size(bytes: usize) -> isize {
    isize::try_from(bytes).unwrap_or(isize::MAX)
}

#[expect(
    unsafe_code,
    reason = "an allocator is an unsafe trait; each call goes to the system allocator unchanged"
)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        held_by(size(layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        held_by(size(layout.size()));
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        held_by(size(new_size) - size(layout.size()));
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        held_by(-size(layout.size()));
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Counting on this thread, from its start until it is dropped.
pub(crate) struct Held;

impl Held {
    /// Start counting what this thread holds.
    pub(crate) fn count() -> Self {
        HELD.set(Some(0));
        Self
    }

    /// The bytes allocated since counting began and not freed yet.
    pub(crate) fn bytes(&self) -> isize {
        HELD.get().unwrap_or(0)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD.set(None);
    }
}

/// What `endpoint` answers `request`, an error rendered as the server renders it.
pub(crate) async fn answer(
    endpoint: &impl crate::Endpoint,
    request: crate::Request,
) -> crate::Response {
    endpoint
        .call(request)
        .await
        .unwrap_or_else(crate::HttpError::into_response)
}

/// `GET /`, as a client in process sends it: no peer, no body.
pub(crate) fn get() -> crate::Request {
    crate::Request::builder().finish()
}

/// The body of `response`, read as text.
pub(crate) async fn text(response: crate::Response) -> String {
    response
        .into_body()
        .into_string()
        .await
        .expect("a text body")
}

/// The `code` member of the problem document `response` carries.
pub(crate) async fn code_of(response: crate::Response) -> serde_json::Value {
    let problem: serde_json::Value =
        serde_json::from_str(&text(response).await).expect("a problem document");
    problem["code"].clone()
}

/// The `detail` of the `400` problem document an extractor's refusal answers.
pub(crate) async fn refusal_detail(refused: crate::HttpError) -> String {
    let response = refused.into_response();
    assert_eq!(response.status(), http::StatusCode::BAD_REQUEST);
    assert_eq!(
        response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .map(|v| v.as_bytes()),
        Some(b"application/problem+json".as_slice()),
        "a refusal renders as RFC-9457, like every other edge error",
    );
    let problem: serde_json::Value =
        serde_json::from_str(&text(response).await).expect("a problem document");
    assert_eq!(problem["status"], 400);
    problem["detail"].as_str().unwrap_or_default().to_owned()
}

/// The one document every opaque `500` is: its class's `code`, no `detail`.
pub(crate) fn internal_document() -> serde_json::Value {
    serde_json::json!({
        "type": "about:blank",
        "title": "Internal Server Error",
        "status": 500,
        "code": "INTERNAL",
    })
}

/// A handler whose future holds `N` bytes across its one await: what a test
/// weighs the future of what runs it against.
pub(crate) struct Holding<const N: usize>;

impl<const N: usize> Holding<N> {
    async fn answer(&self) -> crate::Result<crate::Response> {
        let held = [0_u8; N];
        tokio::task::yield_now().await;
        Ok(crate::Response::builder().body(held.len().to_string()))
    }
}

impl<const N: usize> crate::Endpoint for Holding<N> {
    fn call(
        &self,
        _req: crate::Request,
    ) -> impl Future<Output = crate::Result<crate::Response>> + Send {
        self.answer()
    }
}

impl<const N: usize> crate::route_site::RouteWrapper for Holding<N> {
    fn call(
        &self,
        _req: &mut crate::Request,
    ) -> impl Future<Output = crate::Result<crate::Response>> + Send {
        self.answer()
    }
}

/// What the console's text format is written to.
#[derive(Clone, Default)]
struct Written(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Written {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Written {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// What `run` files, as the console's text format prints it.
pub(crate) fn console(run: impl FnOnce()) -> String {
    use tracing_subscriber::layer::SubscriberExt as _;

    let written = Written::default();
    let layer = tracing_subscriber::fmt::layer()
        .event_format(nest_rs_core::__private::TextFormat::new(false))
        .with_ansi(false)
        .with_writer(written.clone());
    tracing::subscriber::with_default(tracing_subscriber::Registry::default().with(layer), run);
    String::from_utf8(written.0.lock().expect("unpoisoned").clone())
        .expect("the console writes UTF-8")
}
