//! The accept loop over real loopback sockets: the connection cap, an upgraded
//! socket holding its place under it, the HTTP/1 head cap, HTTP/2 by prior
//! knowledge, and the deadline each phase of a connection carries. A task that
//! panics outside the edge is `src/server.rs`'s own: the edge contains every
//! handler (`edge.rs`).

use std::time::Duration;

use bytes::Bytes;
use nest_rs_core::module;
use nest_rs_http::Body;
use nest_rs_http::{HeaderValue, HttpConfig, Response, StatusCode, controller, header, routes};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{LogCapture, wait_until};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::transport::{
    EchoSocket, PATIENCE, Serving, ask, connect, read_answer, read_head, read_to_end, request,
    serve_module, small_window, still_open,
};

/// The line the loop files when the cap holds a connection back.
const CAP_REACHED: &str = "connection cap reached; new connections wait in the listen backlog";

/// The line the loop files once nothing waits on the cap any more.
const CAP_LEFT: &str = "connection cap no longer reached; accepting again";

/// The body `/server/large` answers: more than any socket's buffers hold.
const LARGE: usize = 50 * 1024 * 1024;

/// How long a closed phase is given past its deadline: hyper's own close, or
/// the second's grace before the connection is dropped.
const PAST: Duration = Duration::from_millis(1500);

/// How long a connection held back by the cap is watched for an answer that
/// must not come.
const HELD_BACK: Duration = Duration::from_millis(300);

/// The line a cut at the send deadline files, on every member of its family.
const SEND_CUT: &str = "the peer took nothing within the send deadline; it is cut off";

/// The body `/server/tail` answers: less than one piece, more than the window
/// the peer grants.
const TAIL: usize = 48 * 1024;

/// How long `/server/slow` takes to answer.
const SLOW: Duration = Duration::from_secs(3);

/// Told when `/server/slow` has started: its head is read, so the clock may be
/// paused without a connection deadline outrunning bytes still in flight.
static SLOW_RUNS: Notify = Notify::const_new();

#[controller(path = "/server")]
struct ServerController;

#[routes]
impl ServerController {
    #[get("/ping")]
    #[public]
    async fn ping(&self) -> &'static str {
        "pong"
    }

    #[get("/hello")]
    #[public]
    async fn hello(&self) -> &'static str {
        "hello"
    }

    #[get("/no-content")]
    #[public]
    #[http_code(204)]
    async fn no_content(&self) -> &'static str {
        "hello"
    }

    #[get("/reset-content")]
    #[public]
    #[http_code(205)]
    async fn reset_content(&self) -> &'static str {
        "hello"
    }

    /// States the length its `200` would have, as a stored copy is revalidated.
    #[get("/not-modified")]
    #[public]
    async fn not_modified(&self) -> Response {
        Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::CONTENT_LENGTH, HeaderValue::from_static("5"))
            .body("hello")
    }

    /// Answers once [`SLOW`] has passed.
    #[get("/slow")]
    #[public]
    async fn slow(&self) -> &'static str {
        SLOW_RUNS.notify_one();
        tokio::time::sleep(SLOW).await;
        "slow"
    }

    #[get("/large")]
    #[public]
    async fn large(&self) -> Body {
        Body::from(vec![b'x'; LARGE])
    }

    /// A body of [`TAIL`] in one chunk, its length known.
    #[get("/tail")]
    #[public]
    async fn tail(&self) -> Body {
        Body::from(vec![b'x'; TAIL])
    }

    /// The same chunk as a stream, which says it ended only once asked again.
    #[get("/tail-stream")]
    #[public]
    async fn tail_stream(&self) -> Body {
        Body::from_stream(futures_util::stream::iter([Ok::<_, std::io::Error>(
            Bytes::from(vec![b'x'; TAIL]),
        )]))
    }

    /// The switch to the `echo` protocol, whatever the request.
    #[get("/switch")]
    #[public]
    async fn switch(&self) -> nest_rs_http::Response {
        nest_rs_http::Response::builder()
            .status(StatusCode::SWITCHING_PROTOCOLS)
            .header(header::CONNECTION, HeaderValue::from_static("upgrade"))
            .header(header::UPGRADE, HeaderValue::from_static("echo"))
            .finish()
    }

    /// 16 KiB chunks, for as long as it is read.
    #[get("/endless")]
    #[public]
    async fn endless(&self) -> Body {
        Body::from_stream(futures_util::stream::repeat_with(|| {
            Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 16 * 1024]))
        }))
    }
}

#[module(providers = [ServerController, EchoSocket])]
struct ServerModule;

/// [`ServerModule`] and the echo socket at `/socket`, served from `config`.
async fn serve(config: HttpConfig) -> (u16, CancellationToken) {
    let Serving { port, cancel, .. } = serve_module::<ServerModule>(config).await;
    (port, cancel)
}

/// A connection the cap holds back is not answered while it waits, then is
/// once a held connection closes; one `warn` names the variable.
#[tokio::test]
async fn past_the_cap_a_connection_waits_in_the_backlog_until_one_closes() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(HttpConfig {
        max_concurrent_connections: 2,
        ..HttpConfig::default()
    })
    .await;
    let mut first = request(port, "/server/ping").await;
    assert!(read_head(&mut first).await.starts_with("HTTP/1.1 200"));
    let mut second = request(port, "/server/ping").await;
    assert!(read_head(&mut second).await.starts_with("HTTP/1.1 200"));

    let mut third = request(port, "/server/ping").await;
    assert!(
        tokio::time::timeout(HELD_BACK, read_head(&mut third))
            .await
            .is_err(),
        "two connections are held, so the third waits unanswered",
    );

    drop(first);
    let head = tokio::time::timeout(PATIENCE, read_head(&mut third))
        .await
        .expect("answered once a held connection closes");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");

    let reached = logs.expect_one(nest_rs_http::target::HTTP, CAP_REACHED);
    assert_eq!(reached.level, "warn");
    assert_eq!(
        reached.field("variable"),
        Some(nest_rs_config::var_name(
            "http",
            "MAX_CONCURRENT_CONNECTIONS"
        )),
    );
    assert_eq!(
        reached.field("max_concurrent_connections").as_deref(),
        Some("2")
    );
    drop(second);
    cancel.cancel();
}

/// A socket upgraded to a WebSocket leaves the HTTP connection behind, and
/// still counts against the cap until it closes.
#[tokio::test]
async fn an_upgraded_websocket_holds_its_place_under_the_cap_until_it_closes() {
    let (port, cancel) = serve(HttpConfig {
        max_concurrent_connections: 1,
        ..HttpConfig::default()
    })
    .await;
    drop(connect(port).await);
    let (websocket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/socket"))
        .await
        .expect("the upgrade succeeds");

    let mut next = request(port, "/server/ping").await;
    assert!(
        tokio::time::timeout(HELD_BACK, read_head(&mut next))
            .await
            .is_err(),
        "the upgraded socket holds the one place, so the next connection waits",
    );

    drop(websocket);
    let head = tokio::time::timeout(PATIENCE, read_head(&mut next))
        .await
        .expect("answered once the upgraded socket closes");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    cancel.cancel();
}

/// An HTTP/1 head larger than the read buffer is refused with the status
/// RFC 6585 §5 names, rather than buffered.
#[tokio::test]
async fn an_http1_head_past_64_kib_answers_431() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let mut stream = connect(port).await;
    let filler = "a".repeat(70 * 1024);
    // The server answers before it has read it all, so the tail may meet a reset.
    let _ = stream
        .write_all(
            format!("GET /server/ping HTTP/1.1\r\nHost: localhost\r\nX-Filler: {filler}\r\n\r\n")
                .as_bytes(),
        )
        .await;
    let head = read_head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 431"), "{head}");
    assert_no_route_answered(&head);
    cancel.cancel();
}

/// A head hyper cannot parse is answered `400` before any request exists: no
/// route, no layer and no problem document, whichever path it names.
#[tokio::test]
async fn a_head_that_does_not_parse_answers_400_before_any_route() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    for head in [
        "GET /server/ping HTTP/1.1\r\nHost: localhost\r\nX-Broken header\r\n\r\n",
        "GET /server/ping HTTP/9.9\r\nHost: localhost\r\n\r\n",
    ] {
        let mut stream = connect(port).await;
        let _ = stream.write_all(head.as_bytes()).await;
        let answered = read_head(&mut stream).await;
        assert!(answered.starts_with("HTTP/1.1 400"), "{answered}");
        assert_no_route_answered(&answered);
    }
    cancel.cancel();
}

/// An HTTP/1 head of 100 fields is served; one more is refused `431` before
/// any request exists, however small the head (hyper's `DEFAULT_MAX_HEADERS`).
#[tokio::test]
async fn an_http1_head_past_100_fields_answers_431_before_any_route() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    for (fields, status) in [(100, "HTTP/1.1 200"), (101, "HTTP/1.1 431")] {
        let others = "X-N: 1\r\n".repeat(fields - 1);
        let mut stream = connect(port).await;
        let _ = stream
            .write_all(
                format!("GET /server/ping HTTP/1.1\r\nHost: localhost\r\n{others}\r\n").as_bytes(),
            )
            .await;
        let head = read_head(&mut stream).await;
        assert!(head.starts_with(status), "{fields} fields: {head}");
        if fields > 100 {
            assert_no_route_answered(&head);
        }
    }
    cancel.cancel();
}

/// An HTTP/2 header list past the 16 KiB the connection advertises is refused
/// `431` on its stream alone, by the HTTP/2 layer before any route; one under
/// it is served, and the connection serves on after the refusal.
#[tokio::test]
async fn an_http2_header_list_past_16_kib_answers_431_on_its_stream_alone() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let (client, connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let connection = tokio::spawn(connection);
    let asked = |filler: usize| {
        let request = http::Request::get(format!("http://127.0.0.1:{port}/server/ping"))
            .header("x-filler", "a".repeat(filler))
            .body(())
            .expect("a request");
        h2_answer(&client, request)
    };

    let refused = asked(17 * 1024).await;
    assert_eq!(refused.status(), 431);
    for absent in ["x-request-id", "traceparent", "x-content-type-options"] {
        assert!(refused.headers().get(absent).is_none(), "{absent}");
    }
    assert_eq!(asked(15 * 1024).await.status(), 200);
    assert!(!connection.is_finished(), "the connection serves on");
    cancel.cancel();
}

/// A request target is refused only past what the head holds: on HTTP/1 the
/// 64 KiB read buffer, on HTTP/2 the 16 KiB header list `:path` counts in. Short
/// of that, a long target reaches the router like any other.
#[tokio::test]
async fn a_request_target_past_the_head_s_bound_is_refused_before_any_route() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let mut stream = connect(port).await;
    let target = format!("/server/ping?q={}", "a".repeat(12 * 1024));
    let _ = stream
        .write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
        .await;
    let (head, body) = read_answer(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(body, "pong");

    let mut stream = connect(port).await;
    let target = format!("/server/ping?q={}", "a".repeat(70 * 1024));
    // The server answers before it has read it all, so the tail may meet a reset.
    let _ = stream
        .write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
        .await;
    let head = read_head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 431"), "{head}");
    assert_no_route_answered(&head);

    let (client, connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    tokio::spawn(connection);
    let request = http::Request::get(format!(
        "http://127.0.0.1:{port}/server/ping?q={}",
        "a".repeat(17 * 1024)
    ))
    .body(())
    .expect("a request");
    assert_eq!(h2_answer(&client, request).await.status(), 431);
    cancel.cancel();
}

/// A `101` is a switch on an HTTP/1.1 connection alone: HTTP/2 has none and
/// HTTP/1.0 no `1xx`, so either is answered the opaque `500`, its defaults on
/// it, and an HTTP/2 connection serves on.
#[tokio::test]
async fn a_101_over_http2_or_to_an_http_1_0_request_is_answered_500() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let (client, connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let connection = tokio::spawn(connection);
    let request = http::Request::get(format!("http://127.0.0.1:{port}/server/switch"))
        .body(())
        .expect("a request");
    let answered = h2_answer(&client, request).await;
    assert_eq!(answered.status(), 500);
    assert_eq!(answered.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!connection.is_finished(), "the connection serves on");

    let mut stream = connect(port).await;
    let _ = stream
        .write_all(b"GET /server/switch HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await;
    let head = read_head(&mut stream).await;
    assert_eq!(head.split(' ').nth(1), Some("500"), "{head}");
    cancel.cancel();
}

/// A status that defines no content is sent none on either version, whatever its route wrote, and
/// no length but the one a `304` says its `200` has, which hyper keeps to itself over HTTP/1. A
/// client refuses an HTTP/2 stream holding either as malformed, and reads what follows an HTTP/1
/// head as the next answer.
#[tokio::test]
async fn a_status_defining_no_content_is_sent_none_over_http_1_and_2() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(HttpConfig::default()).await;
    let (client, connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let connection = tokio::spawn(connection);
    let mut kept = connect(port).await;
    for (path, status, h1_length, h2_length) in [
        ("no-content", 204, None, None),
        ("reset-content", 205, Some("0"), None),
        ("not-modified", 304, None, Some("5")),
    ] {
        let request = http::Request::get(format!("http://127.0.0.1:{port}/server/{path}"))
            .body(())
            .expect("a request");
        let answered = h2_answer(&client, request).await;
        assert_eq!(answered.status(), status);
        let length = answered.headers().get(header::CONTENT_LENGTH);
        let length = length.map(|length| length.to_str().expect("a length"));
        assert_eq!(length, h2_length, "{path}");
        let sent = answered.into_body().data().await;
        assert!(sent.is_none(), "{path}: {sent:?}");

        // The next answer on the connection starts where this head ends.
        let asked = format!("GET /server/{path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        kept.write_all(asked.as_bytes()).await.expect("written");
        let head = read_head(&mut kept).await.to_ascii_lowercase();
        assert_eq!(head.split(' ').nth(1), Some(&*status.to_string()), "{head}");
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "));
        assert_eq!(length, h1_length, "{head}");
    }
    assert!(!connection.is_finished(), "the connection serves on");
    cancel.cancel();
    let lines = logs.events_at(tracing::Level::INFO);
    let lines = lines.iter().filter(|line| line.message == "http.request");
    let bytes: Vec<_> = lines.map(|line| line.field("bytes")).collect();
    assert_eq!(bytes, vec![Some("0".to_owned()); 6]);
}

/// The answer to `request`, sent bodiless on a new stream of `client`'s
/// connection, within [`PATIENCE`].
async fn h2_answer(
    client: &h2::client::SendRequest<Bytes>,
    request: http::Request<()>,
) -> http::Response<h2::RecvStream> {
    let (response, _) = client
        .clone()
        .ready()
        .await
        .expect("a stream can open")
        .send_request(request, true)
        .expect("sent");
    tokio::time::timeout(PATIENCE, response)
        .await
        .expect("the stream ends")
        .expect("answered")
}

/// A head the transport wrote alone: no layer stamped it, and it carries no
/// problem document, so no route's answer and no route's document holds it.
#[track_caller]
fn assert_no_route_answered(head: &str) {
    let head = head.to_ascii_lowercase();
    for stamp in [
        "content-type: application/problem+json",
        "x-request-id",
        "traceparent",
        "x-content-type-options",
        "cache-control",
    ] {
        assert!(!head.contains(stamp), "{stamp} in {head}");
    }
}

/// A socket opens over HTTP/1.1: an HTTP/2 connection advertises no RFC 8441
/// extended CONNECT, which a WebSocket over its streams would need.
#[tokio::test]
async fn an_http2_connection_advertises_no_extended_connect() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let (client, mut connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let mut client = client.ready().await.expect("a stream can open");
    let request = http::Request::get(format!("http://127.0.0.1:{port}/server/ping"))
        .body(())
        .expect("a request");
    let (response, _) = client.send_request(request, true).expect("sent");
    // An answer means the server's SETTINGS came first.
    tokio::select! {
        response = response => assert_eq!(response.expect("answered").status(), 200),
        ended = &mut connection => panic!("the connection ended first: {ended:?}"),
    }
    assert!(!client.is_extended_connect_protocol_enabled());
    cancel.cancel();
}

/// A plaintext client speaking HTTP/2 from its first byte is served, and told
/// how many streams it may open at once.
#[tokio::test]
async fn h2_by_prior_knowledge_on_plaintext_reads_the_stream_cap() {
    let (port, cancel) = serve(HttpConfig::default()).await;
    let (client, mut connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let mut client = client.ready().await.expect("a stream can open");
    let request = http::Request::get(format!("http://127.0.0.1:{port}/server/ping"))
        .body(())
        .expect("a request");
    let (response, _) = client.send_request(request, true).expect("sent");
    let response = tokio::select! {
        response = response => response.expect("answered"),
        ended = &mut connection => panic!("the connection ended first: {ended:?}"),
    };
    assert_eq!(response.status(), 200);
    assert_eq!(
        connection.max_concurrent_send_streams(),
        200,
        "SETTINGS_MAX_CONCURRENT_STREAMS bounds what one connection runs at once",
    );
    cancel.cancel();
}

/// A round trip on a fresh connection: every connection opened before it has
/// been accepted, since the loop takes them from the backlog in order.
async fn accepted(port: u16) {
    let mut witness = request(port, "/server/ping").await;
    assert_eq!(answer(&mut witness).await, "pong");
}

/// Read one answer to `/server/ping` or `/server/hello` off a kept-alive
/// connection, its body included: the body the route answers.
async fn answer(stream: &mut TcpStream) -> String {
    let (head, body) = read_answer(stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    body
}

/// The server's deadlines, every other setting at its default.
fn deadlines(header_read: u64, idle: u64, send: u64) -> HttpConfig {
    HttpConfig {
        header_read_timeout: Duration::from_secs(header_read),
        idle_timeout: Duration::from_secs(idle),
        send_timeout: Duration::from_secs(send),
        ..HttpConfig::default()
    }
}

/// Plaintext, where the version sniff is the first thing read: a client that
/// opens a connection and sends nothing loses it at the head deadline, counted
/// from accept.
#[tokio::test]
async fn a_socket_that_sends_nothing_is_closed_at_the_head_deadline() {
    let (port, cancel) = serve(deadlines(5, 60, 60)).await;
    let clock = StillClock::hold();
    let mut silent = connect(port).await;
    accepted(port).await;

    clock.pass(Duration::from_secs(4)).await;
    assert!(
        still_open(&clock, &mut silent).await,
        "inside the head deadline"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    assert_eq!(read_to_end(&mut silent).await, "", "closed, not answered");
    cancel.cancel();
}

/// Each byte of a head is progress hyper would wait on; the deadline is the
/// head's, counted from accept, so trickling it buys nothing.
#[tokio::test]
async fn a_head_sent_a_byte_at_a_time_is_cut_at_the_head_deadline() {
    let (port, cancel) = serve(deadlines(5, 60, 60)).await;
    let clock = StillClock::hold();
    let mut slow = connect(port).await;
    accepted(port).await;

    for byte in b"GET /server/ping".iter().take(4) {
        slow.write_all(&[*byte]).await.expect("a byte is sent");
        clock.pass(Duration::from_secs(1)).await;
    }
    assert!(
        still_open(&clock, &mut slow).await,
        "inside the head deadline"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    assert_eq!(
        read_to_end(&mut slow).await,
        "",
        "cut before a head was read"
    );
    cancel.cancel();
}

/// An idle kept-alive connection waits for the idle deadline, not the head
/// one: a request after three idle seconds is answered on it, and it closes
/// five idle seconds after its last answer.
#[tokio::test]
async fn an_idle_keep_alive_connection_lives_until_the_idle_deadline_not_the_head_one() {
    let (port, cancel) = serve(deadlines(1, 5, 60)).await;
    let clock = StillClock::hold();
    let mut client = request(port, "/server/ping").await;
    assert_eq!(answer(&mut client).await, "pong");

    clock.pass(Duration::from_secs(3)).await;
    ask(&mut client, "/server/hello").await;
    assert_eq!(
        answer(&mut client).await,
        "hello",
        "still served after 3 s idle"
    );

    clock.pass(Duration::from_secs(4)).await;
    assert!(
        still_open(&clock, &mut client).await,
        "inside the idle deadline"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    assert_eq!(
        read_to_end(&mut client).await,
        "",
        "closed at the idle deadline"
    );
    cancel.cancel();
}

/// On HTTP/1 the first byte read while idle starts a head, which then has the
/// head deadline, far inside the idle one.
#[tokio::test]
async fn a_slow_head_after_an_idle_period_is_cut_at_the_head_deadline() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(deadlines(2, 60, 60)).await;
    let clock = StillClock::hold();
    let mut client = request(port, "/server/ping").await;
    assert_eq!(answer(&mut client).await, "pong");
    clock.pass(Duration::from_secs(5)).await;

    client
        .write_all(b"GET /server/hello HTTP/1.1\r\n")
        .await
        .expect("half a head is sent");
    clock.pass(Duration::from_secs(1)).await;
    assert!(
        still_open(&clock, &mut client).await,
        "inside the head deadline"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    assert_eq!(
        read_to_end(&mut client).await,
        "",
        "cut before the head ended"
    );
    let cut = logs.expect_one(
        nest_rs_http::target::HTTP,
        "a connection outlived its phase deadline; it is closed",
    );
    assert_eq!(cut.field("client_ip").as_deref(), Some("127.0.0.1"));
    cancel.cancel();
}

/// A request still in flight when the first head's deadline passes leaves no
/// longer span behind it: a slow head after its answer is cut at the head
/// deadline, far inside the idle one.
#[tokio::test]
async fn a_slow_head_after_a_request_outliving_the_first_head_deadline_is_cut_at_its_own() {
    let (port, cancel) = serve(deadlines(2, 60, 60)).await;
    let clock = StillClock::hold();
    let mut client = request(port, "/server/slow").await;
    tokio::time::timeout(PATIENCE, SLOW_RUNS.notified())
        .await
        .expect("the slow route runs");
    clock.pass(SLOW + Duration::from_secs(1)).await;
    assert_eq!(answer(&mut client).await, "slow");

    client
        .write_all(b"GET /server/hello HTTP/1.1\r\n")
        .await
        .expect("half a head is sent");
    clock.pass(Duration::from_secs(1)).await;
    assert!(
        still_open(&clock, &mut client).await,
        "inside the head deadline"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    assert_eq!(
        read_to_end(&mut client).await,
        "",
        "cut before the head ended"
    );
    cancel.cancel();
}

/// Two requests in one write are answered in the order they were sent, the
/// second one's head read while the first was in flight.
#[tokio::test]
async fn pipelined_requests_are_answered_in_order() {
    let (port, cancel) = serve(deadlines(1, 5, 60)).await;
    let mut client = connect(port).await;
    client
        .write_all(
            b"GET /server/ping HTTP/1.1\r\nHost: localhost\r\n\r\n\
              GET /server/hello HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .await
        .expect("both requests are sent");
    assert_eq!(answer(&mut client).await, "pong");
    assert_eq!(answer(&mut client).await, "hello");
    cancel.cancel();
}

/// An HTTP/2 connection opening no stream is idle once its preface is read: it
/// lives past the head deadline and is sent `GOAWAY` at the idle one.
#[tokio::test]
async fn an_h2_connection_with_no_stream_receives_goaway_at_the_idle_deadline() {
    let (port, cancel) = serve(deadlines(2, 5, 60)).await;
    let clock = StillClock::hold();
    let (client, mut connection) = h2::client::handshake(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    let mut ping = connection.ping_pong().expect("the ping handle");
    let connection = tokio::spawn(connection);
    // A PING is no stream: its answer only proves the preface was read.
    ping.ping(h2::Ping::opaque())
        .await
        .expect("the server answers a PING");

    clock.pass(Duration::from_secs(4)).await;
    assert!(
        !connection.is_finished(),
        "past the head deadline, inside the idle one"
    );
    clock.pass(Duration::from_secs(1) + PAST).await;
    let ended = tokio::time::timeout(PATIENCE, connection)
        .await
        .expect("the connection ends at the idle deadline")
        .expect("its task does not panic");
    assert!(ended.is_ok(), "ended by GOAWAY, not cut: {ended:?}");
    let refused = client
        .ready()
        .await
        .expect_err("no stream opens on a connection that went away");
    assert!(refused.is_go_away(), "{refused}");
    assert_eq!(refused.reason(), Some(h2::Reason::NO_ERROR), "{refused}");
    cancel.cancel();
}

/// `GET /server/large` on a connection whose receive buffer is 4 KiB, its
/// response head read: from here the server writes into full buffers.
async fn large_download(port: u16) -> TcpStream {
    let mut stream = small_window(port).await;
    ask(&mut stream, "/server/large").await;
    let head = tokio::time::timeout(PATIENCE, read_head(&mut stream))
        .await
        .expect("the download starts");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    stream
}

/// Read `stream` until its end, a reset counted as one; how many bytes came.
async fn drained(stream: &mut TcpStream) -> usize {
    let mut total = 0;
    let mut chunk = vec![0_u8; 64 * 1024];
    loop {
        match tokio::time::timeout(PATIENCE, stream.read(&mut chunk)).await {
            Ok(Ok(0)) => return total,
            Ok(Ok(read)) => total += read,
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionReset => return total,
            Ok(Err(error)) => panic!("the socket failed rather than ending: {error}"),
            Err(_) => panic!("the server never ended the download"),
        }
    }
}

/// A peer that stops reading parks the server's write; past the send deadline
/// the connection is dropped and its place under the cap frees, unasked, with
/// one `warn`.
#[tokio::test]
async fn a_peer_that_stops_reading_is_disconnected_at_the_send_deadline() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(HttpConfig {
        max_concurrent_connections: 1,
        ..deadlines(30, 75, 2)
    })
    .await;
    let clock = StillClock::hold();
    let mut stalled = large_download(port).await;

    clock.pass(Duration::from_secs(3 * 2)).await;
    let mut next = request(port, "/server/ping").await;
    let head = tokio::time::timeout(PATIENCE, read_head(&mut next))
        .await
        .expect("answered once the stalled connection is gone");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    let read = drained(&mut stalled).await;
    assert!(read < LARGE, "the download was cut, {read} bytes in");
    let cut = logs.expect_one(nest_rs_http::target::HTTP, SEND_CUT);
    assert_eq!(cut.level, "warn");
    assert_eq!(cut.field("send_timeout_ms").as_deref(), Some("2000"));
    assert_eq!(cut.field("client_ip").as_deref(), Some("127.0.0.1"));
    cancel.cancel();
}

/// A reader taking a few megabytes, then nothing for most of the send
/// deadline, again and again, outlasts the deadline many times over: it is
/// counted between two writes.
#[tokio::test]
async fn a_slow_but_steady_reader_is_not() {
    let (port, cancel) = serve(deadlines(30, 75, 2)).await;
    let clock = StillClock::hold();
    let mut reader = large_download(port).await;
    let mut chunk = vec![0_u8; 64 * 1024];

    for _ in 0..4 {
        // Far more than the kernel buffers hold, so the server wrote meanwhile.
        let mut taken = 0;
        while taken < 8 * 1024 * 1024 {
            let read = tokio::time::timeout(PATIENCE, reader.read(&mut chunk))
                .await
                .expect("the download flows")
                .expect("readable");
            assert!(
                read > 0,
                "the server ended the download {taken} bytes into a pass"
            );
            taken += read;
        }
        clock.advance(Duration::from_millis(1500)).await;
    }
    let read = tokio::time::timeout(PATIENCE, reader.read(&mut chunk))
        .await
        .expect("the download still flows")
        .expect("readable");
    assert!(read > 0, "still served after 6 s of a 2 s send deadline");
    cancel.cancel();
}

/// At a cap of one, a connection held alone, then connections coming one after
/// another, each closed before the next, never wait on the cap: neither line is
/// filed.
#[tokio::test]
async fn connections_coming_one_after_another_at_a_cap_of_one_file_neither_line() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(HttpConfig {
        max_concurrent_connections: 1,
        ..HttpConfig::default()
    })
    .await;
    for _ in 0..3 {
        let mut client = request(port, "/server/ping").await;
        assert_eq!(answer(&mut client).await, "pong");
        tokio::time::sleep(HELD_BACK).await;
        logs.expect_none(nest_rs_http::target::HTTP, CAP_REACHED);
        client.shutdown().await.expect("the client closes");
        assert_eq!(
            read_to_end(&mut client).await,
            "",
            "the server closes in turn"
        );
    }
    logs.expect_none(nest_rs_http::target::HTTP, CAP_REACHED);
    logs.expect_none(nest_rs_http::target::HTTP, CAP_LEFT);
    cancel.cancel();
}

/// Connections queued behind a cap of one are served one after the other
/// under one `warn`, and one `info` follows once the queue is empty — not a
/// pair per connection.
#[tokio::test]
async fn connections_queued_at_the_cap_file_one_warn_and_one_info_for_the_episode() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(HttpConfig {
        max_concurrent_connections: 1,
        ..HttpConfig::default()
    })
    .await;
    let mut held = request(port, "/server/ping").await;
    assert_eq!(answer(&mut held).await, "pong");
    let mut queued = Vec::new();
    for _ in 0..3 {
        queued.push(request(port, "/server/hello").await);
    }

    drop(held);
    for mut next in queued {
        assert_eq!(answer(&mut next).await, "hello", "served in its turn");
        logs.expect_none(nest_rs_http::target::HTTP, CAP_LEFT);
    }
    wait_until(PATIENCE, || {
        !logs.find(nest_rs_http::target::HTTP, CAP_LEFT).is_empty()
    })
    .await;
    let left = logs.expect_one(nest_rs_http::target::HTTP, CAP_LEFT);
    assert_eq!(left.level, "info");
    let reached = logs.expect_one(nest_rs_http::target::HTTP, CAP_REACHED);
    assert_eq!(reached.level, "warn");
    cancel.cancel();
}

/// An HTTP/2 client by prior knowledge whose streams open with `stream_window`
/// bytes of window and whose connection has plenty, so one stream's window
/// holds back no other; its connection runs on a task of its own.
async fn h2_client(
    port: u16,
    stream_window: u32,
) -> (
    h2::client::SendRequest<Bytes>,
    JoinHandle<Result<(), h2::Error>>,
) {
    let (client, connection) = h2::client::Builder::new()
        .initial_window_size(stream_window)
        .initial_connection_window_size(64 * 1024 * 1024)
        .handshake::<_, Bytes>(connect(port).await)
        .await
        .expect("the HTTP/2 preface is accepted");
    (client, tokio::spawn(connection))
}

/// `GET path` on a new stream of `client`, its `200` head read: the body to come.
async fn h2_get(client: &h2::client::SendRequest<Bytes>, port: u16, path: &str) -> h2::RecvStream {
    let mut client = client.clone().ready().await.expect("a stream can open");
    let request = http::Request::get(format!("http://127.0.0.1:{port}{path}"))
        .body(())
        .expect("a request");
    let (response, _) = client.send_request(request, true).expect("sent");
    let response = tokio::time::timeout(PATIENCE, response)
        .await
        .expect("the head comes")
        .expect("answered");
    assert_eq!(response.status(), 200);
    response.into_body()
}

/// Read what came of `body`, releasing no window, up to the error that ends it.
async fn reset(body: &mut h2::RecvStream) -> h2::Error {
    loop {
        match tokio::time::timeout(PATIENCE, body.data()).await {
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => return error,
            Ok(None) => panic!("the stream ended rather than being reset"),
            Err(_) => panic!("the stream was never reset"),
        }
    }
}

/// On HTTP/2 a peer that reads its connection but grants a stream no window
/// parks that stream with no write waiting on the socket: past the send
/// deadline the stream is reset, one `warn` says so, and the connection serves
/// its other streams on.
#[tokio::test]
async fn an_h2_stream_whose_window_is_withheld_is_reset_at_the_send_deadline() {
    let logs = LogCapture::install();
    let (port, cancel) = serve(deadlines(30, 75, 2)).await;
    let clock = StillClock::hold();
    let (client, connection) = h2_client(port, 16 * 1024).await;
    let mut parked = h2_get(&client, port, "/server/endless").await;

    clock.pass(Duration::from_secs(3)).await;
    let error = reset(&mut parked).await;
    assert_eq!(error.reason(), Some(h2::Reason::CANCEL), "{error}");
    let cut = logs.expect_one(nest_rs_http::target::HTTP, SEND_CUT);
    assert_eq!(cut.field("client_ip").as_deref(), Some("127.0.0.1"));
    assert_eq!(cut.level, "warn");
    assert_eq!(cut.field("send_timeout_ms").as_deref(), Some("2000"));

    let mut pong = h2_get(&client, port, "/server/ping").await;
    let mut body = Vec::new();
    while let Some(frame) = tokio::time::timeout(PATIENCE, pong.data())
        .await
        .expect("the body comes")
    {
        body.extend_from_slice(&frame.expect("data"));
    }
    assert_eq!(body, b"pong");
    assert!(!connection.is_finished(), "the connection serves on");
    cancel.cancel();
}

/// A body answered in one chunk is handed to HTTP/2 a piece at a time, so a
/// download whose window is withheld is reset at the send deadline too, rather
/// than left to the connection once its handler is done.
#[tokio::test]
async fn an_h2_download_in_one_chunk_whose_window_is_withheld_is_reset_at_the_send_deadline() {
    let (port, cancel) = serve(deadlines(30, 75, 2)).await;
    let clock = StillClock::hold();
    let (client, _connection) = h2_client(port, 16 * 1024).await;
    let mut parked = h2_get(&client, port, "/server/large").await;

    clock.pass(Duration::from_secs(3)).await;
    let error = reset(&mut parked).await;
    assert_eq!(error.reason(), Some(h2::Reason::CANCEL), "{error}");
    cancel.cancel();
}

/// A download in one chunk stays in flight while its reader takes it, slowly
/// but steadily: the idle deadline never sees its connection idle.
#[tokio::test]
async fn an_h2_download_in_one_chunk_read_steadily_outlives_the_idle_deadline() {
    let (port, cancel) = serve(deadlines(30, 3, 2)).await;
    let clock = StillClock::hold();
    let (client, _connection) = h2_client(port, 1024 * 1024).await;
    let mut download = h2_get(&client, port, "/server/large").await;

    for _ in 0..4 {
        let mut taken = 0;
        while taken < 8 * 1024 * 1024 {
            let chunk = tokio::time::timeout(PATIENCE, download.data())
                .await
                .expect("the download flows")
                .expect("not ended")
                .expect("not reset");
            taken += chunk.len();
            download
                .flow_control()
                .release_capacity(chunk.len())
                .expect("window released");
        }
        clock.advance(Duration::from_millis(1500)).await;
    }
    let chunk = tokio::time::timeout(PATIENCE, download.data())
        .await
        .expect("the download still flows")
        .expect("not ended")
        .expect("not reset");
    assert!(
        !chunk.is_empty(),
        "still served after 6 s of a 3 s idle deadline"
    );
    cancel.cancel();
}

/// A response whose last bytes wait on a window the peer withholds is reset at
/// the send deadline like any other part of it: no tail is left in h2's buffer
/// to go out under the idle deadline once the handler is done.
#[tokio::test]
async fn an_h2_response_whose_tail_waits_on_a_withheld_window_is_reset_at_the_send_deadline() {
    let clock = StillClock::hold();
    for path in ["/server/tail", "/server/tail-stream"] {
        let (port, cancel) = serve(deadlines(30, 75, 2)).await;
        let (client, _connection) = h2_client(port, 16 * 1024).await;
        let mut parked = h2_get(&client, port, path).await;

        clock.pass(Duration::from_secs(3)).await;
        let error = reset(&mut parked).await;
        assert_eq!(error.reason(), Some(h2::Reason::CANCEL), "{path}: {error}");
        cancel.cancel();
    }
}
