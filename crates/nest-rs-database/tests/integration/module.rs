//! Covers `src/module.rs`: the import is what opens the pool, and binds nothing
//! else; a boot that could not run under the framework's nets is refused.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_authn::{AUTHENTICATE_TIMEOUT, AuthError, AuthnGuard, Strategy};
use nest_rs_config::var_name;
use nest_rs_core::{App, BudgetPastNetError, async_trait, injectable, module};
use nest_rs_database::__private::{DatabaseConfig, DatabaseModule, DatabasePool};
use nest_rs_database::UnitOfWork;
use nest_rs_http::Request;

use crate::postgres_peer::PostgresPeer;
use pooled::{GuardedPoolModule, OtherModule, PoolModule};

/// Away from this suite's entities: an app is held to those below its modules' folders.
mod pooled {
    use super::*;

    #[module(imports = [DatabaseModule])]
    pub(super) struct PoolModule;

    #[module(providers = [])]
    pub(super) struct OtherModule;

    #[module(
        imports = [DatabaseModule],
        providers = [PoolStrategy, AuthnGuard<PoolStrategy>],
    )]
    pub(super) struct GuardedPoolModule;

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

        let app = App::builder()
            .module::<PoolModule>()
            .build()
            .await
            .expect("the peer answers");
        assert!(app.container().get::<DatabasePool>().is_some());
        assert!(
            app.container().get_dyn::<dyn UnitOfWork>().is_none(),
            "it binds no unit of work"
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

/// A strategy that injects the pool, as one looking an identity up does.
#[injectable]
struct PoolStrategy {
    #[inject]
    #[expect(
        dead_code,
        reason = "injected only so the strategy's code reaches the pool"
    )]
    pool: Arc<DatabasePool>,
}

#[derive(Clone)]
struct Anyone;

impl nest_rs_core::AmbientValue for Anyone {}

impl nest_rs_authn::PrincipalIdentity for Anyone {
    fn actor_id(&self) -> Option<String> {
        None
    }
}

#[async_trait]
impl Strategy for PoolStrategy {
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
            .module::<GuardedPoolModule>()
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
