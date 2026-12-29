//! What `/testing/` says of `HttpsPeer`: a client trusting the authority's
//! certificate alone is answered from the script in turn, then its last answer
//! again, and the peer keeps every request whole in the order it read them.

use std::time::Duration;

use nest_rs_testing::{HttpsPeer, PeerAnswer, TestAuthority};

/// Long enough for any answer the peer gives on loopback.
const ANSWERED: Duration = Duration::from_secs(10);

/// A client trusting `authority` alone.
fn client(authority: &TestAuthority) -> reqwest::Client {
    let trusted =
        reqwest::Certificate::from_pem(authority.pem().as_bytes()).expect("the authority");
    reqwest::Client::builder()
        .tls_certs_only([trusted])
        .timeout(ANSWERED)
        .build()
        .expect("a client")
}

#[tokio::test]
async fn a_client_trusting_the_authority_is_answered_from_the_script_then_its_last_answer_again() {
    let authority = TestAuthority::new();
    let peer = HttpsPeer::answering(
        &authority.server(&["127.0.0.1"]),
        [
            PeerAnswer::status(503).header("retry-after", "1"),
            PeerAnswer::body(200, "a preview"),
        ],
    )
    .await;
    let client = client(&authority);

    let refused = client
        .get(peer.url("/previews/42"))
        .send()
        .await
        .expect("answered");
    assert_eq!(refused.status().as_u16(), 503);
    assert_eq!(
        refused
            .headers()
            .get("retry-after")
            .map(|value| value.as_bytes()),
        Some(&b"1"[..])
    );
    for post in [43, 44] {
        let answered = client
            .get(peer.url(&format!("/previews/{post}")))
            .send()
            .await
            .expect("answered");
        assert_eq!(answered.status().as_u16(), 200, "request for {post}");
        assert_eq!(answered.text().await.expect("a body"), "a preview");
    }

    let asked: Vec<String> = peer.requests().into_iter().map(|head| head.line).collect();
    assert_eq!(
        asked,
        [
            "GET /previews/42 HTTP/1.1",
            "GET /previews/43 HTTP/1.1",
            "GET /previews/44 HTTP/1.1",
        ]
    );
}

/// Longer than one read of the peer's, and than one TLS record.
#[tokio::test]
async fn a_request_is_kept_with_its_whole_body_and_answered() {
    let authority = TestAuthority::new();
    let peer = HttpsPeer::answering(
        &authority.server(&["127.0.0.1"]),
        [PeerAnswer::body(201, "kept")],
    )
    .await;
    let body: Vec<u8> = (0..=u8::MAX).cycle().take(100 * 1024).collect();
    let answered = client(&authority)
        .post(peer.url("/previews"))
        .header("x-attempt", "1")
        .body(body.clone())
        .send()
        .await
        .expect("answered");
    assert_eq!(answered.status().as_u16(), 201);
    assert_eq!(answered.text().await.expect("a body"), "kept");

    let [kept] = &peer.requests()[..] else {
        panic!("one request");
    };
    assert_eq!(kept.line, "POST /previews HTTP/1.1");
    assert_eq!(kept.header("x-attempt"), Some("1"));
    assert!(kept.body == body, "{} bytes kept", kept.body.len());
}
