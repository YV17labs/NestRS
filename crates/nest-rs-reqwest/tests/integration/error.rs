//! Covers `src/error.rs` against real answers: a redirect reqwest will not
//! follow, raised as a builder error once its request was sent and answered —
//! or, under `https_only`, as a redirect error holding one — is no request a
//! `ReqwestError` says was never built.

use std::error::Error;

use nest_rs_reqwest::ReqwestError;
use nest_rs_testing::{HttpsPeer, PeerAnswer};

use crate::{CERTIFICATE, trusting};

/// What each request asks the peer for.
const PARCEL: &str = "/parcels/42";

/// A peer answering every request a redirect to `location`.
async fn redirecting(location: &str) -> HttpsPeer {
    let moved = PeerAnswer::status(302).header("location", location);
    HttpsPeer::answering(&CERTIFICATE, [moved]).await
}

/// Whether `error` holds a builder error of reqwest's beneath it.
fn holds_a_builder_error(error: &reqwest::Error) -> bool {
    std::iter::successors(error.source(), |&link| link.source())
        .filter_map(|link| link.downcast_ref::<reqwest::Error>())
        .any(reqwest::Error::is_builder)
}

#[tokio::test]
async fn a_redirect_reqwest_will_not_follow_is_a_builder_error_and_no_request_unbuilt() {
    let peer = redirecting("ftp://mirror.example/parcels/42").await;
    let refused = trusting()
        .build()
        .expect("a client")
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("no HTTP scheme to follow");
    assert!(refused.is_builder(), "{refused:?}");
    assert_eq!(peer.requests().len(), 1, "sent, and answered");
    assert!(!ReqwestError::from(refused).is_unbuilt());

    let peer = redirecting("http://127.0.0.1:9/parcels/42").await;
    let refused = trusting()
        .https_only(true)
        .build()
        .expect("a client")
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("no plaintext to follow");
    assert!(
        refused.is_redirect() && holds_a_builder_error(&refused),
        "{refused:?}"
    );
    assert_eq!(peer.requests().len(), 1, "sent, and answered");
    assert!(!ReqwestError::from(refused).is_unbuilt());
}
