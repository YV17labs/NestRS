//! Covers `src/system_unit.rs`: work a binary runs with its app's services is one unit of the
//! bound unit of work, which says how it ended.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nest_rs_core::__private::{HookFuture, LifecycleUnitOfWork};
use nest_rs_core::operation_log::{self, Unit};
use nest_rs_core::unit::SYSTEM_UNIT;
use nest_rs_core::{App, current_trace_id, module, panic};
use nest_rs_testing::LogCapture;

use crate::lifecycle::{Opened, UnitsOnRecord, opened};

#[module]
struct ReportModule;

pub(crate) async fn bound_to(unit_of_work: impl LifecycleUnitOfWork) -> App {
    App::builder()
        .provide_dyn::<dyn LifecycleUnitOfWork>(Arc::new(unit_of_work))
        .module::<ReportModule>()
        .build()
        .await
        .expect("the module boots")
}

/// What a service of the app answers a failure with.
#[derive(Debug, PartialEq)]
struct Refused;

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the report has no rows")
    }
}

impl std::error::Error for Refused {}

#[tokio::test]
async fn a_command_s_work_is_one_unit_of_the_bound_unit_of_work() {
    let app = bound_to(UnitsOnRecord).await;
    let called = AtomicBool::new(false);
    drop(app.system_unit(|| {
        called.store(true, Ordering::Relaxed);
        async { Ok::<_, Refused>(()) }
    }));
    assert!(!called.load(Ordering::Relaxed), "nothing awaited it");

    let service = async || Ok::<_, Refused>((opened(), current_trace_id()));
    let (unit, trace) = app.system_unit(service).await.expect("it ran");
    let whole = Opened {
        unit: SYSTEM_UNIT.name(),
        transactional: true,
        deadline: None,
    };
    assert_eq!(unit, Some(whole));
    let (unit, another) = app
        .system_unit(service)
        .transactional(false)
        .await
        .expect("it ran");
    let on_the_pool = Opened {
        transactional: false,
        ..whole
    };
    assert_eq!(unit, Some(on_the_pool));
    assert!(trace.is_some() && trace != another, "a trace of its own");

    let refused = app.system_unit(|| async { Err::<(), _>(Refused) }).await;
    let refused = refused.expect_err("it fails");
    assert_eq!(refused.downcast_ref(), Some(&Refused), "as it stands");
}

#[tokio::test]
async fn with_none_bound_it_is_refused() {
    let logs = LogCapture::install();
    let app = App::builder().module::<ReportModule>().build().await;
    let app = app.expect("the module boots");

    let refused = app
        .system_unit(|| async { panic!("it ran in no unit") as Result<(), Refused> })
        .await
        .expect_err("nothing would undo it");

    assert_eq!(
        refused.to_string(),
        "the app binds no unit of work: import the module that opens its database",
    );
    logs.expect_none(operation_log::TARGET, SYSTEM_UNIT.name());
}

#[tokio::test]
async fn a_failed_unit_s_span_says_why() {
    let logs = LogCapture::install();
    let app = bound_to(UnitsOnRecord).await;
    let failed = app.system_unit(|| async { Err::<(), _>(Refused) }).await;
    assert!(failed.is_err());

    let span = logs.expect_span(SYSTEM_UNIT.target(), SYSTEM_UNIT.name());
    let why = span.field("otel.status_description");
    assert_eq!(why.as_deref(), Some("the report has no rows"));
}

/// A unit of work whose every commit fails.
struct Unkept;

impl LifecycleUnitOfWork for Unkept {
    fn run<'a>(
        &'a self,
        _: Unit,
        _: bool,
        _: Option<tokio::time::Instant>,
        work: HookFuture<'a>,
    ) -> HookFuture<'a> {
        Box::pin(async {
            work.await?;
            anyhow::bail!("the commit was refused")
        })
    }
}

#[tokio::test]
async fn its_line_says_how_it_ended() {
    let logs = LogCapture::install();
    let app = bound_to(UnitsOnRecord).await;

    let kept = app.system_unit(|| async { Ok::<_, Refused>(3) }).await;
    assert_eq!(kept.expect("it ran"), 3);
    let failed = app.system_unit(|| async { Err::<(), _>(Refused) }).await;
    assert!(failed.is_err());
    let panicked = panic::contain(async {
        app.system_unit(|| async { panic!("in the work") as Result<(), Refused> })
            .await
    });
    assert!(panicked.await.is_err(), "a panic goes on to its caller");
    let panicked = panic::contain(async {
        app.system_unit(|| -> std::future::Ready<Result<(), Refused>> { panic!("before it") })
            .await
    });
    assert!(panicked.await.is_err(), "as one met before its work begins");
    tokio::select! {
        biased;
        _ = app.system_unit(std::future::pending::<Result<(), Refused>>) => {
            unreachable!("it never ends")
        }
        () = std::future::ready(()) => {}
    }
    let unkept = bound_to(Unkept).await;
    let unkept = unkept.system_unit(|| async { Ok::<_, Refused>(()) }).await;
    let unkept = unkept.expect_err("nothing was kept");
    assert_eq!(unkept.to_string(), "the commit was refused");

    let lines = logs.find(operation_log::TARGET, SYSTEM_UNIT.name());
    let outcomes: Vec<_> = lines.iter().map(|line| line.field("outcome")).collect();
    let said = [
        operation_log::OK,
        operation_log::ERROR,
        operation_log::PANIC,
        operation_log::PANIC,
        operation_log::CANCELLED,
        operation_log::ERROR,
    ];
    assert_eq!(outcomes, said.map(|outcome| Some(outcome.to_owned())));
    for line in &lines {
        assert_eq!(line.level, "info", "{line:#?}");
        assert!(line.trace_id.is_some() && line.span_id.is_some());
        assert!(line.actor_id.is_none(), "it works for no one: {line:#?}");
        assert!(line.field(operation_log::DURATION_MS).is_some());
    }
}
