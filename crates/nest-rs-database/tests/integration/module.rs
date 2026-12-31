//! Covers `src/module.rs`: the import is what opens the pool, binds every unit of work to it
//! and answers the probes; a boot that could not run under the framework's nets is refused, and
//! one another driver binds its units in too.

use std::time::Duration;

use nest_rs_authn::{AUTHENTICATE_TIMEOUT, AuthError, AuthnGuard, Strategy};
use nest_rs_config::var_name;
use nest_rs_core::{
    App, BudgetPastNetError, ContestedDeclarationError, async_trait, injectable, module,
};
use nest_rs_database::__private::{DatabaseConfig, DatabaseModule, DatabasePool};
use nest_rs_database::{BACKEND_REMEDY, UnitOfWork};
use nest_rs_health::{HealthModule, HealthService, IndicatorStatus, ProbeKind};
use nest_rs_http::Request;
use nest_rs_seaorm::SeaOrmDatabaseModule;
use nest_rs_testing::__private::StillClock;

use crate::postgres_peer::{Login, PostgresPeer, Refusal, Reply};
use pooled::{GuardedModule, OtherModule, PoolModule, ProbedModule, SharedPoolModule};

/// Away from this suite's entities: an app is held to those below its modules' folders.
mod pooled {
    use super::*;

    #[module(imports = [DatabaseModule])]
    pub(super) struct PoolModule;

    #[module(providers = [])]
    pub(super) struct OtherModule;

    #[module(
        imports = [DatabaseModule],
        providers = [NamelessStrategy, AuthnGuard<NamelessStrategy>],
    )]
    pub(super) struct GuardedModule;

    #[module(imports = [PoolModule, DatabaseModule])]
    pub(super) struct SharedPoolModule;

    #[module(imports = [HealthModule, SharedPoolModule])]
    pub(super) struct ProbedModule;

    #[expect(dead_code, reason = "linked, and imported by no app")]
    mod archive {
        #[nest_rs_core::module(providers = [])]
        struct ArchiveModule;

        #[nest_rs_orm_macros::entity]
        struct Archived {
            id: i64,
        }
    }
}

/// Runs `check` in a process whose `<PREFIX>_DATABASE__*` are `variables` alone.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn under(variables: &[(&str, &str)], check: impl AsyncFnOnce()) {
    figment::Jail::expect_with(|jail| {
        for (key, value) in variables {
            jail.set_env(var_name("database", key), value);
        }
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime")
            .block_on(check());
        Ok(())
    });
}

/// A runtime of its own serves the peer, since each boot's is opened in a jail.
fn peer() -> (tokio::runtime::Runtime, PostgresPeer) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let peer = runtime.block_on(PostgresPeer::start());
    (runtime, peer)
}

#[test]
fn a_binary_linking_the_pool_opens_none_until_an_app_imports_it() {
    let (_serving, peer) = peer();
    let url = peer.url();
    under(&[("URL", &url)], async || {
        let app = App::builder()
            .module::<OtherModule>()
            .build()
            .await
            .expect("an app with no database");
        assert!(app.container().get::<DatabasePool>().is_none());
        app.close().await;
        assert_eq!(peer.accepted(), 0);

        // A second binding would fail the boot, and a second pool dial.
        let app = App::builder()
            .module::<SharedPoolModule>()
            .build()
            .await
            .expect("the peer answers");
        assert!(app.container().get::<DatabasePool>().is_some());
        assert!(app.container().get_dyn::<dyn UnitOfWork>().is_some());
        assert!(
            app.container().get::<HealthService>().is_none(),
            "it imports no probe of its own"
        );
        assert_eq!(peer.accepted(), 1);
        app.close().await;
        nest_rs_testing::wait_until(Duration::from_secs(10), || {
            peer.heard()[0].tags.contains(&'X')
        })
        .await;
    });
}

#[test]
fn a_boot_naming_no_database_is_refused_naming_the_variable() {
    under(&[], async || {
        let Err(refused) = App::builder().module::<PoolModule>().build().await else {
            panic!("the boot opens no pool");
        };
        let refused = format!("{refused:#}");
        assert!(refused.contains(&var_name("database", "URL")), "{refused}");
    });
}

#[derive(Clone)]
struct Anyone;

impl nest_rs_core::AmbientValue for Anyone {}

impl nest_rs_authn::PrincipalIdentity for Anyone {
    fn actor_id(&self) -> Option<String> {
        None
    }
}

/// A strategy that names no pool: `Repo` reaches it through the unit the guard runs in.
#[injectable]
#[derive(Default)]
struct NamelessStrategy;

#[async_trait]
impl Strategy for NamelessStrategy {
    type Principal = Anyone;

    async fn authenticate(&self, _: &mut Request) -> Result<Anyone, AuthError> {
        Err(AuthError::MissingCredentials)
    }
}

#[tokio::test]
async fn a_wait_of_the_pools_as_long_as_the_guard_around_it_fails_the_boot() {
    let peer = PostgresPeer::start().await;
    let boot = |config: DatabaseConfig| {
        App::builder()
            .provide(config)
            .module::<GuardedModule>()
            .build()
    };
    let config = peer.config();
    for (config, resource, setting) in [
        (
            DatabaseConfig {
                statement_timeout: AUTHENTICATE_TIMEOUT,
                ..config.clone()
            },
            "the database's statements",
            "STATEMENT_TIMEOUT_SECS",
        ),
        (
            DatabaseConfig {
                connect_timeout: AUTHENTICATE_TIMEOUT,
                ..config
            },
            "the database pool",
            "CONNECT_TIMEOUT_SECS",
        ),
    ] {
        let Err(refused) = boot(config).await else {
            panic!("{resource} waiting as long as the guard must not boot");
        };
        let refused = refused
            .downcast::<BudgetPastNetError>()
            .unwrap_or_else(|other| panic!("not a budget refusal: {other:#}"));
        assert_eq!(refused.resource, resource);
        assert!(refused.setting.contains(&var_name("database", setting)));
    }
    let app = boot(peer.config())
        .await
        .unwrap_or_else(|refused| panic!("the defaults sit under every net: {refused:#}"));
    app.close().await;
}

#[tokio::test]
async fn two_bindings_of_a_unit_of_work_fail_the_boot() {
    let ours_first = App::builder()
        .module::<PoolModule>()
        .module::<SeaOrmDatabaseModule>();
    let ours_last = App::builder()
        .module::<SeaOrmDatabaseModule>()
        .module::<PoolModule>();
    for app in [ours_first, ours_last] {
        let Err(refused) = app.build().await else {
            panic!("one binding would run every unit, the other none");
        };
        let contested = refused
            .downcast_ref::<ContestedDeclarationError>()
            .unwrap_or_else(|| panic!("not the contest: {refused:#}"));
        assert_eq!(contested.remedy, BACKEND_REMEDY);
    }
}

/// What the pool's key reads on `kind`, and why where it is down.
async fn read(health: &HealthService, kind: ProbeKind) -> (IndicatorStatus, Option<String>) {
    let mut report = health.probe(kind).await;
    let said = report.details.remove("database").expect("its key");
    assert!(report.details.is_empty(), "one key: {report:#?}");
    assert_eq!(report.status, said.status);
    (said.status, said.error)
}

#[tokio::test]
async fn a_server_that_lets_nobody_in_reads_down_at_once_and_its_line_says_why() {
    let logs = nest_rs_testing::LogCapture::install();
    let peer = PostgresPeer::start().await;
    let app = App::builder()
        .provide(peer.config())
        .module::<ProbedModule>()
        .build()
        .await
        .expect("the peer answers");
    let health = app.container().get::<HealthService>().expect("imported");
    let pool = app.container().get::<DatabasePool>().expect("imported");
    let _lent = pool.lease().await.expect("the boot's connection");
    let opened = peer.accepted();

    // What may clear, which a lease dials again until its timeout.
    let starting = Refusal::fatal("57P03", "the database system is starting up");
    peer.script(|script| script.login = Login::Refused(starting));
    let (status, why) = read(&health, ProbeKind::Readiness).await;

    assert_eq!(status, IndicatorStatus::Down);
    assert_ne!(why.as_deref(), Some("timed out"));
    assert_eq!(peer.accepted() - opened, 1, "one attempt a probe");
    let line = logs.expect_one("nest_rs::health", "health indicator failed");
    assert_eq!(line.field("indicator").as_deref(), Some("database"));
    let error = line.field("error").expect("its cause");
    assert!(error.contains("57P03"), "{error}");
}

#[tokio::test]
async fn the_probes_answer_database_and_liveness_waits_on_nothing() {
    let peer = PostgresPeer::start().await;
    let app = App::builder()
        .provide(DatabaseConfig {
            max_connections: 1,
            ..peer.config()
        })
        .module::<ProbedModule>()
        .build()
        .await
        .expect("the peer answers");
    let health = app.container().get::<HealthService>().expect("imported");
    let clock = StillClock::hold();
    for kind in [ProbeKind::Readiness, ProbeKind::Startup] {
        assert_eq!(read(&health, kind).await, (IndicatorStatus::Up, None));
    }
    assert_eq!(peer.accepted(), 1, "the boot's connection, given back");

    peer.script(|script| {
        script.answers_sync = false;
        script.login = Login::Silent;
        script.replies = vec![("", Reply::Silent)];
    });
    // Until its last answer is a second old, a connection is lent unasked.
    clock.advance(Duration::from_secs(1)).await;
    for kind in [ProbeKind::Readiness, ProbeKind::Startup] {
        let (status, why) = clock.elapse(read(&health, kind)).await;
        assert_eq!(status, IndicatorStatus::Down);
        assert_eq!(why.as_deref(), Some("timed out"));
    }
    let live = health.probe(ProbeKind::Liveness).await;
    assert_eq!(live.status, IndicatorStatus::Up);
    assert!(live.details.is_empty(), "no reason to restart the process");

    peer.script(|script| {
        script.answers_sync = true;
        script.login = Login::Taken;
        script.replies.clear();
    });
    let back = read(&health, ProbeKind::Readiness).await;
    assert_eq!(back, (IndicatorStatus::Up, None));
    app.close().await;
}

/// The pool's only place, held by a dial that hangs: a probe's goes with the probe, a caller's one
/// second after it.
#[tokio::test]
async fn a_probe_reads_up_as_soon_as_a_server_that_hung_is_back() {
    let peer = PostgresPeer::start().await;
    let app = App::builder()
        .provide(DatabaseConfig {
            max_connections: 1,
            ..peer.config()
        })
        .module::<ProbedModule>()
        .build()
        .await
        .expect("the peer answers");
    let health = app.container().get::<HealthService>().expect("imported");
    let clock = StillClock::hold();
    peer.script(|script| {
        script.answers_sync = false;
        script.login = Login::Silent;
    });
    clock.advance(Duration::from_secs(1)).await;
    // The first is cut as it asks the boot's connection, the second as it dials.
    let asked = || peer.heard()[0].tags.contains(&'S');
    let asking = clock.elapse_once(asked, read(&health, ProbeKind::Readiness));
    assert_eq!(asking.await.0, IndicatorStatus::Down);
    let dialled = || peer.heard().len() == 2;
    let dialling = clock.elapse_once(dialled, read(&health, ProbeKind::Readiness));
    assert_eq!(dialling.await.0, IndicatorStatus::Down);

    peer.script(|script| script.login = Login::Taken);
    let back = read(&health, ProbeKind::Readiness).await;
    assert_eq!(back, (IndicatorStatus::Up, None));

    let pool = app.container().get::<DatabasePool>().expect("imported");
    peer.script(|script| script.login = Login::Silent);
    clock.advance(Duration::from_secs(1)).await;
    let asked = || peer.heard()[2].tags.contains(&'S');
    let cut = tokio::time::timeout(Duration::from_millis(40), pool.lease());
    assert!(clock.elapse_once(asked, cut).await.is_err());
    // What it asked is silent for a second, and its dial then hangs for the 40 milliseconds left.
    clock.pass(Duration::from_millis(970)).await;
    clock.until(|| peer.heard().len() == 4).await;
    peer.script(|script| script.login = Login::Taken);
    clock.advance(Duration::from_millis(50)).await;
    let back = read(&health, ProbeKind::Readiness).await;
    assert_eq!(back, (IndicatorStatus::Up, None));
    app.close().await;
}
