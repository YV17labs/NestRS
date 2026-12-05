//! What handling one foreign message is — a message on a queue that no push
//! through [`Jobs`](crate::Jobs) sealed, its body the sender's own (an S3
//! event notification, another system's command) — written once for every
//! backend's listener: the `queue.message` span and line, one unit of work cut
//! at its timeout, the handler's panic contained, its failure said once.
//!
//! A backend's listener owns the transport around it: receiving, the lease,
//! acknowledging a handled message and leaving a failed one to be delivered
//! again. A foreign message has no envelope, so no trace, actor or tenant
//! crosses with it, and no retry budget: what bounds its redeliveries is the
//! backend's own (SQS's redrive policy).

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nest_rs_core::operation_log::{self, FiledOnce, Line, Unwinding};
use nest_rs_core::panic::panic_message;
use nest_rs_core::{Correlation, RequestScope, error_message, with_request_scope};
use nest_rs_database::__private::run_unit_bounded;
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec};
use tracing::Instrument;

use crate::consume::PROCESS;
use crate::{TARGET, unit};

/// One foreign message, as the listener handing it over names it: the
/// coordinates its span and its line carry, never its body.
#[derive(Clone, Copy, Debug)]
pub struct ForeignDelivery<'a> {
    /// The backend's `messaging.system` (`aws_sqs`).
    pub system: &'static str,
    /// The queue the message was received from.
    pub queue: &'a str,
    /// The backend's id of the message.
    pub message_id: &'a str,
    /// How many times the backend has handed the message over, this time
    /// included.
    pub receive_count: u32,
    /// The listener handling it, as an app writes its type.
    pub host: &'a str,
}

/// How handling one foreign message ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Handled {
    /// The handler answered `Ok` and its unit of work committed: the listener
    /// acknowledges the message.
    Done,
    /// The handler failed, panicked, ran past its timeout, or its commit was
    /// not honoured; nothing it wrote stands, and the listener leaves the
    /// message to be delivered again.
    Failed,
}

/// A handler cut at its timeout.
#[derive(Debug, thiserror::Error)]
#[error(
    "the message's handler did not end within its {0:?} timeout, and was cut: its writes rolled \
     back, and the message is delivered again"
)]
struct HandlerTimedOut(Duration);

/// The `queue.message` line, filed once however the handling ends — dropped
/// before it settled, `cancelled`.
struct MessageLine {
    queue: String,
    host: String,
    message_id: String,
    receive_count: u32,
    started: Instant,
    span: tracing::Span,
}

impl Line for MessageLine {
    fn file(&mut self, outcome: &'static str) {
        nest_rs_core::operation_line!(
            unit::MESSAGE,
            span: &self.span,
            outcome: outcome,
            started: self.started,
            queue = %self.queue,
            host = %self.host,
            message_id = %self.message_id,
            receive_count = self.receive_count,
        );
    }
}

/// Handle one foreign message: `body`, the listener's call, run as one
/// `queue.message` unit of work through `unit_of_work` — one transaction,
/// committed when it answers `Ok` — under `scope`, in a trace of its own, cut
/// at `timeout`. A failure is said once, at `error`, with its whole chain; the
/// message's body is never read here.
pub async fn handle<B>(
    delivery: ForeignDelivery<'_>,
    scope: Arc<RequestScope>,
    unit_of_work: Option<&Arc<dyn UnitOfWork>>,
    timeout: Duration,
    body: B,
) -> Handled
where
    B: Future<Output = anyhow::Result<()>> + Send,
{
    let ForeignDelivery {
        system,
        queue,
        message_id,
        receive_count,
        host,
    } = delivery;
    let correlation = Correlation::minted(None);
    // `.instrument`, never an entered guard held across `.await`.
    let span = nest_rs_core::operation_span!(
        unit::MESSAGE,
        &correlation,
        otel.name = %format_args!("{PROCESS} {queue}"),
        messaging.system = system,
        messaging.operation.name = PROCESS,
        messaging.operation.type = PROCESS,
        messaging.destination.name = queue,
        messaging.message.id = message_id,
        receive_count,
        host,
    );
    let handling = async move {
        let line = FiledOnce::new(
            MessageLine {
                queue: queue.to_owned(),
                host: host.to_owned(),
                message_id: message_id.to_owned(),
                receive_count,
                started: Instant::now(),
                span: tracing::Span::current(),
            },
            Unwinding::Own,
        );
        let deadline = tokio::time::Instant::now() + timeout;
        let spec = UnitSpec::new(
            unit::MESSAGE,
            ExecutorScope::Job,
            TransactionPolicy::PerUnit,
        );
        let ran = nest_rs_core::panic::contain(run_unit_bounded(
            unit_of_work,
            spec,
            deadline,
            body,
            Result::is_ok,
            |why| Err(anyhow::Error::new(why)),
            move || Err(anyhow::Error::new(HandlerTimedOut(timeout))),
        ))
        .await;
        let (outcome, handled) = match ran {
            Ok(Ok(())) => (operation_log::OK, Handled::Done),
            Ok(Err(error)) => {
                let said = error_message(error.as_ref());
                operation_log::record_cause(&line.span, &said);
                tracing::error!(
                    target: TARGET,
                    error = %said,
                    "queue message failed; it is delivered again once its lease lapses",
                );
                (operation_log::ERROR, Handled::Failed)
            }
            Err(panic) => {
                operation_log::record_cause(&line.span, &panic_message(panic.as_ref()));
                nest_rs_core::contained_panic!(
                    target: TARGET,
                    panic.as_ref(),
                    "queue message handler panicked; it is delivered again once its lease lapses",
                );
                (operation_log::PANIC, Handled::Failed)
            }
        };
        line.file(outcome);
        handled
    };
    with_request_scope(Some(scope), correlation, handling)
        .instrument(span)
        .await
}

#[cfg(test)]
mod tests {
    use nest_rs_core::Container;
    use nest_rs_testing::LogCapture;

    use super::*;

    fn delivery() -> ForeignDelivery<'static> {
        ForeignDelivery {
            system: "aws_sqs",
            queue: "uploads",
            message_id: "m-1",
            receive_count: 2,
            host: "UploadsListener",
        }
    }

    fn scope() -> Arc<RequestScope> {
        Arc::new(RequestScope::new(
            Container::builder().build().expect("the container builds"),
        ))
    }

    #[tokio::test]
    async fn an_ok_handler_is_done_and_files_its_line() {
        let logs = LogCapture::install();
        let handled = handle(delivery(), scope(), None, Duration::from_secs(5), async {
            Ok(())
        })
        .await;
        assert_eq!(handled, Handled::Done);
        let line = logs.expect_one(operation_log::TARGET, unit::MESSAGE.name());
        assert_eq!(line.field("outcome").as_deref(), Some(operation_log::OK));
        assert_eq!(line.field("queue").as_deref(), Some("uploads"));
        assert_eq!(line.field("receive_count").as_deref(), Some("2"));
    }

    #[tokio::test]
    async fn a_failure_is_said_once_with_its_chain() {
        let logs = LogCapture::install();
        let handled = handle(delivery(), scope(), None, Duration::from_secs(5), async {
            Err(anyhow::anyhow!("the ledger refused it").context("importing the upload"))
        })
        .await;
        assert_eq!(handled, Handled::Failed);
        let said = logs.expect_one(
            TARGET,
            "queue message failed; it is delivered again once its lease lapses",
        );
        let error = said.field("error").unwrap_or_default();
        assert!(
            error.contains("importing the upload") && error.contains("the ledger refused it"),
            "{error}"
        );
        let line = logs.expect_one(operation_log::TARGET, unit::MESSAGE.name());
        assert_eq!(line.field("outcome").as_deref(), Some(operation_log::ERROR));
    }

    /// Every field the process duration is keyed by is one a message's span
    /// fills, failed or not: one it never filled would key every duration
    /// without it.
    #[tokio::test]
    async fn every_field_a_messages_duration_is_keyed_by_is_one_its_span_fills() {
        let logs = LogCapture::install();
        handle(delivery(), scope(), None, Duration::from_secs(5), async {
            Ok(())
        })
        .await;
        handle(delivery(), scope(), None, Duration::from_secs(5), async {
            Err(anyhow::anyhow!("refused"))
        })
        .await;
        let spans: Vec<_> = logs
            .spans()
            .into_iter()
            .filter(|span| span.target == TARGET && span.name == unit::MESSAGE.name())
            .collect();
        assert_eq!(spans.len(), 2);
        for span in spans {
            assert_eq!(
                span.duration_keys_left_empty(&unit::MESSAGE),
                Some(vec![]),
                "{:?}",
                span.fields,
            );
        }
    }

    #[tokio::test]
    async fn a_panic_and_a_timeout_fail_the_message() {
        let _logs = LogCapture::install();
        let panicked = handle(delivery(), scope(), None, Duration::from_secs(5), async {
            panic!("boom")
        })
        .await;
        assert_eq!(panicked, Handled::Failed);
        let cut = handle(
            delivery(),
            scope(),
            None,
            Duration::from_millis(10),
            async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(())
            },
        )
        .await;
        assert_eq!(cut, Handled::Failed);
    }
}
