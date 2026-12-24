//! HTTP's reading of [`Ambient<T>`]: the value a guard attached to the route's
//! unit, or the `401` an authentication guard deferred on a `#[public]` route.

use std::any::TypeId;

use http::StatusCode;
use nest_rs_core::{Ambient, AmbientValue};

use crate::rejected_credential::RejectedCredential;

/// Reads the `T` a guard attached with `UnitContext::attach` — ambient for the
/// rest of the request once the guards passed.
///
/// Rejects with `500` if absent — the guard that should have attached it never
/// ran on this route — but where an authentication guard rejected a presented
/// credential on a `#[public]` route: the `401` it deferred answers.
impl<'a, T: AmbientValue + Clone> crate::FromRequest<'a> for Ambient<T> {
    async fn from_request(
        req: &'a crate::Request,
        _body: &mut crate::RequestBody,
    ) -> crate::Result<Self> {
        if let Ok(attached) = nest_rs_core::__private::attached::<T>() {
            return Ok(attached);
        }
        if let Some(rejected) = req
            .extensions()
            .get::<RejectedCredential>()
            .filter(|r| r.principal == TypeId::of::<T>())
        {
            tracing::debug!(
                target: crate::target::HTTP,
                context_type = nest_rs_core::__private::short_type_name::<T>(),
                "public route needs the principal a rejected credential never produced — answering the deferred 401",
            );
            return Err(crate::HttpError::from_response(rejected.deferred()));
        }
        // The type name belongs in the log, never the response body.
        tracing::error!(
            target: crate::target::HTTP,
            context_type = nest_rs_core::__private::short_type_name::<T>(),
            "missing request context — the guard that attaches it did not run on this route",
        );
        Err(crate::HttpError::from_status(
            StatusCode::INTERNAL_SERVER_ERROR,
        ))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_guards::BearerErrorCode;

    use super::*;
    use crate::{FromRequest, Request, Response, Result};

    #[derive(Clone)]
    struct Principal(&'static str);

    impl AmbientValue for Principal {}

    async fn extract(req: Request) -> Result<Ambient<Principal>> {
        let (req, mut body) = req.split();
        Ambient::<Principal>::from_request(&req, &mut body).await
    }

    #[tokio::test]
    async fn an_attached_principal_extracts() {
        let extracted = nest_rs_core::with_ambient(
            std::sync::Arc::new(Principal("ada")),
            extract(Request::builder().finish()),
        )
        .await;
        assert_eq!(extracted.expect("attached").0.0, "ada");
    }

    #[tokio::test]
    async fn a_value_in_the_requests_extensions_is_not_an_attachment() {
        let mut req = Request::builder().finish();
        req.extensions_mut().insert(Principal("mallory"));
        let err = extract(req).await.err().expect("nothing was attached");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn a_missing_principal_with_no_rejection_stays_a_wiring_500() {
        let logs = nest_rs_testing::LogCapture::install();
        let err = extract(Request::builder().finish())
            .await
            .err()
            .expect("no guard ran");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let event = logs.expect_one(
            "nest_rs::http",
            "missing request context — the guard that attaches it did not run on this route",
        );
        assert_eq!(event.level, "error");
        assert_eq!(
            event.field("context_type").as_deref(),
            Some("Principal"),
            "the event names the context type that never arrived, got {:?}",
            event.fields,
        );
    }

    /// Every challenge `response` answers with.
    fn challenges(response: &Response) -> Vec<&str> {
        response
            .headers()
            .get_all(http::header::WWW_AUTHENTICATE)
            .iter()
            .map(|challenge| challenge.to_str().expect("ASCII"))
            .collect()
    }

    #[tokio::test]
    async fn a_rejected_credential_turns_the_missing_principal_into_the_deferred_401() {
        let mut req = Request::builder().finish();
        req.extensions_mut()
            .insert(RejectedCredential::of::<Principal>(
                "authentication failed",
                Some(BearerErrorCode::INVALID_TOKEN),
            ));
        let err = extract(req).await.err().expect("credential was rejected");
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
        let response = err.into_response();
        // RFC 6750 §3: a Bearer `401` carries the challenge with §3.1's code.
        assert_eq!(challenges(&response), [r#"Bearer error="invalid_token""#]);
        let body = response.into_body().into_bytes().await.expect("body");
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(json["status"], 401);
        assert_eq!(json["detail"], "authentication failed");
    }

    /// RFC 6750 §3: a request carrying no credentials gets no `error` code; RFC
    /// 9110 §11.6.1 still requires the bare challenge.
    #[tokio::test]
    async fn a_rejection_with_no_code_defers_a_401_whose_challenge_names_none() {
        let mut req = Request::builder().finish();
        req.extensions_mut()
            .insert(RejectedCredential::of::<Principal>(
                "authentication failed",
                None,
            ));
        let err = extract(req).await.err().expect("credential was rejected");
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(challenges(&err.into_response()), ["Bearer"]);
    }

    #[tokio::test]
    async fn a_rejected_credential_does_not_mask_an_unrelated_missing_context() {
        #[derive(Clone)]
        struct SomethingElse;

        impl AmbientValue for SomethingElse {}

        let mut req = Request::builder().finish();
        req.extensions_mut()
            .insert(RejectedCredential::of::<SomethingElse>(
                "authentication failed",
                Some(BearerErrorCode::INVALID_TOKEN),
            ));
        let err = extract(req).await.err().expect("no guard attached it");
        assert_eq!(
            err.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "a different missing context is still a wiring bug",
        );
    }
}
