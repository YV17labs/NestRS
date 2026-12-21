//! `StorageModule` (`src/module.rs`) booted over `memory:///`: the store opens
//! with no network, and the client reads its URL back; a client a test
//! overrides, whose store the boot never opens; a seeded config, which stands
//! in for the S3 store the process exports; and a pinned one, which keeps off
//! the S3 store `.env.test` names and takes no pair from it.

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

/// The suites' S3 store, its endpoint and its key pair: exported on the
/// process by the seeded test, written to `.env.test` by the pinned ones.
const SUITES_STORE: [(Field, &str); 4] = [
    (StorageConfig::URL, "s3://suites"),
    (StorageConfig::ENDPOINT, "https://rustfs.invalid:9000"),
    (StorageConfig::ACCESS_KEY, "suites"),
    (StorageConfig::SECRET_KEY, "suites-secret"),
];

/// [`SUITES_STORE`] as the lines of a `.env` file.
fn suites_dotenv() -> String {
    SUITES_STORE
        .iter()
        .map(|(field, value)| {
            let name = nest_rs_config::var_name(StorageConfig::NAMESPACE, field.key());
            format!("{name}={value}\n")
        })
        .collect()
}

/// The bare import, which reads the environment.
#[nest_rs_core::module(imports = [StorageModule], providers = [ReportsService])]
struct ImportedModule;

/// A test in a process exporting an S3 store keeps off it by seeding the
/// config: the deployment overlays a pinned base, and never a seed.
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

/// A test beside a `.env.test` naming an S3 store keeps off it by pinning the
/// store too: a pin cuts its namespace off the `.env` files, and the boot says
/// each key it shadows.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_pinned_store_keeps_off_the_s3_store_dotenv_test_names() {
    let logs = nest_rs_testing::LogCapture::install_global();
    let url = nest_rs_config::var_name(StorageConfig::NAMESPACE, StorageConfig::URL.key());
    figment::Jail::expect_with(|jail| {
        jail.set_env(nest_rs_config::Environment::var_name(), "test");
        jail.create_file(".env.test", &suites_dotenv())?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
            .block_on(async {
                let (_app, storage) = booted().await;
                assert_eq!(storage.url(), "memory:///uploads");
            });
        Ok(())
    });

    let shadowed = logs.find(
        nest_rs_config::TARGET,
        nest_rs_config::unclaimed::SHADOWED_CONFIG_VARIABLE,
    );
    assert!(
        shadowed
            .iter()
            .any(|event| event.field("variable").as_deref() == Some(url.as_str())),
        "{:#?}",
        logs.events()
    );
}

/// A root pinning the store by its URL alone, every other field `Default`'s.
#[nest_rs_core::module(
    imports = [StorageModule::for_root(StorageConfig {
        url: "s3://acme-media".into(),
        ..StorageConfig::default()
    })],
    providers = [ReportsService],
)]
struct PinnedByUrlModule;

/// A store pinned by its URL alone takes no pair from a `.env` file: the pin
/// cuts the namespace off the cascade and `Default` holds no credential, so
/// the boot refuses the unset pair by its first key.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_store_pinned_by_its_url_takes_no_pair_from_dotenv_test() {
    let access_key =
        nest_rs_config::var_name(StorageConfig::NAMESPACE, StorageConfig::ACCESS_KEY.key());
    figment::Jail::expect_with(|jail| {
        jail.set_env(nest_rs_config::Environment::var_name(), "test");
        jail.create_file(".env.test", &suites_dotenv())?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime")
            .block_on(async {
                let Err(refused) = HeadlessApp::builder()
                    .module::<PinnedByUrlModule>()
                    .build_headless()
                    .await
                else {
                    panic!("a pair a `.env` file sets signs nothing under a pin");
                };
                let chain = format!("{refused:#}");
                assert!(
                    chain.contains(&format!("invalid value for {access_key}: must be set")),
                    "{chain}"
                );
            });
        Ok(())
    });
}
