//! A credential a `#[public]` route set aside, and the `401` it deferred.

use std::any::TypeId;

use nest_rs_core::__private::said;
use nest_rs_guards::{BearerErrorCode, Denial};

use crate::problem::ProblemDetails;
use crate::response::{IntoResponse, Response};

/// Recorded on a request when an authentication guard evaluated a presented
/// credential, rejected it, and admitted the request anyway because the route
/// is `#[public]`.
///
/// An [`Ambient`](nest_rs_core::Ambient) of the `principal` type then answers the deferred `401`
/// instead of a `500`; any other missing context stays a wiring bug.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RejectedCredential {
    /// The principal type the rejected credential would have produced.
    pub principal: TypeId,
    /// The client-safe message the guard would have denied with.
    pub client_message: String,
    /// The RFC 6750 §3.1 error code this rejection reports on the
    /// `WWW-Authenticate` challenge, or `None` when §3 says to report none —
    /// which is the case for a request that carried no credentials at all.
    pub bearer_error: Option<BearerErrorCode>,
}

/// The reason a guard's refusal names when it answers a credential a `#[public]`
/// route set aside: the line filed when it was set aside says why.
const REJECTED_CREDENTIAL: &str = "rejected_credential";

impl RejectedCredential {
    /// A credential rejected on its way to a `P` principal, the guard's
    /// client-safe message and its RFC 6750 §3.1 error code beside it.
    pub fn of<P: 'static>(
        client_message: impl Into<String>,
        bearer_error: Option<BearerErrorCode>,
    ) -> Self {
        Self {
            principal: TypeId::of::<P>(),
            client_message: client_message.into(),
            bearer_error,
        }
    }

    /// The deferred `401` as a guard answers it, reading the principal it requires
    /// on the route ([`Self::deferred`]'s words and challenge).
    pub(crate) fn denial(&self) -> Denial {
        let message = self.client_message.clone();
        match self.bearer_error {
            Some(code) => Denial::invalid_credential(message, code),
            None => Denial::unauthorized(message),
        }
        .with_reason(REJECTED_CREDENTIAL)
    }

    /// The deferred `401`: the guard's client-safe message, and the RFC 6750
    /// challenge it would have stamped.
    pub(crate) fn deferred(&self) -> Response {
        let mut response = ProblemDetails::unauthorized()
            .with_detail(said(&*self.client_message))
            .into_response();
        if let Some(code) = self.bearer_error {
            crate::challenge::stamp_bearer_error_on(response.headers_mut(), code);
        }
        response
    }
}
