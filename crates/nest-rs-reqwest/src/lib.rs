//! W3C Trace Context and client telemetry on the reqwest client an app builds
//! itself: [`ReqwestMiddleware`], added once where the client is built, carries
//! the unit of work's trace onto every request and records each as the client
//! operation the HTTP conventions name.
//!
//! The framework opens no outbound HTTP surface of its own for an app: the app
//! builds and injects its reqwest client, in reqwest's own words. The
//! `middleware` feature, on by default, brings [`ReqwestMiddleware`]; the
//! framework's own reqwest clients take this crate without it. It also makes
//! reqwest-middleware's error a boundary of every reader of a chain in the
//! program: beneath it an edge, a job, an exception filter's type and
//! `nest_rs_core::Failure::find` meet a resilience policy's refusal alone, a
//! middleware's own problem — a token fetch's `401` — being the server's
//! failure.
//!
//! A call made with reqwest fails as [`ReqwestError`], built by `?` from
//! reqwest's error and, under `middleware`, reqwest-middleware's: it says the
//! status its dependency answered, the wait a `429` or a `503` asks, which
//! [`ReqwestError::for_status`] keeps, and whether a header of the request was
//! refused, never built ([`ReqwestError::is_unbuilt`]), never the URL it
//! was sent to nor a word that dependency wrote but what a middleware's own
//! sentence quotes, its URLs and status phrases cut. One built from
//! reqwest-middleware's says no status: a status there may be another
//! request's, a token fetch's.
//!
//! In a program linking this crate, [`nest_rs_core::error_message`] says a
//! reqwest error — and reqwest-middleware's, under `middleware` — where that
//! error is a link of the chain, bare, behind an `Arc` or a `Box`, or inside
//! the I/O error a reader over a body's stream makes of it, by what this crate
//! reads of it: its kind, a status by its class and its code, a decode failure
//! without its value, an I/O error by its OS's sentence or its kind, a failure
//! of TLS in rustls's words where they quote nothing its peer wrote — a
//! handshake the peer refused by the alert it sent, an answer that is not TLS,
//! a certificate this client refuses by its constant reason (a bad signature,
//! an unknown issuer, an authority's certificate presented as a server's, a
//! usage it does not allow) — and a timeout, a failed lookup, a closed
//! connection, a proxy that opened no tunnel or a header `http` refused by a
//! constant sentence; and a
//! middleware's own failure reqwest-middleware's error holds by its sentence,
//! told as a [`ReqwestError`] tells the failure it keeps. A log line names what
//! failed and why, never the URL a request carried, the reason phrase a peer
//! wrote on its status line, a value its answer held or the names, the dates
//! and the bytes its certificate holds; a cause this crate cannot read —
//! hyper's, a redirect policy's, a serializer's — is not said, but one another
//! crate's `SafeLink` claims, which that crate says: a body a resilience policy
//! gave up says its timeout. An app's own `SafeLink` of `reqwest::Error` beside
//! this crate's refuses the boot: it claims an error type of its own holding
//! reqwest's as its source. An error handing reqwest's sentence on as its own
//! (`#[error(transparent)]`) hides it from the chain and is said as reqwest
//! writes it: built from `reqwest::Error::without_url` it holds no URL, and
//! still a status's reason phrase and its causes' own sentences, which an error
//! naming reqwest's as its `#[source]` leaves to this crate.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod delay_seconds;
mod error;
#[cfg(feature = "middleware")]
mod middleware;
mod retry_after;
mod safe_link;
mod traced;

pub use error::ReqwestError;
#[cfg(feature = "middleware")]
pub use middleware::ReqwestMiddleware;

/// Tier 2: what the framework's own reqwest clients send through, and what a
/// resilience policy reads of reqwest's error. Not API.
#[doc(hidden)]
pub mod __private {
    pub use crate::delay_seconds::delay_seconds;
    pub use crate::error::{OwnRequest, own_request};
    pub use crate::retry_after::{asked, retry_after};
    pub use crate::traced::{Resent, Traced, traced};
}
