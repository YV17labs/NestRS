//! `StorageModule` (`src/module.rs`) booted over `memory:///`: the store opens
//! with no network, and the client reads its URL back; a client a test
//! overrides, whose store the boot never opens; and a seeded config, which
//! stands in for the S3 store the environment names.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_config::{Field, Namespaced as _};
use nest_rs_core::injectable;
use nest_rs_storage::{Storage, StorageConfig, StorageModule};
use nest_rs_testing::HeadlessApp;

use crate::booted;

#[tokio::test]
async fn memory_boots_with_no_network_and_shows_its_url() {
    let (_app, storage) = booted().await;
    assert_eq!(storage.url(), "memory:///uploads");
}

/// A feature service injecting the client a test overrides.
#[injectable]
struct ReportsService {
    #[inject]
    storage: Arc<Storage>,
}

#[nest_rs_core::module(
    imports = [StorageModule::for_root(StorageConfig {
        url: "s3://unreached".into(),
        endpoint: Some("http://127.0.0.1:9".into()),
        allow_http: nest_rs_config::Surface::Open,
        access_key: "AKIAUNREACHED".into(),
        secret_key: "unreached-secret".into(),
        operation_timeout: Duration::from_secs(1),
        ..StorageConfig::default()
    })],
    providers = [ReportsService],
)]
struct ReportsModule;

#[tokio::test]
async fn an_overridden_client_boots_without_opening_the_store_it_replaces() {
    let builder = HeadlessApp::builder();
    let double = Storage::connect(&StorageConfig {
        url: "memory:///double".into(),
        ..StorageConfig::default()
    })
    .await
    .expect("memory opens with no network");
    let app = builder
        .override_value(double)
        .module::<ReportsModule>()
        .build_headless()
        .await
        .expect("an overridden client's store is never opened");
    let service = app
        .container()
        .get::<ReportsService>()
        .expect("the service is provided");
    assert_eq!(service.storage.url(), "memory:///double");
}

/// What `.env.test` names in a workspace `nestrs new` made: the suites' S3
/// store, its endpoint and its key pair.
const SUITES_STORE: [(Field, &str); 4] = [
    (StorageConfig::URL, "s3://suites"),
    (StorageConfig::ENDPOINT, "https://rustfs.invalid:9000"),
    (StorageConfig::ACCESS_KEY, "suites"),
    (StorageConfig::SECRET_KEY, "suites-secret"),
];

/// The bare import, which reads the environment.
#[nest_rs_core::module(imports = [StorageModule], providers = [ReportsService])]
struct ImportedModule;

/// A test beside a `.env.test` naming an S3 store keeps off it by seeding the
/// config: the env overlays a pinned base, and never a seed.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_seeded_store_stands_in_for_the_s3_store_the_environment_names() {
    figment::Jail::expect_with(|jail| {
        for (field, value) in SUITES_STORE {
            jail.set_env(
                nest_rs_config::var_name(StorageConfig::NAMESPACE, field.key()),
                value,
            );
        }
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
            .block_on(async {
                let app = HeadlessApp::builder()
                    .module::<ImportedModule>()
                    .provide(StorageConfig {
                        url: "memory:///uploads".into(),
                        ..StorageConfig::default()
                    })
                    .build_headless()
                    .await
                    .expect("memory boots with no server");
                let service = app
                    .container()
                    .get::<ReportsService>()
                    .expect("the service is provided");
                assert_eq!(service.storage.url(), "memory:///uploads");
            });
        Ok(())
    });
}
