//! The kernel's **close** step: each resource a module opened is closed once,
//! after every shutdown hook, the one installed last first and each before what it
//! was built from, within what the hooks left of their budget.
//!
//! A module attaches its close with
//! [`ContainerBuilder::provide_close`](crate::ContainerBuilder::provide_close).
//! Every way an app ends — [`App::run`](crate::App::run) returning,
//! [`App::close`](crate::App::close), a boot that failed — drains them, so a
//! pool says goodbye to its server rather than letting its sockets fall when
//! the process exits.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::time::Instant;

use crate::container::Container;
use crate::discovery::Discovery;
use crate::millis::millis;
use crate::panic;

type Closing = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// Start closing the resource the final container holds, unless the app was handed it,
/// and each one built all the same under a double; none when nothing provides it.
type Close = Box<dyn Fn(&Container, bool) -> Vec<Closing> + Send + Sync>;

/// A `T` a module built while a test's double, or a seed, held its place: nothing
/// resolves it, and it is closed all the same.
pub(crate) struct Displaced<T>(pub(crate) Arc<T>);

/// A close a module attached with
/// [`ContainerBuilder::provide_close`](crate::ContainerBuilder::provide_close)
/// — readable through [`Discovery::meta`], built only by the kernel; its name
/// is the resource's short type name.
pub struct CloseContribution {
    name: String,
    resource: TypeId,
    /// Whether it ends what the app was handed too.
    whoever_opened: bool,
    close: Close,
}

impl CloseContribution {
    pub(crate) fn new<T, F, Fut>(close: F) -> Self
    where
        T: Any + Send + Sync,
        F: Fn(Arc<T>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        Self {
            name: crate::type_name::short_type_name::<T>(),
            resource: TypeId::of::<T>(),
            whoever_opened: false,
            close: Box::new(move |container, handed_in| {
                let held = (!handed_in).then(|| container.get::<T>()).flatten();
                let displaced = Discovery::new(container).meta::<Displaced<T>>();
                displaced
                    .iter()
                    .map(|it| Arc::clone(&it.meta.0))
                    .chain(held)
                    .map(|resource| Box::pin(close(resource)) as Closing)
                    .collect()
            }),
        }
    }

    /// The same close, ending a value the app was handed too.
    pub(crate) fn whoever_opened(mut self) -> Self {
        self.whoever_opened = true;
        self
    }

    /// The resource this close ends, as the lines naming it say it
    /// (`"DatabaseConnection"`).
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// What one factory or listed provider registers, its own type first, and what it says it
/// reads.
pub(crate) struct Reads {
    pub(crate) provides: Vec<TypeId>,
    pub(crate) inputs: Vec<TypeId>,
}

/// What the close step reads off the container's registrations: the order the closes
/// run back through, and what the app handed in rather than a module opening it.
#[derive(Default)]
pub(crate) struct InstallRecord {
    order: HashMap<TypeId, usize>,
    /// What a `register` built out of reads nothing shows, and that something placed
    /// before it may have read all the same.
    unsure: HashSet<TypeId>,
    handed_in: HashSet<TypeId>,
}

impl InstallRecord {
    /// `installed` in its own order, each type moved past what `reads` says it reads, and
    /// one of `read_unseen` past all that was installed before it.
    pub(crate) fn new(
        installed: &[TypeId],
        reads: &[Reads],
        read_unseen: &HashSet<TypeId>,
        handed_in: HashSet<TypeId>,
    ) -> Self {
        let says: HashMap<TypeId, &Reads> = reads
            .iter()
            .flat_map(|said| said.provides.iter().map(move |key| (*key, said)))
            .collect();
        let inputs = |key: &TypeId| says.get(key).map_or(&[][..], |said| &said.inputs);
        let provider_of = |key: &TypeId| says.get(key).map_or(*key, |said| said.provides[0]);
        let mut waiting = installed.to_vec();
        let mut order = HashMap::new();
        let mut unsure = HashSet::new();
        while !waiting.is_empty() {
            let place = |id: &TypeId| waiting.iter().position(|it| it == id);
            let awaited = |key: &TypeId| inputs(key).iter().find_map(place);
            let ready = waiting.iter().enumerate().position(|(at, key)| {
                let waits = at > 0 && read_unseen.contains(key) && !says.contains_key(key);
                !waits && awaited(key).is_none()
            });
            let next = ready.unwrap_or_else(|| {
                // What the first one waits on, itself held back by reads nothing shows.
                // Bounded, so providers injecting each other end it too.
                let mut held = 0;
                for _ in 0..waiting.len() {
                    let Some(at) = awaited(&waiting[held]) else {
                        break;
                    };
                    held = at;
                }
                if awaited(&waiting[held]).is_none() {
                    let maybe_read = |key: &&TypeId| !reaches(**key, waiting[held], &inputs);
                    unsure.extend(waiting[..held].iter().filter(maybe_read).copied());
                }
                held
            });
            let provider = provider_of(&waiting[next]);
            waiting.retain(|it| {
                let placed = provider_of(it) == provider;
                if placed {
                    order.insert(*it, order.len());
                }
                !placed
            });
        }
        Self {
            order,
            unsure,
            handed_in,
        }
    }
}

/// Whether `from` reads `to`, through what each says it reads.
fn reaches<'a>(from: TypeId, to: TypeId, inputs: &impl Fn(&TypeId) -> &'a [TypeId]) -> bool {
    let (mut seen, mut left) = (HashSet::new(), vec![from]);
    while let Some(key) = left.pop() {
        if key == to {
            return true;
        }
        if seen.insert(key) {
            left.extend(inputs(&key));
        }
    }
    false
}

/// Say at boot which resource may close before what still reads it, for want of anything
/// saying what built it.
pub(crate) fn report_unsure(container: &Container, installed: &InstallRecord) {
    for contribution in Discovery::new(container).meta::<CloseContribution>() {
        if installed.unsure.contains(&contribution.meta.resource) {
            tracing::warn!(
                target: crate::target::LIFECYCLE,
                close = contribution.meta.name(),
                "nothing says what this resource was built from, so it may close before what \
                 still reads it: list it in a module's `providers`, or queue it with \
                 `provide_factory_after`",
            );
        }
    }
}

/// Run every attached close against `container`, the resource installed last
/// first — attach order breaking a tie — under `deadline`: an error is filed
/// at `error`, a panic is contained, a close still waiting at the deadline is
/// abandoned at `warn`, and every later close still starts, polled once. A
/// resource the app was handed (a seed or a test's override) is the app's to
/// close, never the kernel's, but where its port closes whichever is bound.
pub(crate) async fn close_all(container: &Container, installed: &InstallRecord, deadline: Instant) {
    let mut contributions = Discovery::new(container).meta::<CloseContribution>();
    // Not attach order: a module attaches its close as it collects, before
    // the factories run in the order their inputs decide.
    contributions
        .sort_by_key(|contribution| installed.order.get(&contribution.meta.resource).copied());
    for contribution in contributions.iter().rev() {
        let contribution = &contribution.meta;
        let close = contribution.name();
        let handed_in =
            !contribution.whoever_opened && installed.handed_in.contains(&contribution.resource);
        if handed_in {
            tracing::debug!(
                target: crate::target::LIFECYCLE,
                close,
                "resource close skipped: the app was handed this value, so it is the app's to close",
            );
        }
        let closings = (contribution.close)(container, handed_in);
        if closings.is_empty() && !handed_in {
            tracing::debug!(
                target: crate::target::LIFECYCLE,
                close,
                "resource close skipped: nothing provides it",
            );
        }
        for closing in closings {
            run(close, closing, deadline).await;
        }
    }
}

/// Run one close, contained and bounded, and file how it ended.
async fn run(close: &str, closing: Closing, deadline: Instant) {
    tracing::debug!(target: crate::target::LIFECYCLE, close, "closing resource");
    crate::way_down::close(close);
    let started = Instant::now();
    // `timeout_at` polls the close before its timer, so past the deadline
    // it still runs once.
    match tokio::time::timeout_at(deadline, panic::contain(closing)).await {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(err))) => tracing::error!(
            target: crate::target::LIFECYCLE,
            close,
            error = %crate::error_message(&*err),
            "resource close failed",
        ),
        Ok(Err(payload)) => crate::contained_panic!(
            target: crate::target::LIFECYCLE,
            payload.as_ref(),
            "resource close panicked, and the closes after it still run",
            close,
        ),
        Err(_) => tracing::warn!(
            target: crate::target::LIFECYCLE,
            close,
            waited_ms = millis(started.elapsed()),
            budget_ms =
                millis(crate::SHUTDOWN_HOOKS_TIMEOUT),
            "resource close abandoned: the shutdown hooks' budget was spent while it waited, \
             and the closes after it still start",
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nest_rs_testing::LogCapture;

    use super::*;

    struct Pool;
    struct Cache;
    struct Seeded;

    static CLOSED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

    fn closed(name: &'static str) {
        CLOSED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(name);
    }

    fn said<const P: usize, const I: usize>(provides: [TypeId; P], inputs: [TypeId; I]) -> Reads {
        Reads {
            provides: provides.to_vec(),
            inputs: inputs.to_vec(),
        }
    }

    #[test]
    fn what_reads_one_key_of_a_provider_stands_past_each_of_them() {
        let [pool, bound, bound_again, cache] = [
            TypeId::of::<Pool>(),
            TypeId::of::<Arc<Pool>>(),
            TypeId::of::<Box<Pool>>(),
            TypeId::of::<Cache>(),
        ];
        let record = InstallRecord::new(
            &[cache, pool, bound, bound_again],
            &[
                said([pool, bound], []),
                said([pool, bound_again], []),
                said([cache], [pool]),
            ],
            &HashSet::new(),
            HashSet::new(),
        );

        assert_eq!(record.order[&cache], 3);
    }

    #[test]
    fn two_that_read_each_other_are_both_placed_and_neither_is_unsure() {
        let [pool, cache, seeded, unseen] = [
            TypeId::of::<Pool>(),
            TypeId::of::<Cache>(),
            TypeId::of::<Seeded>(),
            TypeId::of::<u8>(),
        ];
        let record = InstallRecord::new(
            &[seeded, unseen, pool, cache],
            &[
                said([seeded], [pool]),
                said([pool], [cache]),
                said([cache], [pool]),
            ],
            &HashSet::from([unseen]),
            HashSet::new(),
        );

        assert_eq!(record.order.len(), 4);
        assert!(record.order[&pool] < record.order[&seeded]);
        assert!(record.unsure.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn closes_run_last_installed_first_and_skip_what_the_app_was_handed_or_lacks() {
        let logs = LogCapture::install();
        let builder = Container::builder()
            .provide(Pool)
            .provide(Cache)
            .provide(Seeded)
            .provide_close::<Cache, _, _>(|_| async {
                closed("Cache");
                Ok(())
            })
            .provide_close::<Seeded, _, _>(|_| async {
                closed("Seeded");
                Ok(())
            })
            .provide_close::<Pool, _, _>(|_| async {
                closed("Pool");
                Ok(())
            })
            .provide_close::<u8, _, _>(|_| async {
                closed("u8");
                Ok(())
            });
        let installed = InstallRecord::new(
            &[
                TypeId::of::<Pool>(),
                TypeId::of::<Cache>(),
                TypeId::of::<Seeded>(),
            ],
            &[],
            &HashSet::new(),
            HashSet::from([TypeId::of::<Seeded>()]),
        );
        let container = builder.build().expect("the container builds");

        close_all(
            &container,
            &installed,
            Instant::now() + crate::SHUTDOWN_HOOKS_TIMEOUT,
        )
        .await;

        assert_eq!(
            *CLOSED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            ["Cache", "Pool"],
        );
        let absent = logs.expect_one(
            crate::target::LIFECYCLE,
            "resource close skipped: nothing provides it",
        );
        assert_eq!(absent.field("close").as_deref(), Some("u8"));
        let handed = logs.expect_one(
            crate::target::LIFECYCLE,
            "resource close skipped: the app was handed this value, so it is the app's to close",
        );
        assert_eq!(handed.field("close").as_deref(), Some("Seeded"));
    }

    #[tokio::test]
    async fn a_close_that_fails_or_panics_is_filed_and_the_next_still_runs() {
        let logs = LogCapture::install();
        let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let after = Arc::clone(&ran);
        let container = Container::builder()
            .provide(Pool)
            .provide(Cache)
            .provide(Seeded)
            .provide_close::<Pool, _, _>(move |_| {
                let after = Arc::clone(&after);
                async move {
                    after.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                }
            })
            .provide_close::<Cache, _, _>(|_| async { panic!("the socket was already gone") })
            .provide_close::<Seeded, _, _>(|_| async {
                Err(anyhow::anyhow!("the server refused the goodbye"))
            })
            .build()
            .expect("the container builds");

        close_all(
            &container,
            &InstallRecord::default(),
            Instant::now() + crate::SHUTDOWN_HOOKS_TIMEOUT,
        )
        .await;

        assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
        let failed = logs.expect_one(crate::target::LIFECYCLE, "resource close failed");
        assert_eq!(failed.level, "error");
        assert_eq!(failed.field("close").as_deref(), Some("Seeded"));
        let panicked = logs.expect_one(
            crate::target::LIFECYCLE,
            "resource close panicked, and the closes after it still run",
        );
        assert_eq!(panicked.field("close").as_deref(), Some("Cache"));
    }
}
