//! The caller's [`Ability`] as a value of the ambient context: the ability
//! guard attaches it for the unit, `nest-rs-seaorm`'s `Repo` reads it back.

use std::any::TypeId;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};

use nest_rs_core::__private::ReadsWithheld;
use nest_rs_core::{AmbientValue, Continuation, UnitContext};
use nest_rs_database::__private::installed_scope;
use nest_rs_database::{ExecutorScope, current_executor_scope};

use crate::Ability;
use crate::narrowing::{HeldPolicy, Narrowings};

/// The ability a unit runs under as the ambient context holds it — a type only
/// this crate builds, so no `with_ambient` or `cx.attach` elsewhere puts a
/// wider one there.
pub struct AmbientAbility {
    /// `None` where [`with_ability`] had nothing to narrow.
    pub(crate) held: Option<Arc<Ability>>,
    /// The rules [`with_ability`] was given there: what a guard running inside attaches holds
    /// them, and a job opened inside runs under them.
    pub(crate) given: Option<Arc<Ability>>,
    /// The policies whose rules it holds; none where none said so, as in a test.
    pub(crate) policies: Vec<HeldPolicy>,
    /// What it is narrowed to under each further policy and each ability given, kept so that
    /// every unit one of them narrows holds one ability, and its loads share a batch.
    pub(crate) narrowings: Mutex<Narrowings>,
}

impl AmbientAbility {
    /// `ability`, held as a guard attaches the caller's, whatever policy an ability guard
    /// reading it decides under.
    pub fn new(ability: impl Into<Arc<Ability>>) -> Self {
        Self::of(Some(ability.into()))
    }

    /// `held`, no policy named.
    fn of(held: Option<Arc<Ability>>) -> Self {
        Self {
            held,
            given: None,
            policies: Vec::new(),
            narrowings: Mutex::default(),
        }
    }

    /// `ability`, holding the rules of `policies` for whoever asks.
    pub fn under(ability: Arc<Ability>, policies: Vec<TypeId>) -> Self {
        let held = |policy| HeldPolicy {
            policy,
            caller: None,
        };
        Self::holding(ability, policies.into_iter().map(held).collect())
    }

    /// `ability`, holding the rules of `policies`.
    pub(crate) fn holding(ability: Arc<Ability>, policies: Vec<HeldPolicy>) -> Self {
        Self {
            policies,
            ..Self::new(ability)
        }
    }

    /// Holding none, `rules` given.
    fn giving(rules: Arc<Ability>) -> Arc<Self> {
        Arc::new(Self {
            given: Some(rules),
            ..Self::of(None)
        })
    }

    /// `ability` narrowed to the rules it runs under: the ability held, withheld from its reads
    /// or not, else those given around it.
    fn within(&self, ability: Arc<Ability>) -> Arc<Ability> {
        match &self.held {
            Some(held) => ability.narrowed_to(held),
            None => within_given(Some(self), ability),
        }
    }

    /// The ability held, or `None` where nothing was narrowed.
    pub fn ability(&self) -> Option<Arc<Ability>> {
        self.held.clone()
    }

    /// The ability in force: the one held, else in a job the rules given around it, since a
    /// job under none reads every row.
    fn in_force(&self) -> Option<&Arc<Ability>> {
        self.held.as_ref().or_else(|| {
            self.given
                .as_ref()
                .filter(|_| current_executor_scope() == Some(ExecutorScope::Job))
        })
    }
}

/// The caller's rules travel wherever the unit continues, and never into a
/// job's envelope: a job is system work.
impl AmbientValue for AmbientAbility {
    /// Into the answer the unit returned too: the rows it built were judged under
    /// it, so they answer where that answer resolves. Rules given where none was held judge
    /// nothing there, and a loader reads together the keys asked under any of them.
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        match into {
            Continuation::Envelope => None,
            Continuation::Answer if self.in_force().is_none() => {
                Some(Arc::clone(&NOTHING_NARROWED))
            }
            _ => Some(self),
        }
    }

    /// Re-entered inside another unit, a capture's ability is narrowed to the
    /// one that unit reads under, the same where it keeps to those rules already, and holds
    /// that unit's policies with its own, since naming none reads as holding every one;
    /// kept where that unit is a job or no unit at all — the capture continuing
    /// its own. A request reading under none keeps its reads closed, and holds it as rules
    /// given. Those, the ones given where the capture held none, and the ones it is re-entered
    /// in hold what runs there all the same.
    fn reenter(self: Arc<Self>) -> Option<Arc<Self>> {
        let running = nest_rs_core::ambient::<Self>();
        let around = running
            .as_deref()
            .filter(|running| running.held.is_none() && running.given.is_some());
        let Some(captured) = self.ability() else {
            if around.is_some() || current_executor_scope() == Some(ExecutorScope::Job) {
                return self.given.clone().map(narrowed).or(running);
            }
            return match (running, self.given.clone()) {
                (Some(running), Some(given)) => Some(Self::giving(running.within(given))),
                (Some(running), None) => running.__narrowing().or(Some(self)),
                (None, _) => Some(self),
            };
        };
        match current_ability() {
            Some(held) => {
                let both = captured.narrowed_to(&held);
                let mut policies = policies_held();
                policies.retain(|held| self.policies.iter().all(|own| own.policy != held.policy));
                if Arc::ptr_eq(&both, &captured) && policies.is_empty() {
                    return Some(self);
                }
                policies.extend(self.policies.iter().cloned());
                Some(Arc::new(Self::holding(both, policies)))
            }
            None if installed_scope(ExecutorScope::Job) != ExecutorScope::Job => {
                Some(Self::giving(match &running {
                    Some(running) => running.within(captured),
                    None => captured,
                }))
            }
            None if around.is_some() => Some(Arc::new(Self::holding(
                within_given(around, captured),
                self.policies.clone(),
            ))),
            None => Some(self),
        }
    }

    /// The rules it runs under, as rules given: a job's capture holding none reads under them,
    /// and a request's, whose reads stay closed, answers for no caller of another's.
    fn __narrowing(self: Arc<Self>) -> Option<Arc<Self>> {
        match &self.held {
            Some(held) => Some(Self::giving(Arc::clone(held))),
            None => self.given.is_some().then_some(self),
        }
    }
}

/// The ability in force in the running unit, withheld from its reads or not.
pub(crate) fn installed() -> Option<Arc<Ability>> {
    nest_rs_core::ambient::<AmbientAbility>().and_then(|running| running.in_force().cloned())
}

/// The [`Ability::id`] of the ability [`installed`] answers, read without a clone:
/// a wire row checks it at every column it writes.
pub(crate) fn installed_id() -> Option<u64> {
    nest_rs_core::ambient::<AmbientAbility>()?
        .in_force()
        .map(|ability| ability.id())
}

/// The ability the unit `cx` runs carries: attached earlier in its stage, else
/// ambient.
pub(crate) fn carried(cx: &UnitContext<'_>) -> Option<Arc<Ability>> {
    cx.ambient::<AmbientAbility>()
        .and_then(|held| held.ability())
}

/// The [`Ability`] the running unit's reads run under, or `None` outside a
/// request, in a request that runs no authorization, on a unit whose posture
/// names neither an entity nor a capability, and for a visitor anywhere but a
/// unit naming the entity it reads: there the ability the guard attached is
/// withheld, so a read no posture named fails closed. A job withholds nothing:
/// `None` there reads as system work, wider than what it holds.
pub fn current_ability() -> Option<Arc<Ability>> {
    let held = installed()?;
    let withheld = nest_rs_core::ambient::<ReadsWithheld>().is_some()
        || (held.is_visitor() && nest_rs_core::ambient::<VisitorReadNamed>().is_none());
    (!withheld || current_executor_scope() == Some(ExecutorScope::Job)).then_some(held)
}

/// Whether [`current_ability`] answers none because of a visitor's ability the
/// running unit holds off the unit naming its read: a nested GraphQL field, a
/// relation's batch. A unit whose own posture names no read says so by
/// [`ReadsWithheld`], and a line there has a posture to ask for.
pub fn visitors_read_unnamed() -> bool {
    installed().is_some_and(|held| held.is_visitor())
        && nest_rs_core::ambient::<VisitorReadNamed>().is_none()
        && nest_rs_core::ambient::<ReadsWithheld>().is_none()
}

/// Ambient on a unit whose `#[public(Action, Entity)]` admitted a visitor: what
/// that visitor reads is named, so its rows and its fields are its grant's. What
/// runs off that unit, a nested GraphQL field or a relation's batch, names nothing,
/// and a visitor's ability is withheld there.
pub(crate) struct VisitorReadNamed;

impl AmbientValue for VisitorReadNamed {}

/// Run `fut` under `ability` narrowed to what the running unit already runs
/// under, never wider.
///
/// Inside a unit holding an ability — a request its guard authorized, a job
/// already narrowed — `fut` runs under what both allow. A job holds none and
/// reads unscoped, so there `fut` runs under `ability`: a job narrowing its
/// system work to a principal's. Anywhere else — a request no ability guard
/// authorized, outside every unit — a read that failed closed still does.
///
/// Around the guards of a unit, as in an `#[interceptor(stage = unit)]`, it holds
/// what they attach to `ability` too, and a job opened inside it runs under `ability`.
///
/// Rules `fut` already runs under change nothing, and units given the same rules, built
/// anew or not, run under one ability: the fields of a GraphQL list, each narrowed alike,
/// load in one batch. Rules differing at each call, such as those reading the clock, load
/// apart, so read it once a request.
///
/// An ability holds every rule set it was narrowed to. A task that spawns its own
/// successor spawns it outside `fut`, or each one runs under one rule set more.
///
/// No public function widens it: the ability is ambient through a type only
/// this crate builds, so the kernel's own install refuses one.
///
/// ```compile_fail,E0277
/// # use std::sync::Arc;
/// # use nest_rs_authz::AbilityBuilder;
/// # let ability = AbilityBuilder::new().build()?;
/// let widened = nest_rs_core::with_ambient(Arc::new(ability), async {});
/// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
/// ```
pub fn with_ability<F: Future>(ability: Arc<Ability>, fut: F) -> impl Future<Output = F::Output> {
    nest_rs_core::__private::with_ambient_from(move || narrowed(ability), fut)
}

/// The policies of the ability the running unit holds.
fn policies_held() -> Vec<HeldPolicy> {
    nest_rs_core::ambient::<AmbientAbility>()
        .map(|held| held.policies.clone())
        .unwrap_or_default()
}

/// What [`with_ability`] installs where it runs: the intersection with the
/// ability held, `ability` in a job holding none, and elsewhere no ability,
/// `ability` kept for a guard to hold.
fn narrowed(ability: Arc<Ability>) -> Arc<AmbientAbility> {
    let running = nest_rs_core::ambient::<AmbientAbility>();
    if let Some(running) = &running
        && let Some(held) = running.in_force()
    {
        return Arc::clone(running).narrowed_to(held, ability);
    }
    if current_executor_scope() == Some(ExecutorScope::Job) {
        return Arc::new(AmbientAbility::new(ability));
    }
    AmbientAbility::giving(within_given(running.as_deref(), ability))
}

/// `ability` narrowed to the rules given around where `running`, which holds none, runs.
pub(crate) fn within_given(
    running: Option<&AmbientAbility>,
    ability: Arc<Ability>,
) -> Arc<Ability> {
    match running.and_then(|running| running.given.as_ref()) {
        Some(given) => ability.narrowed_to(given),
        None => ability,
    }
}

/// What judges an answer, and a loader's key, where [`with_ability`] had nothing to narrow: one
/// value, since a loader reads apart the keys asked under two.
static NOTHING_NARROWED: LazyLock<Arc<AmbientAbility>> =
    LazyLock::new(|| Arc::new(AmbientAbility::of(None)));

/// Run `fut` under `ability`, in place of whatever the unit carries: the
/// testing harness's request unit, and a framework suite's. It stands in for a
/// unit naming its read, so a visitor's reads are licensed too.
pub fn install_ability<F: Future>(
    ability: Arc<Ability>,
    fut: F,
) -> impl Future<Output = F::Output> {
    nest_rs_core::with_ambient(
        Arc::new(AmbientAbility::new(ability)),
        nest_rs_core::with_ambient(Arc::new(VisitorReadNamed), fut),
    )
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use nest_rs_core::{Continuation, RequestContinuation};
    use nest_rs_database::__private::{with_job_executor, with_request_executor};
    use nest_rs_database::Executor;

    use super::*;
    use crate::{AbilityBuilder, Action};

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    fn ability() -> Arc<Ability> {
        Arc::new(
            AbilityBuilder::new()
                .build()
                .expect("an empty rule set builds"),
        )
    }

    /// An ability reading every widget.
    fn reading() -> Arc<Ability> {
        let mut ab = AbilityBuilder::new();
        ab.can(Action::Read, widget::Entity);
        Arc::new(ab.build().expect("a valid rule set"))
    }

    /// Whether the ability the running unit reads under may read widgets, or
    /// `None` when it runs under none.
    fn reads_widgets() -> Option<bool> {
        current_ability()
            .map(|ability| ability.can_class(Action::Read, TypeId::of::<widget::Entity>()))
    }

    struct Handle;

    impl Executor for Handle {
        fn holds(&self) -> nest_rs_database::Holds<'_> {
            nest_rs_database::Holds::Pool(self)
        }
    }

    impl nest_rs_database::HeldPool for Handle {
        fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
            unreachable!("no test opens a block on this handle")
        }

        fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
            None
        }
    }

    #[tokio::test]
    async fn a_request_holding_no_ability_is_given_none() {
        let read = with_request_executor(
            Arc::new(Handle),
            with_ability(reading(), async { reads_widgets() }),
        )
        .await;
        assert_eq!(read, None, "a request's reads fail closed, and stay so");
    }

    #[tokio::test]
    async fn no_unit_is_given_an_ability() {
        assert_eq!(
            with_ability(reading(), async { reads_widgets() }).await,
            None
        );
    }

    #[tokio::test]
    async fn a_job_narrows_its_unscoped_reads_to_the_ability_it_is_handed() {
        let narrowed = reading();
        let installed = with_job_executor(
            Arc::new(Handle),
            with_ability(Arc::clone(&narrowed), async { current_ability() }),
        )
        .await;
        assert!(installed.is_some_and(|installed| Arc::ptr_eq(&installed, &narrowed)));
    }

    #[tokio::test]
    async fn a_job_opened_inside_rules_given_outside_every_unit_reads_under_them() {
        let given = ability();
        let (running, judging, narrowed) = with_ability(
            Arc::clone(&given),
            with_job_executor(Arc::new(Handle), async {
                (
                    current_ability(),
                    installed_id(),
                    with_ability(reading(), async { reads_widgets() }).await,
                )
            }),
        )
        .await;
        assert!(
            running.is_some_and(|running| Arc::ptr_eq(&running, &given)),
            "none in a job reads as system work, every row",
        );
        assert_eq!(judging, Some(given.id()), "and judges the rows it answers");
        assert_eq!(narrowed, Some(false), "the rules given read no widget");
    }

    #[tokio::test]
    async fn a_batch_a_job_given_rules_loads_reads_under_them() {
        let batch = with_ability(
            ability(),
            with_job_executor(Arc::new(Handle), async {
                RequestContinuation::capture(Continuation::Batch)
            }),
        )
        .await
        .expect("a unit runs");
        let read = batch
            .scope(with_job_executor(Arc::new(Handle), async {
                reads_widgets()
            }))
            .await;
        assert_eq!(read, Some(false));
    }

    #[tokio::test]
    async fn a_capture_holding_none_re_entered_in_a_narrowed_job_widens_nothing() {
        let given = with_request_executor(
            Arc::new(Handle),
            with_ability(reading(), async {
                (
                    RequestContinuation::capture(Continuation::Commit),
                    RequestContinuation::capture(Continuation::Batch),
                )
            }),
        )
        .await;
        for captured in [given.0, given.1] {
            let captured = captured.expect("a unit runs");
            let read = with_job_executor(
                Arc::new(Handle),
                with_ability(ability(), captured.scope(async { reads_widgets() })),
            )
            .await;
            assert_eq!(read, Some(false), "the job reads no widget");
        }
    }

    /// Whether what `captured` runs may read widgets, and whether an ability judges it.
    async fn re_entered(captured: &RequestContinuation) -> (Option<bool>, bool) {
        captured
            .scope(async { (reads_widgets(), installed_id().is_some()) })
            .await
    }

    #[tokio::test]
    async fn a_job_s_capture_taken_before_it_was_narrowed_reads_under_the_rules_it_is_re_entered_in()
     {
        let capture = || RequestContinuation::capture(Continuation::Commit).expect("a unit runs");
        let (narrowed, whole, system) = with_job_executor(Arc::new(Handle), async {
            let captured = capture();
            (
                with_ability(ability(), re_entered(&captured)).await,
                with_ability(reading(), re_entered(&captured)).await,
                re_entered(&captured).await,
            )
        })
        .await;
        assert_eq!(narrowed, (Some(false), true), "the rules read no widget");
        assert_eq!(whole, (Some(true), true));
        assert_eq!(system, (None, false), "no rules given: system work");

        let captured = with_job_executor(Arc::new(Handle), async { capture() }).await;
        let given = with_ability(ability(), re_entered(&captured)).await;
        assert_eq!(given, (Some(false), true), "rules given outside every unit");
    }

    #[tokio::test]
    async fn a_job_a_task_opens_in_rules_given_after_its_capture_reads_under_them() {
        let read = with_job_executor(Arc::new(Handle), async {
            let task = RequestContinuation::capture(Continuation::Task);
            with_ability(ability(), a_tasks_job_reads_widgets(task)).await
        })
        .await;
        assert_eq!(read, Some(false));
    }

    /// What `captured` reads where it runs, and in a job it opens there.
    async fn read_by(captured: &RequestContinuation) -> [(Option<bool>, Option<ExecutorScope>); 2] {
        let read = || (reads_widgets(), current_executor_scope());
        captured
            .scope(async {
                [
                    read(),
                    with_job_executor(Arc::new(Handle), async { read() }).await,
                ]
            })
            .await
    }

    /// None in a job reads as system work, every row.
    #[tokio::test]
    async fn no_capture_re_entered_inside_rules_given_reads_as_system_work() {
        let system = (None, Some(ExecutorScope::Job));
        for into in [
            Continuation::Body,
            Continuation::Batch,
            Continuation::Task,
            Continuation::Commit,
            Continuation::Connection,
            Continuation::Envelope,
            Continuation::Answer,
        ] {
            let taken = async || RequestContinuation::capture(into).expect("a unit runs");
            let given = || with_ability(reading(), taken());
            let captures = [
                with_job_executor(Arc::new(Handle), taken()).await,
                with_request_executor(Arc::new(Handle), taken()).await,
                with_job_executor(Arc::new(Handle), given()).await,
                with_request_executor(Arc::new(Handle), given()).await,
                with_request_executor(Arc::new(Handle), install_ability(reading(), taken())).await,
                given().await,
            ];
            for (at, captured) in captures.iter().enumerate() {
                let none = || with_ability(ability(), read_by(captured));
                let held = || install_ability(ability(), read_by(captured));
                let withheld =
                    nest_rs_core::with_ambient(Arc::new(ReadsWithheld), read_by(captured));
                let narrowed = [
                    none().await,
                    with_job_executor(Arc::new(Handle), none()).await,
                    with_request_executor(Arc::new(Handle), none()).await,
                    with_ability(
                        ability(),
                        with_job_executor(Arc::new(Handle), read_by(captured)),
                    )
                    .await,
                    with_request_executor(Arc::new(Handle), held()).await,
                    with_request_executor(Arc::new(Handle), install_ability(ability(), withheld))
                        .await,
                ];
                for (place, read) in narrowed.iter().enumerate() {
                    let of = format!("{into:?}, capture {at}, place {place}: {read:?}");
                    assert!(!read.contains(&system), "{of}");
                    assert!(read.iter().all(|read| read.0 != Some(true)), "{of}");
                }
                // The first two hold no rules, an envelope carries none, and an answer none given.
                if at < 2 || matches!(into, Continuation::Envelope | Continuation::Answer) {
                    continue;
                }
                let bare = [
                    with_job_executor(Arc::new(Handle), read_by(captured)).await,
                    with_request_executor(Arc::new(Handle), read_by(captured)).await,
                ];
                for (place, read) in bare.iter().enumerate() {
                    let of = format!("{into:?}, capture {at}, bare place {place}: {read:?}");
                    assert!(!read.contains(&system), "{of}");
                }
            }
        }
    }

    #[tokio::test]
    async fn a_capture_holding_none_gains_no_ability_of_the_request_it_is_re_entered_in() {
        let capture = async || RequestContinuation::capture(Continuation::Commit);
        for captured in [
            with_request_executor(Arc::new(Handle), capture()).await,
            with_job_executor(Arc::new(Handle), capture()).await,
        ] {
            let captured = captured.expect("a unit runs");
            let read = with_request_executor(
                Arc::new(Handle),
                install_ability(reading(), re_entered(&captured)),
            )
            .await;
            assert_eq!(read, (None, false), "it reads and answers as no caller");
        }
    }

    #[tokio::test]
    async fn a_capture_re_entered_inside_rules_given_outside_every_unit_reads_under_both() {
        let captured = a_readers_commit().await;
        let read = with_ability(ability(), captured.scope(async { reads_widgets() })).await;
        assert_eq!(read, Some(false), "the rules given read no widget");
    }

    /// A visitor's ability, which reads no widget.
    fn visitor() -> Arc<Ability> {
        Arc::new(
            AbilityBuilder::new()
                .build_visitor()
                .expect("an empty rule set builds"),
        )
    }

    #[tokio::test]
    async fn a_job_narrowed_to_a_visitor_reads_under_the_visitor() {
        let narrowed = visitor();
        let installed = with_job_executor(
            Arc::new(Handle),
            with_ability(Arc::clone(&narrowed), async { current_ability() }),
        )
        .await;
        assert!(
            installed.is_some_and(|installed| Arc::ptr_eq(&installed, &narrowed)),
            "none in a job reads as system work, every row",
        );
    }

    #[tokio::test]
    async fn a_request_unit_handed_a_visitor_by_the_harness_reads_under_the_visitor() {
        let handed = visitor();
        let installed = with_request_executor(
            Arc::new(Handle),
            install_ability(Arc::clone(&handed), async { current_ability() }),
        )
        .await;
        assert!(installed.is_some_and(|installed| Arc::ptr_eq(&installed, &handed)));
    }

    #[tokio::test]
    async fn a_visitor_a_request_holds_outside_a_named_read_is_withheld() {
        let read = with_request_executor(
            Arc::new(Handle),
            nest_rs_core::with_ambient(Arc::new(AmbientAbility::new(visitor())), async {
                current_ability().is_some()
            }),
        )
        .await;
        assert!(!read, "no unit named what this visitor reads");
    }

    #[tokio::test]
    async fn a_unit_holding_an_ability_runs_under_what_both_allow() {
        let read = with_job_executor(
            Arc::new(Handle),
            with_ability(
                ability(),
                with_ability(reading(), async { reads_widgets() }),
            ),
        )
        .await;
        assert_eq!(read, Some(false), "the held ability reads no widget");
    }

    #[test]
    fn an_install_holds_the_unit_it_runs_once() {
        let heavy = || async {
            let held = [0u8; 32 * 1024];
            tokio::task::yield_now().await;
            std::hint::black_box(&held);
        };
        let alone = std::mem::size_of_val(&heavy());
        let size = std::mem::size_of_val(&with_ability(ability(), heavy()));
        assert!(
            size < alone + 1024,
            "with_ability weighs {size} bytes around a {alone}-byte unit",
        );
    }

    #[tokio::test]
    async fn the_ability_crosses_every_continuation_but_a_jobs_envelope() {
        let ability = ability();
        for into in [
            Continuation::Body,
            Continuation::Batch,
            Continuation::Task,
            Continuation::Commit,
            Continuation::Connection,
            Continuation::Envelope,
            Continuation::Answer,
        ] {
            let carried = install_ability(Arc::clone(&ability), async {
                RequestContinuation::capture(into)
            })
            .await
            .expect("installed");
            let crossed = carried.enter(current_ability);
            match into {
                Continuation::Envelope => assert!(crossed.is_none(), "a job is system work"),
                _ => assert!(
                    crossed.is_some_and(|crossed| Arc::ptr_eq(&crossed, &ability)),
                    "{into:?} carries the caller's own ability",
                ),
            }
        }
    }

    /// The answer a unit naming a visitor's read returned resolves under that
    /// visitor's ability, which judged its rows, and reads nothing: the license a
    /// posture gave its own unit stays there, as below a root its request reached.
    #[tokio::test]
    async fn a_visitors_answer_is_judged_under_its_ability_and_reads_nothing() {
        let visitor = visitor();
        let answer = nest_rs_core::with_request_scope(
            None,
            nest_rs_core::Correlation::minted(None),
            install_ability(Arc::clone(&visitor), async {
                nest_rs_core::__private::AnswerContext::capture()
            }),
        )
        .await;
        let (judging, reading) = answer
            .scope(async { (installed(), current_ability()) })
            .await;
        assert!(judging.is_some_and(|judging| Arc::ptr_eq(&judging, &visitor)));
        assert!(reading.is_none(), "a nested field names no visitor's read");
    }

    /// What a request holding `reading()` carries into its commit.
    async fn a_readers_commit() -> RequestContinuation {
        with_request_executor(
            Arc::new(Handle),
            install_ability(reading(), async {
                RequestContinuation::capture(Continuation::Commit)
            }),
        )
        .await
        .expect("a unit runs")
    }

    #[tokio::test]
    async fn a_capture_re_entered_inside_another_unit_reads_under_what_both_allow() {
        let captured = a_readers_commit().await;
        let read = |held: Arc<Ability>| {
            with_request_executor(
                Arc::new(Handle),
                install_ability(held, captured.scope(async { reads_widgets() })),
            )
        };

        assert_eq!(read(reading()).await, Some(true));
        assert_eq!(
            read(ability()).await,
            Some(false),
            "the running unit reads no widget"
        );
        assert_eq!(
            with_request_executor(Arc::new(Handle), captured.scope(async { reads_widgets() }))
                .await,
            None,
            "a request holding none stays closed",
        );
        assert_eq!(
            with_job_executor(Arc::new(Handle), captured.scope(async { reads_widgets() })).await,
            Some(true),
            "a job reads under the principal its capture carries",
        );
        assert_eq!(
            captured.scope(async { reads_widgets() }).await,
            Some(true),
            "outside every unit, the capture continues its own",
        );
    }

    #[tokio::test]
    async fn a_capture_re_entered_where_it_keeps_to_the_rules_runs_under_the_ability_captured() {
        let naming = {
            let mut ab = AbilityBuilder::new();
            ab.can(Action::Read, widget::Entity)
                .fields([widget::Column::Id]);
            Arc::new(ab.build().expect("a valid rule set"))
        };
        let held = reading();
        let (captured, ability) = with_request_executor(
            Arc::new(Handle),
            install_ability(
                Arc::clone(&held),
                with_ability(naming, async {
                    (
                        RequestContinuation::capture(Continuation::Commit).expect("a unit runs"),
                        current_ability().expect("narrowed"),
                    )
                }),
            ),
        )
        .await;

        for running in [held, reading()] {
            let entered = with_request_executor(
                Arc::new(Handle),
                install_ability(running, captured.scope(async { current_ability() })),
            )
            .await;
            assert!(entered.is_some_and(|entered| entered.id() == ability.id()));
        }
    }

    #[tokio::test]
    async fn a_capture_re_entered_in_a_job_narrowed_to_a_visitor_reads_under_what_both_allow() {
        let captured = a_readers_commit().await;
        let read = with_job_executor(
            Arc::new(Handle),
            with_ability(visitor(), captured.scope(async { reads_widgets() })),
        )
        .await;
        assert_eq!(read, Some(false), "the visitor reads no widget");
    }

    /// Whether a job unit a task opens, carrying `captured`, may read widgets.
    async fn a_tasks_job_reads_widgets(captured: Option<RequestContinuation>) -> Option<bool> {
        captured
            .expect("a unit runs")
            .scope(with_job_executor(Arc::new(Handle), async {
                reads_widgets()
            }))
            .await
    }

    #[tokio::test]
    async fn a_job_a_withholding_units_task_opens_reads_under_what_the_task_carries() {
        let capture = || async { RequestContinuation::capture(Continuation::Task) };

        let withheld = with_request_executor(
            Arc::new(Handle),
            install_ability(
                reading(),
                nest_rs_core::with_ambient(Arc::new(ReadsWithheld), capture()),
            ),
        )
        .await;
        assert_eq!(
            a_tasks_job_reads_widgets(withheld).await,
            Some(true),
            "none in a job reads as system work, wider than the unit it came off",
        );

        let visitor = with_request_executor(
            Arc::new(Handle),
            nest_rs_core::with_ambient(Arc::new(AmbientAbility::new(visitor())), capture()),
        )
        .await;
        assert_eq!(
            a_tasks_job_reads_widgets(visitor).await,
            Some(false),
            "none in a job reads as system work, wider than the visitor it came off",
        );
    }

    #[tokio::test]
    async fn a_capture_re_entered_where_its_reads_are_withheld_reads_nothing() {
        let captured = a_readers_commit().await;
        let read = with_request_executor(
            Arc::new(Handle),
            install_ability(
                reading(),
                nest_rs_core::with_ambient(
                    Arc::new(ReadsWithheld),
                    captured.scope(async { reads_widgets() }),
                ),
            ),
        )
        .await;
        assert_eq!(read, None, "the running route withholds its ability");
    }
}
