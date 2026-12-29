//! The caller's [`Ability`] as a value of the ambient context: the ability
//! guard attaches it for the unit, `nest-rs-seaorm`'s `Repo` reads it back.

use std::any::TypeId;
use std::future::Future;
use std::sync::{Arc, Mutex};

use nest_rs_core::__private::ReadsWithheld;
use nest_rs_core::{AmbientValue, Continuation, UnitContext};
use nest_rs_database::__private::installed_scope;
use nest_rs_database::{ExecutorScope, current_executor_scope};

use crate::Ability;
use crate::narrowing::Narrowing;

/// The ability a unit runs under as the ambient context holds it — a type only
/// this crate builds, so no `with_ambient` or `cx.attach` elsewhere puts a
/// wider one there.
pub struct AmbientAbility {
    /// `None` where [`with_ability`] had nothing to narrow.
    pub(crate) held: Option<Arc<Ability>>,
    /// The rules [`with_ability`] was given there: what a job opened inside reads under, where
    /// none reads as system work.
    given: Option<Arc<Ability>>,
    /// The policies whose rules it holds; none where none said so, as in a test.
    pub(crate) policies: Vec<TypeId>,
    /// What it is narrowed to under each further policy, kept so that every unit
    /// one policy narrows holds one ability, its loaders' keys read together.
    #[cfg_attr(
        not(any(feature = "http", feature = "graphql", feature = "ws", feature = "mcp")),
        expect(
            dead_code,
            reason = "only an ability guard narrows, and it takes an edge"
        )
    )]
    pub(crate) narrowings: Mutex<Vec<Narrowing>>,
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

    /// `ability`, holding the rules of `policies`.
    pub fn under(ability: Arc<Ability>, policies: Vec<TypeId>) -> Self {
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

    /// The ability the running unit is judged by: the one held, else in a job the rules given.
    fn judging(&self) -> Option<&Arc<Ability>> {
        let given = || {
            self.given
                .as_ref()
                .filter(|_| current_executor_scope() == Some(ExecutorScope::Job))
        };
        self.held.as_ref().or_else(given)
    }

    /// The ability held, or `None` where nothing was narrowed.
    pub fn ability(&self) -> Option<Arc<Ability>> {
        self.held.clone()
    }
}

/// The caller's rules travel wherever the unit continues, and never into a
/// job's envelope: a job is system work.
impl AmbientValue for AmbientAbility {
    /// Into the answer the unit returned too: the rows it built were judged under
    /// it, so they answer where that answer resolves.
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (into != Continuation::Envelope).then_some(self)
    }

    /// Re-entered inside another unit, a capture's ability is narrowed to the
    /// one that unit reads under, and holds that unit's policies with its own, since
    /// naming none reads as holding every one; kept where that unit is a job or no
    /// unit at all — the capture continuing its own, within the rules
    /// [`with_ability`] was given around it. In a request reading under none, whose
    /// reads stay closed, it is left as rules given: a job opened there reads under
    /// them and what that request holds.
    fn reenter(self: Arc<Self>) -> Option<Arc<Self>> {
        let Some(captured) = self.ability() else {
            let running = nest_rs_core::ambient::<AmbientAbility>();
            let around = running.and_then(|running| running.ability()).or_else(given);
            return Some(match (&self.given, around) {
                (Some(given), Some(around)) if !Arc::ptr_eq(given, &around) => {
                    Self::giving(given.narrowed_to(&around))
                }
                _ => self,
            });
        };
        let held = current_ability();
        if held.is_none() && installed_scope(ExecutorScope::Job) != ExecutorScope::Job {
            return Some(Self::giving(match installed().or_else(given) {
                Some(around) => captured.narrowed_to(&around),
                None => captured,
            }));
        }
        let Some(held) = held.or_else(given) else {
            return Some(self);
        };
        let mut policies = policies_held();
        policies.retain(|policy| !self.policies.contains(policy));
        if Arc::ptr_eq(&held, &captured) && policies.is_empty() {
            return Some(self);
        }
        policies.extend(&self.policies);
        Some(Arc::new(Self::under(captured.narrowed_to(&held), policies)))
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

/// The ability installed for the running unit, withheld from its reads or not.
pub(crate) fn installed() -> Option<Arc<Ability>> {
    nest_rs_core::ambient::<AmbientAbility>().and_then(|held| held.judging().cloned())
}

/// The rules [`with_ability`] was given where the running unit holds none.
fn given() -> Option<Arc<Ability>> {
    nest_rs_core::ambient::<AmbientAbility>().and_then(|running| running.given.clone())
}

/// The [`Ability::id`] of the ability [`installed`] answers, read without a clone:
/// a wire row checks it at every column it writes.
pub(crate) fn installed_id() -> Option<u64> {
    nest_rs_core::ambient::<AmbientAbility>()?
        .judging()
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
/// names no subject, and for a visitor anywhere but a unit naming the entity it
/// reads: there the ability the guard attached is withheld, so a read no posture
/// named fails closed. A job withholds nothing: `None` there reads as system
/// work, wider than what it holds.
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
/// authorized, outside every unit — a read that failed closed still does, and a job
/// opened inside `fut` reads under `ability`.
///
/// The same rules given again, built anew or not, never widen what the unit reads, and stop
/// adding at the second. Each call runs `fut` under an ability of its own, so a GraphQL list's
/// fields an interceptor narrows load one by one, even by the same rules. A loader asked
/// inside `fut` reads under it.
///
/// A task that starts its next step inside `fut`, by rules that differ at each, adds a rule set
/// a step: start it outside.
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
fn policies_held() -> Vec<TypeId> {
    nest_rs_core::ambient::<AmbientAbility>()
        .map(|held| held.policies.clone())
        .unwrap_or_default()
}

/// What [`with_ability`] installs where it runs: the intersection with the
/// ability held, `ability` in a job holding none, and elsewhere no ability, `ability`
/// kept for a job opened inside.
fn narrowed(ability: Arc<Ability>) -> Arc<AmbientAbility> {
    let running = nest_rs_core::ambient::<AmbientAbility>();
    if let Some((running, held)) =
        running.and_then(|running| running.ability().map(|held| (running, held)))
    {
        return Arc::new(AmbientAbility::under(
            held.narrowed_to(&ability),
            running.policies.clone(),
        ));
    }
    let ability = match given() {
        Some(around) => ability.narrowed_to(&around),
        None => ability,
    };
    match current_executor_scope() {
        Some(ExecutorScope::Job) => Arc::new(AmbientAbility::new(ability)),
        _ => AmbientAbility::giving(ability),
    }
}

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
    use std::any::{Any, TypeId};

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
        fn as_any(&self) -> &dyn Any {
            self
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
    async fn a_capture_re_entered_under_another_ability_runs_under_one_of_its_own() {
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

        for (running, own) in [
            (held, false),
            (reading(), false),
            (Arc::clone(&ability), true),
        ] {
            let entered = with_request_executor(
                Arc::new(Handle),
                install_ability(running, captured.scope(async { current_ability() })),
            )
            .await
            .expect("both read widgets");
            assert_eq!(entered.id() == ability.id(), own);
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
    async fn a_capture_re_entered_where_rules_are_given_reads_under_both() {
        let reader = a_readers_commit().await;
        let given = with_request_executor(
            Arc::new(Handle),
            with_ability(reading(), async {
                RequestContinuation::capture(Continuation::Task)
            }),
        )
        .await
        .expect("a unit runs");
        let job = || with_job_executor(Arc::new(Handle), async { reads_widgets() });

        assert_eq!(given.scope(job()).await, Some(true), "the rules given");
        for captured in [&reader, &given] {
            assert_eq!(
                with_ability(ability(), captured.scope(job())).await,
                Some(false),
                "the rules given around it read no widget",
            );
        }
        assert_eq!(
            with_request_executor(Arc::new(Handle), given.scope(async { reads_widgets() })).await,
            None,
            "a request's reads stay closed",
        );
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
    async fn a_capture_re_entered_inside_rules_given_outside_every_unit_reads_under_both() {
        let captured = a_readers_commit().await;
        let read = with_ability(ability(), captured.scope(async { reads_widgets() })).await;
        assert_eq!(read, Some(false), "the rules given read no widget");
    }

    /// Whether what `captured` runs may read widgets, and whether an ability judges it.
    async fn re_entered(captured: &RequestContinuation) -> (Option<bool>, bool) {
        captured
            .scope(async { (reads_widgets(), installed_id().is_some()) })
            .await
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
        ] {
            let taken = async || RequestContinuation::capture(into).expect("a unit runs");
            let given = || with_ability(reading(), taken());
            let captures = [
                with_job_executor(Arc::new(Handle), taken()).await,
                with_request_executor(Arc::new(Handle), taken()).await,
                with_job_executor(Arc::new(Handle), given()).await,
                with_request_executor(Arc::new(Handle), given()).await,
                with_request_executor(Arc::new(Handle), install_ability(reading(), taken())).await,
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
                // The first two hold no rules, and an envelope carries none.
                if at < 2 || into == Continuation::Envelope {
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
        let capture = async || RequestContinuation::capture(Continuation::Task);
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
