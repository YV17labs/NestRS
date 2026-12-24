//! Covers `src/client.rs` — the authorize URL, the exchange's checks, and every
//! call against a provider served over TLS by an in-process double whose
//! certificate a `TestAuthority` issued.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use base64::Engine as _;
use nest_rs_authn::AuthError;
use nest_rs_config::{ClientTls, Config, ConfigService, Namespaced, var_name};
use nest_rs_core::{App, Correlation, module};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};
use nest_rs_http::{IntoResponse as _, header};
use nest_rs_oauth_client::{
    AuthorizationRedirect, AuthorizationResponse, OAuthClient, OAuthClientConfig,
    OAuthClientModule, TARGET, TokenSet,
};
use nest_rs_testing::{LogCapture, TestAuthority, TestCertificate};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::config::valid_config;

fn client() -> OAuthClient {
    OAuthClient::new(valid_config(), crate::encrypter()).expect("client builds")
}

/// The transaction `redirect` answers with, read off its `Set-Cookie` as a
/// browser sends it back.
fn transaction_of(redirect: AuthorizationRedirect) -> String {
    let answered = redirect.into_response();
    let cookie = answered.headers()[header::SET_COOKIE]
        .to_str()
        .expect("ASCII");
    OAuthClient::transaction_from([cookie])
        .expect("the redirect sets its transaction")
        .to_owned()
}

/// The `state` `redirect` sends the provider, which its response repeats.
fn state_of(redirect: &AuthorizationRedirect) -> String {
    redirect
        .url()
        .split(['?', '&'])
        .find_map(|pair| pair.strip_prefix("state="))
        .expect("the redirect carries its state")
        .to_owned()
}

#[test]
fn authorize_url_carries_client_scope_and_pkce_and_a_transaction() {
    let auth = client().authorize("acme", None).expect("authorize");

    let url = auth.url().to_owned();
    assert!(url.starts_with("https://provider.example/authorize?"));
    assert!(url.contains("client_id=demo-client"));
    assert!(url.contains("scope=read%3Auser"));
    assert!(url.contains("code_challenge="));
    assert!(url.contains("code_challenge_method=S256"));

    assert!(!state_of(&auth).is_empty());
    assert!(!transaction_of(auth).is_empty());
}

/// What a browser, or whoever reads its cookies, sees of a flow: nothing, once
/// decoded as well.
#[test]
fn the_transaction_cookie_shows_nothing_of_the_flow() {
    let client = client();
    let auth = client
        .authorize("acme", Some("https://mcp.example.com/mcp"))
        .expect("authorize");
    let state = state_of(&auth);
    let transaction = transaction_of(auth);
    let shown: Vec<u8> = transaction
        .split('.')
        .flat_map(|part| {
            let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(part)
                .unwrap_or_default();
            [part.as_bytes().to_vec(), decoded].concat()
        })
        .collect();
    let response = client
        .callback("acme", &transaction, &format!("code={CODE}&state={state}"))
        .expect("the callback reads the transaction back");
    for hidden in [
        state.as_str(),
        response.pkce_verifier().expose_secret(),
        "https://mcp.example.com/mcp",
    ] {
        assert!(
            !shown
                .windows(hidden.len())
                .any(|bytes| bytes == hidden.as_bytes()),
            "{hidden:?} is read off {transaction}"
        );
    }
}

/// A provider asking for a parameter this client does not send — Google's
/// `access_type=offline` for a refresh token, `prompt=consent` to ask the
/// consent again — is set under the parameter's own name, and the request
/// carries it beside the client's own.
#[test]
fn the_authorization_parameters_a_deployment_sets_reach_the_provider() {
    let env = ConfigService::with_vars(
        OAuthClientConfig::NAMESPACE,
        [(
            "AUTHORIZATION_PARAMETERS",
            r#"{"access_type":"offline","prompt":"consent","ui_locales":"fr en"}"#,
        )],
    );
    let config = OAuthClientConfig::from_env(&env, valid_config()).expect("the variable reads");

    let url = OAuthClient::new(config, crate::encrypter())
        .expect("client builds")
        .authorize("acme", None)
        .expect("authorize")
        .url()
        .to_owned();

    let pairs: Vec<&str> = url.split(['?', '&']).skip(1).collect();
    for sent in ["access_type=offline", "prompt=consent", "ui_locales=fr+en"] {
        assert!(pairs.contains(&sent), "{sent}: {url}");
    }
    assert!(pairs.contains(&"client_id=demo-client"), "{url}");
    assert_eq!(
        pairs
            .iter()
            .filter(|pair| pair.starts_with("state="))
            .count(),
        1,
        "{url}"
    );
}

#[tokio::test]
async fn a_callback_refuses_a_state_that_does_not_match_the_transaction() {
    let logs = LogCapture::install();
    let client = client();
    let auth = client.authorize("acme", None).expect("authorize");

    let Err(err) = client.callback(
        "acme",
        &transaction_of(auth),
        "code=some-code&state=not-the-csrf",
    ) else {
        panic!("state mismatch is rejected");
    };
    assert!(matches!(err, AuthError::Failed { .. }));

    let event = logs.expect_one(TARGET, "OAuth callback rejected");
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("reason").as_deref(),
        Some("csrf_state_mismatch")
    );
}

/// What a browser may send back in place of the cookie it was given: one
/// altered, one another deployment wrote, and the signed token a release before
/// this one set.
#[test]
fn a_transaction_this_app_did_not_write_is_refused_and_said_once() {
    let client = client();
    let elsewhere = Encrypter::new(&EncryptionConfig {
        key: Some(EncryptionKey::new([8; 32])),
        ..EncryptionConfig::default()
    });
    let elsewhere = OAuthClient::new(valid_config(), elsewhere).expect("client builds");
    let written = transaction_of(client.authorize("acme", None).expect("authorize"));
    let altered = match written.strip_suffix('A') {
        Some(rest) => format!("{rest}Q"),
        None => format!("{}A", &written[..written.len() - 1]),
    };
    for foreign in [
        altered,
        transaction_of(elsewhere.authorize("acme", None).expect("authorize")),
        "eyJ0eXAiOiJucnMtb2F1dGgtdHgrand0In0.eyJwcm92aWRlciI6ImFjbWUifQ.c2lnbmF0dXJl".to_owned(),
        "forged".to_owned(),
    ] {
        let logs = LogCapture::install();

        let Err(err) = client.callback("acme", &foreign, "code=some-code&state=agreed-state")
        else {
            panic!("{foreign}: a transaction this app did not write");
        };

        assert!(matches!(err, AuthError::Failed { .. }), "{err}");
        let event = logs.expect_one(TARGET, "OAuth callback rejected");
        assert_eq!(
            event.level, "warn",
            "a forged cookie is a security event, not a debug line",
        );
        assert_eq!(
            event.field("reason").as_deref(),
            Some("invalid_transaction")
        );
        let chain = event.field("error").expect("the chain");
        assert!(
            chain.contains("the OAuth transaction cookie cannot be read: the value"),
            "{chain}"
        );
        assert!(!format!("{event:?}").contains(&foreign), "{event:?}");
    }
}

/// Two apps on one ring, each registered at the provider under a callback of its
/// own: neither ends a flow the other began, so a resource one allows never
/// reaches the other's token.
#[test]
fn a_flow_begun_at_another_app_on_the_same_keys_is_refused() {
    let elsewhere = OAuthClientConfig {
        redirect_url: "https://admin.example/callback".into(),
        ..valid_config()
    };
    let elsewhere = OAuthClient::new(elsewhere, crate::encrypter()).expect("client builds");
    let begun = elsewhere
        .authorize("acme", Some("https://admin.example/api"))
        .expect("authorize");
    let query = format!("code={CODE}&state={}", state_of(&begun));
    let transaction = transaction_of(begun);
    let logs = LogCapture::install();

    let Err(refused) = client().callback("acme", &transaction, &query) else {
        panic!("a flow another app began ended here");
    };

    assert!(matches!(refused, AuthError::Failed { .. }), "{refused}");
    let line = logs.expect_one(TARGET, "OAuth callback rejected");
    assert_eq!(line.field("reason").as_deref(), Some("provider_mismatch"));
    let ended = elsewhere
        .callback("acme", &transaction, &query)
        .expect("the app that began the flow ends it");
    assert_eq!(ended.resource(), Some("https://admin.example/api"));
}

/// Secrets a failed call must never repeat.
const CLIENT_SECRET: &str = "client-secret-never-quoted";
const CODE: &str = "authorization-code-never-quoted";
const ACCESS_TOKEN: &str = "access-token-never-quoted";
const QUERY_SECRET: &str = "query-key-never-quoted";

/// The authority every double's certificate chains to, and a client trusts
/// only through `TLS_CA_CERT`: the system's store does not hold it.
static AUTHORITY: LazyLock<TestAuthority> = LazyLock::new(TestAuthority::new);

static CERTIFICATE: LazyLock<TestCertificate> = LazyLock::new(|| AUTHORITY.server(&["127.0.0.1"]));

/// What a double does with each request it reads.
#[derive(Clone)]
enum Behaviour {
    /// Holds the connection and never answers; the clock stops at the first
    /// request read, so the `CALL_TIMEOUT` wait is free.
    Silent,
    /// Writes this raw HTTP/1.1 answer, then closes.
    Answer(String),
    /// Streams a `200` of this many bytes, chunked and with no
    /// `Content-Length`, counting the bytes the client took.
    Chunked(usize),
}

/// An OAuth provider over TLS on loopback, one request per connection, every
/// request it reads counted and its `traceparent` kept.
struct Provider {
    addr: SocketAddr,
    requests: Arc<AtomicUsize>,
    traceparents: Arc<Mutex<Vec<Option<String>>>>,
    written: Arc<AtomicUsize>,
    ended: Arc<AtomicBool>,
}

impl Provider {
    async fn serving(behaviour: Behaviour) -> Self {
        Self::serving_to(behaviour, None).await
    }

    /// A provider requiring a client certificate `clients` issued when it names
    /// an authority.
    async fn serving_to(behaviour: Behaviour, clients: Option<&TestAuthority>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let addr = listener.local_addr().expect("its address");
        let requests = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&requests);
        let traceparents = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&traceparents);
        let written = Arc::new(AtomicUsize::new(0));
        let taken = Arc::clone(&written);
        let ended = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&ended);
        let acceptor = CERTIFICATE.acceptor(clients);
        let paused = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, behaviour, counted, kept, taken, stopped, paused) = (
                    acceptor.clone(),
                    behaviour.clone(),
                    Arc::clone(&counted),
                    Arc::clone(&kept),
                    Arc::clone(&taken),
                    Arc::clone(&stopped),
                    Arc::clone(&paused),
                );
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(stream).await else {
                        return;
                    };
                    let mut head = Vec::new();
                    let mut buf = [0_u8; 4096];
                    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                        match tls.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => head.extend_from_slice(&buf[..read]),
                        }
                    }
                    counted.fetch_add(1, Ordering::SeqCst);
                    kept.lock()
                        .expect("the traceparents")
                        .push(traceparent_of(&head));
                    match behaviour {
                        Behaviour::Silent => {
                            if !paused.swap(true, Ordering::SeqCst) {
                                tokio::time::pause();
                            }
                            std::future::pending::<()>().await;
                        }
                        Behaviour::Answer(answer) => {
                            let _ = tls.write_all(answer.as_bytes()).await;
                            let _ = tls.shutdown().await;
                        }
                        Behaviour::Chunked(size) => {
                            stream_chunked(&mut tls, size, &taken).await;
                            stopped.store(true, Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        Self {
            addr,
            requests,
            traceparents,
            written,
            ended,
        }
    }

    /// A provider answering every request with `status_line`, `headers` and
    /// `body`.
    async fn answering(status_line: &str, headers: &[(&str, String)], body: &str) -> Self {
        let mut answer = format!(
            "HTTP/1.1 {status_line}\r\ncontent-length: {}\r\nconnection: close\r\n",
            body.len()
        );
        for (name, value) in headers {
            answer.push_str(&format!("{name}: {value}\r\n"));
        }
        answer.push_str("\r\n");
        answer.push_str(body);
        Self::serving(Behaviour::Answer(answer)).await
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    /// The `traceparent` each request read carried, in the order read.
    fn traceparents(&self) -> Vec<Option<String>> {
        self.traceparents.lock().expect("the traceparents").clone()
    }

    /// The body bytes a [`Behaviour::Chunked`] double got written.
    fn written(&self) -> usize {
        self.written.load(Ordering::SeqCst)
    }

    /// Whether a [`Behaviour::Chunked`] double stopped writing, the whole body
    /// written or the connection gone.
    fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

/// A `200` of `size` body bytes, chunked, each chunk counted in `taken` once
/// written.
async fn stream_chunked(
    tls: &mut (impl tokio::io::AsyncWrite + Unpin),
    size: usize,
    taken: &AtomicUsize,
) {
    let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                transfer-encoding: chunked\r\nconnection: close\r\n\r\n";
    if tls.write_all(head.as_bytes()).await.is_err() {
        return;
    }
    let chunk = [b' '; 16 * 1024];
    let mut left = size;
    while left > 0 {
        let part = &chunk[..left.min(chunk.len())];
        let framed = [format!("{:x}\r\n", part.len()).as_bytes(), part, b"\r\n"].concat();
        if tls.write_all(&framed).await.is_err() || tls.flush().await.is_err() {
            return;
        }
        taken.fetch_add(part.len(), Ordering::SeqCst);
        left -= part.len();
    }
    let _ = tls.write_all(b"0\r\n\r\n").await;
    let _ = tls.shutdown().await;
}

/// A client whose every endpoint is on `addr`, each URL carrying
/// [`QUERY_SECRET`] in its query, trusting [`AUTHORITY`].
fn client_for(addr: SocketAddr) -> OAuthClient {
    OAuthClient::new(
        endpoints_on(addr, AUTHORITY.client_tls()),
        crate::encrypter(),
    )
    .expect("client builds")
}

fn endpoints_on(addr: SocketAddr, tls: ClientTls) -> OAuthClientConfig {
    OAuthClientConfig {
        client_secret: CLIENT_SECRET.into(),
        token_url: format!("https://{addr}/token?key={QUERY_SECRET}"),
        userinfo_url: format!("https://{addr}/userinfo?key={QUERY_SECRET}"),
        tls,
        ..valid_config()
    }
}

/// The sentence a provider's outage is reported under — the detail and its
/// cause beneath the constant — checked to quote no secret anywhere in the
/// line.
fn unavailable_sentence_of(error: &AuthError, extra: &[&str]) -> String {
    let AuthError::Unavailable { .. } = error else {
        panic!("a provider that gave no answer is unavailable, not a failed sign-in: {error:?}");
    };
    said_beneath(error, extra)
}

/// The sentence a provider's refusal is reported under, checked the same way.
fn sentence_of(error: &AuthError, extra: &[&str]) -> String {
    let AuthError::Failed { .. } = error else {
        panic!("a provider that answered and refused is a failed authentication: {error:?}");
    };
    said_beneath(error, extra)
}

/// What the operator's line says below `error`'s constant, once the whole
/// line is shown to quote none of the call's secrets.
fn said_beneath(error: &AuthError, extra: &[&str]) -> String {
    secret_free(&nest_rs_core::error_message(error), extra);
    let detail = std::error::Error::source(error).expect("the detail beneath the constant");
    nest_rs_core::error_message(detail)
}

/// `sentence`, once shown to quote none of the call's secrets (`extra`: this call's own).
fn secret_free(sentence: &str, extra: &[&str]) -> String {
    for secret in [CLIENT_SECRET, CODE, ACCESS_TOKEN, QUERY_SECRET]
        .iter()
        .chain(extra)
    {
        assert!(
            !sentence.contains(secret),
            "the sentence must not quote {secret:?}: {sentence}"
        );
    }
    sentence.to_owned()
}

/// Await `call` for twice `bound` and no longer, so an unbounded client fails here.
async fn within_twice<T>(
    bound: std::time::Duration,
    call: impl std::future::Future<Output = T>,
) -> T {
    tokio::time::timeout(bound * 2, call)
        .await
        .unwrap_or_else(|_| panic!("no answer within twice the bound ({bound:?})"))
}

#[tokio::test]
async fn an_exchange_the_provider_never_answers_fails_at_the_call_timeout() {
    let provider = Provider::serving(Behaviour::Silent).await;
    let addr = provider.addr;
    let client = client_for(addr);
    let response = matched(&client);
    let verifier = response.pkce_verifier().expose_secret().clone();

    let sent = tokio::time::Instant::now();
    let Err(error) = within_twice(OAuthClient::CALL_TIMEOUT, client.exchange(response)).await
    else {
        panic!("a provider that never answers cannot complete the exchange");
    };
    let waited = sent.elapsed();

    assert!(
        waited >= OAuthClient::CALL_TIMEOUT,
        "failed at the bound, not before: {waited:?}"
    );
    assert_eq!(
        unavailable_sentence_of(&error, &[&verifier]),
        format!(
            "the OAuth provider's token endpoint (https://{addr}/token) did not answer within {:?}",
            OAuthClient::CALL_TIMEOUT
        ),
    );
}

#[tokio::test]
async fn a_userinfo_read_the_provider_never_answers_fails_at_the_call_timeout() {
    let provider = Provider::serving(Behaviour::Silent).await;
    let addr = provider.addr;
    let client = client_for(addr);

    let sent = tokio::time::Instant::now();
    let error = within_twice(
        OAuthClient::CALL_TIMEOUT,
        client.userinfo::<serde_json::Value>(ACCESS_TOKEN),
    )
    .await
    .expect_err("a provider that never answers returns no profile");

    assert!(sent.elapsed() >= OAuthClient::CALL_TIMEOUT);
    assert_eq!(
        unavailable_sentence_of(&error, &[]),
        format!(
            "the OAuth provider's userinfo endpoint (https://{addr}/userinfo) did not answer within {:?}",
            OAuthClient::CALL_TIMEOUT
        ),
    );
}

#[tokio::test]
async fn a_fetch_the_provider_never_answers_fails_at_the_call_timeout() {
    let provider = Provider::serving(Behaviour::Silent).await;
    let addr = provider.addr;
    let client = client_for(addr);

    let sent = tokio::time::Instant::now();
    let error = within_twice(
        OAuthClient::CALL_TIMEOUT,
        client.fetch::<serde_json::Value>(
            &format!("https://{addr}/user/emails?key={QUERY_SECRET}"),
            ACCESS_TOKEN,
        ),
    )
    .await
    .expect_err("a provider that never answers returns nothing");

    assert!(sent.elapsed() >= OAuthClient::CALL_TIMEOUT);
    assert_eq!(
        unavailable_sentence_of(&error, &[]),
        format!(
            "the OAuth provider's endpoint (https://{addr}/user/emails) did not answer within {:?}",
            OAuthClient::CALL_TIMEOUT
        ),
    );
}

/// A refused connection says why, without the URL reqwest would have quoted whole.
#[tokio::test]
async fn a_refused_connection_names_the_endpoint_and_the_cause() {
    let addr = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.local_addr().expect("a bound address")
    };
    let client = client_for(addr);

    let error = client
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("nothing listens there");
    let sentence = unavailable_sentence_of(&error, &[]);
    assert!(
        sentence.starts_with(&format!(
            "the OAuth provider's userinfo endpoint (https://{addr}/userinfo) could not be called: "
        )),
        "{sentence}"
    );
    assert!(
        !sentence.contains("for url"),
        "reqwest's own URL is taken out: {sentence}"
    );
    let printed = nest_rs_testing::printed(&error);
    assert!(
        !printed.contains("for url") && !printed.contains("Url {"),
        "no reader of the failure reads reqwest's URL: {printed}"
    );
    assert!(!printed.contains(ACCESS_TOKEN), "{printed}");
}

#[tokio::test]
async fn a_read_answered_with_an_error_status_names_the_endpoint_and_the_status() {
    let provider = Provider::answering("401 Unauthorized", &[], "").await;
    let addr = provider.addr;

    let error = client_for(addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("a refused read returns no profile");
    assert_eq!(
        sentence_of(&error, &[]),
        format!(
            "the OAuth provider's userinfo endpoint (https://{addr}/userinfo) answered 401 Unauthorized"
        ),
    );
}

/// The `traceparent` header of a request's `head`, if it carried one.
fn traceparent_of(head: &[u8]) -> Option<String> {
    String::from_utf8_lossy(head).lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("traceparent")
            .then(|| value.trim().to_owned())
    })
}

/// The exchange and a read, sent inside a unit of work, each carry the unit's
/// trace and a span of their own under it.
#[tokio::test]
async fn every_call_inside_a_unit_carries_its_trace_and_a_span_of_its_own() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        r#"{"access_token":"issued","token_type":"bearer"}"#,
    )
    .await;
    let client = client_for(provider.addr);
    let unit = Correlation::minted(None);

    nest_rs_core::with_request_scope(None, unit.clone(), async {
        exchange(&client).await.expect("the exchange");
        client
            .userinfo::<serde_json::Value>(ACCESS_TOKEN)
            .await
            .expect("the read");
    })
    .await;

    let named: Vec<nest_rs_core::TraceParent> = provider
        .traceparents()
        .iter()
        .map(|traceparent| {
            traceparent
                .as_deref()
                .and_then(nest_rs_core::TraceParent::parse)
                .expect("a traceparent")
        })
        .collect();
    let [exchange, read] = named.as_slice() else {
        panic!("two calls: {named:?}");
    };
    assert_eq!(exchange.trace_id, unit.trace_id());
    assert_eq!(read.trace_id, unit.trace_id());
    assert_ne!(exchange.parent_id, unit.span_id());
    assert_ne!(
        exchange.parent_id, read.parent_id,
        "each call is a span of its own"
    );
}

/// A call sent outside every unit of work carries no trace.
#[tokio::test]
async fn a_call_outside_every_unit_carries_no_trace() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        "{}",
    )
    .await;

    client_for(provider.addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect("the read");

    assert_eq!(provider.traceparents(), [None]);
}

/// A local provider answering every request with `status_line`, an optional
/// `Retry-After`, and an HTML outage page, which no §5.2 error parses from.
async fn provider_answering(status_line: &str, retry_after: Option<&str>) -> Provider {
    let mut headers = vec![("content-type", "text/html".to_owned())];
    if let Some(wait) = retry_after {
        headers.push(("retry-after", wait.to_owned()));
    }
    Provider::answering(status_line, &headers, "<html>down for maintenance</html>").await
}

/// A `5xx` or `429` is the provider's outage, never the caller's failed sign-in,
/// on the read and on the exchange; its `Retry-After` travels, in either form.
#[tokio::test]
async fn a_provider_saying_it_cannot_answer_now_is_unavailable_with_its_wait() {
    let provider = provider_answering("503 Service Unavailable", Some("7")).await;
    let addr = provider.addr;
    let error = client_for(addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("an outage returns no profile");
    assert_eq!(
        unavailable_sentence_of(&error, &[]),
        format!("the OAuth provider's userinfo endpoint (https://{addr}/userinfo) answered 503"),
    );
    assert_eq!(error.retry_after_secs(), Some(7));

    let provider = provider_answering("429 Too Many Requests", None).await;
    let error = client_for(provider.addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("a throttled read returns no profile");
    unavailable_sentence_of(&error, &[]);
    assert_eq!(error.retry_after_secs(), None, "no wait is invented");

    let provider = Provider::answering(
        "502 Bad Gateway",
        &[
            ("content-type", "text/html".to_owned()),
            ("retry-after", "Wed, 21 Oct 2015 07:28:30 GMT".to_owned()),
            ("date", "Wed, 21 Oct 2015 07:28:00 GMT".to_owned()),
        ],
        "<html>down for maintenance</html>",
    )
    .await;
    let addr = provider.addr;
    let client = client_for(addr);
    let response = matched(&client);
    let verifier = response.pkce_verifier().expose_secret().clone();
    let Err(error) = client.exchange(response).await else {
        panic!("an outage completes no exchange");
    };
    assert_eq!(
        unavailable_sentence_of(&error, &[&verifier]),
        format!("the OAuth provider's token endpoint (https://{addr}/token) answered 502"),
    );
    assert_eq!(
        error.retry_after_secs(),
        Some(30),
        "an HTTP-date is counted from the answer's own `Date`, so no clock skew enters"
    );
}

/// A profile that does not decode is reported by where and what kind, never by the value.
#[tokio::test]
async fn a_read_whose_body_does_not_decode_quotes_none_of_it() {
    const PROVIDER_TOKEN: &str = "ya29.provider-token-never-quoted";
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        &format!(r#"{{"id":"{PROVIDER_TOKEN}"}}"#),
    )
    .await;
    let addr = provider.addr;
    #[derive(Debug, serde::Deserialize)]
    #[expect(
        dead_code,
        reason = "the fields exist for serde to read; the test asserts the error, never a value"
    )]
    struct Profile {
        id: u64,
    }
    let error = client_for(addr)
        .userinfo::<Profile>(ACCESS_TOKEN)
        .await
        .expect_err("a profile of another shape is no profile");
    assert_eq!(
        sentence_of(&error, &[PROVIDER_TOKEN]),
        format!(
            "the OAuth provider's userinfo endpoint (https://{addr}/userinfo) answered a body \
             that does not parse: invalid type: a string, expected u64 at line 1 column 40"
        ),
    );
    debug_free(&error, &[PROVIDER_TOKEN]);
}

/// A token answer that does not decode is the provider's refusal, said as a
/// read's undecodable body is, without a byte of the answer: neither in the
/// operator's line nor in the error's `Debug`, which `oauth2`'s own error
/// would fill with the whole answer.
#[tokio::test]
async fn a_token_answer_that_does_not_decode_quotes_none_of_it() {
    const ISSUED: &str = "ya29.issued-access-token-never-quoted";
    const PROVIDER_TOKEN: &str = "ya29.provider-token-never-quoted";
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        &format!(
            r#"{{"access_token":"{ISSUED}","token_type":"bearer","expires_in":"{PROVIDER_TOKEN}"}}"#
        ),
    )
    .await;
    let Err(error) = exchange(&client_for(provider.addr)).await else {
        panic!("an answer of another shape is no token");
    };
    assert_eq!(
        sentence_of(&error, &[ISSUED, PROVIDER_TOKEN]),
        format!(
            "the OAuth provider's token endpoint (https://{}/token) answered a body that does \
             not parse: invalid type: a string, expected u64 at line 1 column 125",
            provider.addr
        ),
    );
    debug_free(&error, &[ISSUED, PROVIDER_TOKEN]);
}

/// `error`'s `Debug` — what a `{:?}` or an `expect` prints — once shown to
/// hold none of `secrets`, as text or as the bytes a `Vec<u8>` prints.
fn debug_free(error: &AuthError, secrets: &[&str]) {
    let debug = format!("{error:?}");
    for secret in secrets {
        let bytes = format!("{:?}", secret.as_bytes());
        assert!(
            !debug.contains(secret) && !debug.contains(bytes.trim_matches(['[', ']'])),
            "the Debug must not hold {secret:?}: {debug}"
        );
    }
}

#[module(imports = [OAuthClientModule])]
struct OAuthClientHost;

/// The client [`OAuthClientModule`] builds over `config`, seeded in place of
/// the one `<PREFIX>_OAUTH__CLIENT__*` would resolve.
async fn module_built(config: OAuthClientConfig) -> Arc<OAuthClient> {
    let app = App::builder()
        .provide(config)
        .provide(crate::ring())
        .module::<OAuthClientHost>()
        .build()
        .await
        .expect("the module boots over the seeded config");
    app.container()
        .get()
        .expect("the module provides the client")
}

/// A flow `client` began, its callback matched to its transaction.
fn matched(client: &OAuthClient) -> AuthorizationResponse {
    let auth = client.authorize("acme", None).expect("authorize");
    let query = format!("code={CODE}&state={}", state_of(&auth));
    client
        .callback("acme", &transaction_of(auth), &query)
        .expect("the callback matches its transaction")
}

/// A full exchange through `client`, its transaction minted by `client` itself.
async fn exchange(client: &OAuthClient) -> Result<TokenSet, AuthError> {
    client.exchange(matched(client)).await
}

/// A provider whose certificate a private authority signed is trusted only
/// once `<PREFIX>_OAUTH__CLIENT__TLS_CA_CERT` names that authority; without it
/// the handshake fails, and no request reaches the provider.
#[tokio::test]
async fn a_token_endpoint_behind_a_private_authority_is_trusted_only_with_its_authority() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        r#"{"access_token":"issued","token_type":"bearer"}"#,
    )
    .await;

    let system_only = module_built(endpoints_on(provider.addr, ClientTls::default())).await;
    let Err(refused) = exchange(&system_only).await else {
        panic!("a certificate no trusted authority signed must not be talked to");
    };
    let sentence = unavailable_sentence_of(&refused, &[]);
    assert!(
        sentence.starts_with(&format!(
            "the OAuth provider's token endpoint (https://{}/token) could not be called: the \
             OAuth provider's certificate does not chain to an authority this app trusts",
            provider.addr
        )) && sentence.contains(&var_name(OAuthClientConfig::NAMESPACE, "TLS_CA_CERT")),
        "the refusal says what to set: {sentence}"
    );
    assert_eq!(
        provider.requests(),
        0,
        "no request crossed the failed handshake"
    );

    let env = ConfigService::with_vars(
        OAuthClientConfig::NAMESPACE,
        [("TLS_CA_CERT", AUTHORITY.pem())],
    );
    let configured =
        OAuthClientConfig::from_env(&env, endpoints_on(provider.addr, ClientTls::default()))
            .expect("the authority reads");
    let Ok(tokens) =
        exchange(&OAuthClient::new(configured, crate::encrypter()).expect("client builds")).await
    else {
        panic!("the authority the deployment named is trusted");
    };
    assert_eq!(tokens.access_token.expose_secret(), "issued");
    assert_eq!(provider.requests(), 1);
}

/// A provider requiring a client certificate is handed the one the deployment
/// sets under `<PREFIX>_OAUTH__CLIENT__TLS_CERT` and `TLS_KEY`; without one,
/// no request reaches it.
#[tokio::test]
async fn a_provider_requiring_a_client_certificate_is_handed_the_configured_one() {
    let clients = TestAuthority::new();
    let issued = clients.client("nestrs-test-client");
    let provider = Provider::serving_to(
        Behaviour::Answer(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\
             connection: close\r\n\r\n{}"
                .to_owned(),
        ),
        Some(&clients),
    )
    .await;

    let error = module_built(endpoints_on(provider.addr, AUTHORITY.client_tls()))
        .await
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("a provider requiring a certificate refuses a client presenting none");
    let sentence = unavailable_sentence_of(&error, &[]);
    assert!(
        sentence.contains("could not be called: the OAuth provider refused the handshake")
            && sentence.contains(&var_name(OAuthClientConfig::NAMESPACE, "TLS_CERT")),
        "the refusal says what to set: {sentence}"
    );
    assert_eq!(
        provider.requests(),
        0,
        "no request crossed the refused handshake"
    );

    let env = ConfigService::with_vars(
        OAuthClientConfig::NAMESPACE,
        [
            ("TLS_CA_CERT", AUTHORITY.pem()),
            ("TLS_CERT", issued.cert.as_str()),
            ("TLS_KEY", issued.key.as_str()),
        ],
    );
    let presenting =
        OAuthClientConfig::from_env(&env, endpoints_on(provider.addr, ClientTls::default()))
            .expect("the deployment's certificate over the trusted authority");
    OAuthClient::new(presenting, crate::encrypter())
        .expect("client builds")
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect("the profile is read presenting the certificate");
    assert_eq!(provider.requests(), 1);
}

/// A client its caller composed — a social provider's, whose URLs are
/// constants and whose TLS no variable sets — reads none of
/// `<PREFIX>_OAUTH__CLIENT__*`: a refused handshake keeps rustls's reason and
/// names none of them.
#[tokio::test]
async fn a_composed_client_refused_a_handshake_names_no_variable_it_never_reads() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        r#"{"access_token":"issued","token_type":"bearer"}"#,
    )
    .await;
    let composed = OAuthClient::new(
        endpoints_on(provider.addr, ClientTls::default()),
        crate::encrypter(),
    )
    .expect("client builds");

    let Err(refused) = exchange(&composed).await else {
        panic!("a certificate no trusted authority signed must not be talked to");
    };
    let sentence = unavailable_sentence_of(&refused, &[]);
    assert!(
        sentence.starts_with(&format!(
            "the OAuth provider's token endpoint (https://{}/token) could not be called: ",
            provider.addr
        )) && sentence.contains("UnknownIssuer")
            && !sentence.contains(&var_name(OAuthClientConfig::NAMESPACE, "")),
        "the refusal keeps rustls's reason and names no variable: {sentence}"
    );
    assert_eq!(
        provider.requests(),
        0,
        "no request crossed the failed handshake"
    );
}

/// `fetch` reads a URL no variable names, so a handshake its endpoint refuses
/// has no remedy to give: the alert the endpoint sent says why, by its name —
/// what tells a client certificate that expired from one never presented.
#[tokio::test]
async fn a_fetch_refused_a_handshake_says_the_alert_the_endpoint_sent() {
    for (code, alert) in [(45, "CertificateExpired"), (116, "CertificateRequired")] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let addr = listener.local_addr().expect("its address");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut hello = [0; 4096];
                let _ = socket.read(&mut hello).await;
                // One TLS record: an alert (21), TLS 1.2 (3, 3), two bytes —
                // fatal (2), then the alert's code.
                let _ = socket.write_all(&[21, 3, 3, 0, 2, 2, code]).await;
                while socket.read(&mut hello).await.is_ok_and(|read| read > 0) {}
            }
        });

        let refused = client_for(addr)
            .fetch::<serde_json::Value>(
                &format!("https://{addr}/user/emails?key={QUERY_SECRET}"),
                ACCESS_TOKEN,
            )
            .await
            .expect_err("the endpoint refuses the handshake");
        assert_eq!(
            unavailable_sentence_of(&refused, &[]),
            format!(
                "the OAuth provider's endpoint (https://{addr}/user/emails) could not be called: \
                 error sending request: received fatal alert: {alert}"
            ),
        );
    }
}

/// A redirect is an answer, never followed: a provider's `3xx` could send the
/// bearer token anywhere.
#[tokio::test]
async fn a_redirect_is_answered_and_never_followed() {
    let provider = Provider::answering(
        "302 Found",
        &[("location", "https://127.0.0.1:9/elsewhere".to_owned())],
        "",
    )
    .await;
    let addr = provider.addr;

    let error = client_for(addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("a redirect returns no profile");
    assert_eq!(
        sentence_of(&error, &[]),
        format!(
            "the OAuth provider's userinfo endpoint (https://{addr}/userinfo) answered 302 Found"
        ),
    );
    assert_eq!(provider.requests(), 1, "the redirect was not followed");
}

/// `fetch` carries the bearer token, so a URL that is not `https` is refused
/// before a connection is opened.
#[tokio::test]
async fn a_fetch_over_plain_http_is_refused_before_anything_is_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let addr = listener.local_addr().expect("its address");
    let accepted = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&accepted);
    tokio::spawn(async move {
        while let Ok((_held, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });

    let error = client_for(addr)
        .fetch::<serde_json::Value>(
            &format!("http://u:{QUERY_SECRET}@{addr}/user/emails"),
            ACCESS_TOKEN,
        )
        .await
        .expect_err("plain http carries no bearer token");
    assert_eq!(
        sentence_of(&error, &[]),
        format!(
            "the OAuth provider's endpoint (http://{addr}/user/emails) is not an https URL, and \
             RFC 6750 §5.3 sends a bearer token over TLS alone"
        ),
    );
    tokio::task::yield_now().await;
    assert_eq!(accepted.load(Ordering::SeqCst), 0, "nothing was dialled");
}

fn plaintext() -> OAuthClientConfig {
    OAuthClientConfig {
        token_url: "http://provider.example/token".into(),
        ..valid_config()
    }
}

#[module(imports = [OAuthClientModule::for_root(plaintext())])]
struct PlaintextHost;

/// A provider endpoint over plain http is refused when the client is built:
/// a client its caller composed names the field, and the module's names the
/// variable that sets it beside the field.
#[tokio::test]
async fn a_provider_endpoint_over_plain_http_is_refused_at_construction() {
    let Err(sentence @ AuthError::Failed { .. }) =
        OAuthClient::new(plaintext(), crate::encrypter())
    else {
        panic!("a plaintext token endpoint must not build a client");
    };
    let sentence = nest_rs_core::error_message(&sentence);
    assert!(
        sentence.contains("`OAuthClientConfig::token_url`, must be an https URL")
            && sentence.contains("RFC 6749 §3.2")
            && !sentence.contains(&var_name(OAuthClientConfig::NAMESPACE, "")),
        "{sentence}"
    );

    let Err(refused) = App::builder().module::<PlaintextHost>().build().await else {
        panic!("a plaintext token endpoint must not boot");
    };
    let sentence = nest_rs_core::error_message(refused.as_ref());
    assert!(
        sentence.contains(&format!(
            "{}, or `OAuthClientConfig::token_url` in code, must be an https URL",
            nest_rs_config::spellings(OAuthClientConfig::NAMESPACE, "TOKEN_URL")
        )),
        "{sentence}"
    );
}

/// The refusal of an answer past [`OAuthClient::ANSWER_MAX_BYTES`] from the
/// endpoint `shown`, its body quoted nowhere.
fn assert_oversized(error: &AuthError, shown: &str) {
    let sentence = unavailable_sentence_of(error, &["xxxx", "    "]);
    assert_eq!(
        sentence,
        format!(
            "{shown} answered more than {} bytes, the most an OAuth answer is read to",
            OAuthClient::ANSWER_MAX_BYTES
        ),
    );
    assert_eq!(error.retry_after_secs(), None, "no wait is invented");
}

/// An answer a byte past the cap, its `Content-Length` saying so.
fn oversized_document() -> String {
    format!(
        r#"{{"name":"{}"}}"#,
        "x".repeat(OAuthClient::ANSWER_MAX_BYTES)
    )
}

#[tokio::test]
async fn a_userinfo_answer_declared_past_the_cap_is_refused_unread() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        &oversized_document(),
    )
    .await;
    let addr = provider.addr;

    let error = client_for(addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect_err("a profile past the cap is no profile");
    assert_oversized(
        &error,
        &format!("the OAuth provider's userinfo endpoint (https://{addr}/userinfo)"),
    );
}

/// With no `Content-Length`, the read stops at the cap: the double could not
/// write the rest.
#[tokio::test]
async fn a_streamed_answer_is_cut_at_the_cap_and_never_read_whole() {
    const STREAMED: usize = 32 * 1024 * 1024;
    let provider = Provider::serving(Behaviour::Chunked(STREAMED)).await;
    let addr = provider.addr;

    let error = client_for(addr)
        .fetch::<serde_json::Value>(&format!("https://{addr}/user/emails"), ACCESS_TOKEN)
        .await
        .expect_err("an endless answer is no answer");
    assert_oversized(
        &error,
        &format!("the OAuth provider's endpoint (https://{addr}/user/emails)"),
    );
    nest_rs_testing::wait_until(std::time::Duration::from_secs(10), || provider.ended()).await;
    assert!(
        provider.written() < STREAMED / 4,
        "the client stopped near the cap, not at the end: {} of {STREAMED} bytes written",
        provider.written()
    );
}

#[tokio::test]
async fn a_token_answer_past_the_cap_fails_the_exchange_the_same_way() {
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        &oversized_document(),
    )
    .await;
    let addr = provider.addr;
    let Err(error) = exchange(&client_for(addr)).await else {
        panic!("a token answer past the cap completes no exchange");
    };
    assert_oversized(
        &error,
        &format!("the OAuth provider's token endpoint (https://{addr}/token)"),
    );
}

/// A profile of a few KiB, the size every standard document has, still reads.
#[tokio::test]
async fn a_userinfo_document_of_a_few_kib_reads() {
    let bio = "b".repeat(2 * 1024);
    let provider = Provider::answering(
        "200 OK",
        &[("content-type", "application/json".to_owned())],
        &format!(r#"{{"bio":"{bio}"}}"#),
    )
    .await;

    let profile = client_for(provider.addr)
        .userinfo::<serde_json::Value>(ACCESS_TOKEN)
        .await
        .expect("a document under the cap reads");
    assert_eq!(profile["bio"], bio.as_str());
}

#[test]
fn the_connection_is_bounded_inside_the_call() {
    assert!(
        OAuthClient::CONNECT_TIMEOUT < OAuthClient::CALL_TIMEOUT,
        "{:?} vs {:?}",
        OAuthClient::CONNECT_TIMEOUT,
        OAuthClient::CALL_TIMEOUT,
    );
}
