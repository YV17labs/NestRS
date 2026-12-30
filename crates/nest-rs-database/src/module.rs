//! [`DatabaseModule`] — the import that opens the pool, proves it at boot, runs every unit of
//! work on it and closes it after the hooks.

use std::sync::Arc;

use nest_rs_config::{ConfigModule, ConfigSetup, Namespaced};
use nest_rs_core::{Budget, Collecting, ContainerBuilder, Module, Registering, Unnamed};
use tokio::time::Instant;

use crate::config::DatabaseConfig;
use crate::entity_proof::prove_entities;
use crate::inventory::imported_entities;
use crate::pool::DatabasePool;
use crate::unit::{UnitOfWork, provide_unit_of_work};
use crate::unit_of_work::DatabaseUnitOfWork;

/// The database: its one pool, opened and proved as the app boots, then compared with
/// the entities of the modules the app imports, and closed once every shutdown hook ran.
///
/// Imported bare it reads `<PREFIX>_DATABASE__*`. It binds the app's unit of work, so each
/// edge's units and each lifecycle hook run on the pool, and attaches the pool's indicator,
/// `database`, which an app importing `HealthModule` runs on the readiness and startup probes.
/// It is the framework's until the ORM that runs on it is handed to apps, so no path an app
/// writes reaches it:
///
/// ```compile_fail,E0432
/// use nest_rs_database::DatabaseModule;
/// ```
pub struct DatabaseModule;

impl DatabaseModule {
    /// Pin `config` as the base the process's `<PREFIX>_DATABASE__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_DATABASE__*` over [`DatabaseConfig`]'s defaults.
    pub fn for_root(config: DatabaseConfig) -> DatabaseSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`DatabaseModule::for_root`] returns.
pub type DatabaseSetup = ConfigSetup<DatabaseModule, DatabaseConfig>;

impl Module for DatabaseModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        let builder = ConfigModule::provide_feature::<Unnamed, DatabaseConfig>(builder)
            .provide_meta(Budget::ambient::<DatabasePool>(
                "the database pool",
                DatabaseConfig::CONNECT_TIMEOUT.var_or_field(DatabaseConfig::NAMESPACE),
                |pool| Some(pool.lease_wait()),
            ))
            .provide_meta(Budget::ambient::<DatabasePool>(
                "the database's statements",
                DatabaseConfig::STATEMENT_TIMEOUT.var_or_field(DatabaseConfig::NAMESPACE),
                |pool| Some(pool.statement_wait()),
            ))
            .provide_factory_after::<DatabasePool, (DatabaseConfig,), _, _>(
                |container| async move {
                    let began = Instant::now();
                    let pool =
                        DatabasePool::new(&*ConfigModule::resolved::<DatabaseConfig>(&container)?)?;
                    pool.prove().await?;
                    let left = pool.lease_wait().saturating_sub(began.elapsed());
                    prove_entities(&pool, &imported_entities(&container)?, left).await?;
                    Ok(pool)
                },
            )
            .provide_close::<DatabasePool, _, _>(|pool| async move {
                pool.close().await;
                Ok(())
            });
        provide_unit_of_work::<(DatabasePool,), _, _>(builder, |container| async move {
            let pool = container
                .get::<DatabasePool>()
                .ok_or_else(|| anyhow::anyhow!("no pool was opened to run units of work on"))?;
            Ok(Arc::new(DatabaseUnitOfWork::new((*pool).clone())) as Arc<dyn UnitOfWork>)
        })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        crate::indicator::register::<Self>(builder)
    }
}
