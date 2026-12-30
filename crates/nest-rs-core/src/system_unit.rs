//! [`SystemUnit`] — work a binary of the app runs with its services, as one unit of work.

use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;

use anyhow::{Result, bail};
use tracing::Instrument as _;

use crate::lifecycle::LifecycleUnitOfWork;
use crate::operation_log::{ERROR, FiledOnce, Line, OK, Unwinding, record_cause};
use crate::unit::SYSTEM_UNIT;
use crate::{Correlation, RequestContinuation};

/// Work and the unit of work it runs in, as [`App::system_unit`](crate::App::system_unit)
/// returns it.
#[must_use = "a unit runs nothing until it is awaited"]
pub struct SystemUnit<'a, T> {
    unit_of_work: Option<Arc<dyn LifecycleUnitOfWork>>,
    transactional: bool,
    work: Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>,
}

impl<'a, T> SystemUnit<'a, T> {
    pub(crate) fn new(
        unit_of_work: Option<Arc<dyn LifecycleUnitOfWork>>,
        work: impl Future<Output = Result<T>> + Send + 'a,
    ) -> Self {
        Self {
            unit_of_work,
            transactional: true,
            work: Box::pin(work),
        }
    }

    /// Whether all of it is one transaction, as it is unless said: `false` keeps each statement
    /// as it is written and each `atomic` block whole, for work that lasts.
    pub fn transactional(self, transactional: bool) -> Self {
        Self {
            transactional,
            ..self
        }
    }
}

impl<'a, T: Send + 'a> IntoFuture for SystemUnit<'a, T> {
    type Output = Result<T>;
    type IntoFuture = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

impl<T: Send> SystemUnit<'_, T> {
    async fn run(self) -> Result<T> {
        let Self {
            unit_of_work,
            transactional,
            work,
        } = self;
        let Some(unit_of_work) = unit_of_work else {
            bail!("the app binds no unit of work: import the module that opens its database");
        };
        crate::way_down::command(SYSTEM_UNIT.name());
        let correlation = Correlation::minted(None);
        let span = crate::operation_span!(SYSTEM_UNIT, &correlation);
        let line = FiledOnce::new(
            UnitLine {
                continuation: RequestContinuation::new(None, correlation.clone()),
                span: span.clone(),
                started: std::time::Instant::now(),
            },
            Unwinding::Own,
        );
        let mut answer = None;
        let ran = unit_of_work.run(
            SYSTEM_UNIT,
            transactional,
            None,
            Box::pin(async {
                answer = Some(work.await?);
                Ok(())
            }),
        );
        let ended = crate::with_request_scope(None, correlation, ran)
            .instrument(span.clone())
            .await;
        match ended {
            Ok(()) => line.file(OK),
            Err(failed) => {
                record_cause(&span, &crate::error_message(&*failed));
                line.file(ERROR);
                return Err(failed);
            }
        }
        answer.ok_or_else(|| anyhow::anyhow!("the app's unit of work kept a unit it never ran"))
    }
}

/// A unit's `lifecycle.system_unit` line: `cancelled` where its caller drops it, `panic` where its
/// work does.
struct UnitLine {
    continuation: RequestContinuation,
    span: tracing::Span,
    started: std::time::Instant,
}

impl Line for UnitLine {
    fn file(&mut self, outcome: &'static str) {
        self.continuation.enter(|| {
            crate::operation_line!(
                SYSTEM_UNIT,
                span: &self.span,
                outcome: outcome,
                started: self.started,
            );
        });
    }
}
