//! What a failing handler tells the client, and what it tells the operator: a
//! driver's own error can carry SQL and sometimes row values in its `Display`.
//!
//! ```
//! # use std::sync::Arc;
//! # use nest_rs_core::{injectable, input, module};
//! # use nest_rs_http::{Json, Opaque, Path, Result, StatusCode, controller, routes};
//! # use nest_rs_testing::TestApp;
//! # #[input]
//! # struct Report {
//! #     title: String,
//! # }
//! # #[injectable]
//! # #[derive(Default)]
//! # struct ReportsService;
//! # impl ReportsService {
//! #     async fn render(&self, _id: u64) -> anyhow::Result<Report> {
//! #         anyhow::bail!("relation reports does not exist")
//! #     }
//! # }
//! # #[controller(path = "/")]
//! # struct ReportsController {
//! #     #[inject]
//! #     svc: Arc<ReportsService>,
//! # }
//! # #[routes]
//! # impl ReportsController {
//! #[get("/reports/{id}")]
//! #[public]
//! async fn report(&self, Path(id): Path<u64>) -> Result<Json<Report>> {
//!     Ok(Json(self.svc.render(id).await.opaque()?))
//! }
//! # }
//! # #[module(providers = [ReportsService, ReportsController])]
//! # struct ReportsModule;
//! # #[nest_rs_core::main]
//! # async fn main() -> anyhow::Result<()> {
//! # let app = TestApp::for_module::<ReportsModule>().await?;
//! # let reply = app.http().get("/reports/7").send().await;
//!
//! reply.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
//! let body: serde_json::Value = serde_json::from_str(&reply.0.into_body().into_string().await?)?;
//! assert_eq!(body["code"], "INTERNAL");
//! assert!(body.get("detail").is_none());
//! assert!(!body.to_string().contains("does not exist"));
//! # Ok(())
//! # }
//! ```
//!
//! A deliberate error a client can act on (a validation rejection, a `404`) is
//! returned directly, as a `ProblemDetails`.

use crate::error::{HttpError, body_refusal};
use crate::problem::ProblemDetails;

/// Turn a failure the client must not read into one it may.
///
/// Implemented for every `Result` whose error converts into a boxed error; the
/// whole cause chain reaches the operator's line through
/// [`nest_rs_core::boxed_error`].
pub trait Opaque<T> {
    /// Hand the client the opaque `500` — [`ProblemDetails::internal`], its
    /// `code` and no `detail` — keeping the real error for the operator's
    /// line, which the edge files naming the route once it is the answer.
    ///
    /// Where what failed is reading the request's own body, streamed into a
    /// store say, the client broke it and is told so: `413`, `408` or `400`,
    /// with no line, as an extractor answers it. So is a file its
    /// [`#[upload]`](macro@crate::upload) refuses while it is read.
    fn opaque(self) -> Result<T, HttpError>;
}

impl<T, E> Opaque<T> for Result<T, E>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>> + 'static,
{
    fn opaque(self) -> Result<T, HttpError> {
        self.map_err(|err| {
            let failure = nest_rs_core::boxed_error(err);
            let answer = match body_refusal(&*failure) {
                Some(refusal) => HttpError::from_response(refusal),
                // The document every undescribed server failure answers, so the
                // shape gives nothing away.
                None => HttpError::from(ProblemDetails::internal()),
            };
            answer.withholding(failure)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Display;

    use http::StatusCode;

    use super::*;

    /// An error whose `Display` carries exactly what must not ship.
    #[derive(Debug)]
    struct Leaky;

    impl std::error::Error for Leaky {}

    impl Display for Leaky {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("SELECT password_hash FROM \"user\" WHERE email = 'a@b.test'")
        }
    }

    #[test]
    fn the_error_displays_none_of_its_cause() {
        let out: Result<(), HttpError> = Err(Leaky).opaque();
        let err = out.expect_err("the failure stays a failure");
        let rendered = err.to_string();
        assert!(
            !rendered.contains("password_hash"),
            "the whole point: a `Display` carrying SQL does not reach the wire — got {rendered}",
        );
    }

    /// The chain is kept for the answer, filed once that answer is rendered:
    /// nothing at the call.
    #[test]
    fn and_the_operator_gets_the_error_the_client_does_not() {
        let logs = nest_rs_testing::LogCapture::install();
        let err = Err::<(), _>(Leaky).opaque().expect_err("a failure");
        logs.expect_none("nest_rs::http", "request failed");

        drop(err.into_response());
        let event = logs.expect_one("nest_rs::http", "request failed");
        assert_eq!(event.level, "error");
        assert!(
            event
                .field("error")
                .is_some_and(|e| e.contains("password_hash")),
            "the cause the body withholds is exactly what the log has to carry, got {:?}",
            event.fields,
        );
    }

    /// Who decides whether to run the call again answers nobody, and reads the
    /// failure itself: a commit in doubt beneath it is never sent again.
    #[test]
    fn who_answers_nobody_reads_the_failure_kept() {
        use nest_rs_core::__private::{find_in_chain, kept_links, link_as};

        let err = Err::<(), _>(Leaky).opaque().expect_err("a failure");
        assert!(kept_links(&err).any(|link| link_as::<Leaky>(link).is_some()));
        assert!(find_in_chain::<Leaky>(&err).is_none(), "never an answer's");
        let printed = nest_rs_testing::printed(&err);
        assert!(!printed.contains("password_hash"), "{printed}");
    }

    /// The `500` every opaque failure answers: its class's code, no detail.
    #[tokio::test]
    async fn it_is_the_one_opaque_500_document() {
        let out: Result<(), HttpError> = Err(Leaky).opaque();
        let err = out.expect_err("a failure");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = crate::testing::text(err.into_response()).await;
        let body: serde_json::Value = serde_json::from_str(&body).expect("problem json");
        assert_eq!(body, crate::testing::internal_document());
    }

    #[test]
    fn a_success_passes_through_untouched() {
        let out: Result<i32, HttpError> = Ok::<_, Leaky>(7).opaque();
        assert_eq!(out.ok(), Some(7));
    }
}
