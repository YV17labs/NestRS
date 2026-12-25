//! [`ScheduleView`] — what a layer reads of the tick it runs around, and how it
//! skips one.

use std::fmt;
use std::sync::OnceLock;
use std::time::SystemTime;

use nest_rs_core::{Edge, EdgeView, Settled, UnitView};

use crate::Replicas;
use crate::scheduler::JobId;

/// The schedule edge's view of one tick, which a layer written for ticks names:
/// the job it runs, the occurrence it claimed and how many replicas fire it.
///
/// A layer settles the tick without running it through [`skip`](Self::skip) —
/// a maintenance window, a feature switched off:
///
/// ```
/// use std::sync::atomic::{AtomicBool, Ordering};
///
/// use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
/// use nest_rs_schedule::ScheduleView;
///
/// #[derive(Layer)]
/// struct MaintenanceInterceptor {
///     on: AtomicBool,
/// }
///
/// #[async_trait]
/// impl Interceptor<ScheduleView> for MaintenanceInterceptor {
///     async fn intercept(
///         &self,
///         cx: &mut UnitContext<'_, ScheduleView>,
///         next: Next<'_>,
///     ) -> Outcome {
///         if self.on.load(Ordering::Relaxed) {
///             return Ok(cx.view_mut().skip());
///         }
///         next.run(cx).await
///     }
/// }
/// ```
pub struct ScheduleView {
    id: JobId,
    /// The identity [`job`](Self::job) spells, on its first read: a tick no
    /// layer asks pays nothing for it.
    job: OnceLock<String>,
    occurrence: Option<SystemTime>,
    replicas: Replicas,
}

impl ScheduleView {
    pub(crate) const fn new(id: JobId, occurrence: Option<SystemTime>, replicas: Replicas) -> Self {
        Self {
            id,
            job: OnceLock::new(),
            occurrence,
            replicas,
        }
    }

    /// The job, as `key = "…"` spells its identity: its crate, its host struct
    /// and its method (`features::NotificationsTasks::purge_expired`), or the
    /// key it pins.
    pub fn job(&self) -> &str {
        self.job.get_or_init(|| self.id.key())
    }

    /// The occurrence a job firing once claimed — the instant it fell due;
    /// `None` for a job firing on every replica, which claims none.
    pub fn occurrence(&self) -> Option<SystemTime> {
        self.occurrence
    }

    /// How many replicas fire the job.
    pub fn replicas(&self) -> Replicas {
        self.replicas
    }

    /// Settle the tick without running the rest of it. The scheduler gives a
    /// tick no retry: the next occurrence runs as scheduled.
    ///
    /// From an exception filter, it answers a failed tick: the failure is said
    /// at `warn` rather than `error`, and its unit of work still rolls back.
    pub fn skip(&mut self) -> Settled {
        nest_rs_core::__private::settled()
    }
}

impl fmt::Debug for ScheduleView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScheduleView")
            .field("job", &self.job())
            .field("occurrence", &self.occurrence)
            .field("replicas", &self.replicas)
            .finish()
    }
}

impl EdgeView for ScheduleView {
    const EDGE: Edge = Edge::Schedule;
}

impl UnitView for ScheduleView {}
