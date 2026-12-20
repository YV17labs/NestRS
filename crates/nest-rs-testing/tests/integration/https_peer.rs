//! What `/testing/` says of `HttpsPeer`: a client trusting the authority's
//! certificate alone is answered from the script in turn, then its last answer
//! again, and the peer keeps the head of every request in the order it read
//! them.

use std::time::Duration;

use nest_rs_testing::{HttpsPeer, PeerAnswer, TestAuthority};

/// Long enough for any answer the peer gives on loopback.
const ANSWERED: Duration = Duration::from_secs(10);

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
    let trusted =
        reqwest::Certificate::from_pem(authority.pem().as_bytes()).expect("the authority");
    let client = reqwest::Client::builder()
        .tls_certs_only([trusted])
        .timeout(ANSWERED)
        .build()
        .expect("a client");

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
