//! `StorageConfig` (`src/config.rs`) from outside the crate.

use nest_rs_config::{Config as _, Environment, Field, Namespaced as _, var_name};
use nest_rs_storage::{StorageConfig, StorageCredentials};

/// The overlay is written by hand, so a product reads each field's binding as it
/// reads one `#[config]` derived.
#[test]
fn a_product_reads_every_field_through_its_binding() {
    for (field, key, path) in [
        (StorageConfig::URL, "URL", "StorageConfig::url"),
        (
            StorageConfig::ENDPOINT,
            "ENDPOINT",
            "StorageConfig::endpoint",
        ),
        (StorageConfig::REGION, "REGION", "StorageConfig::region"),
        (
            StorageConfig::FORCE_PATH_STYLE,
            "FORCE_PATH_STYLE",
            "StorageConfig::force_path_style",
        ),
        (
            StorageConfig::CREDENTIALS,
            "CREDENTIALS",
            "StorageConfig::credentials",
        ),
        (
            StorageConfig::ACCESS_KEY,
            "ACCESS_KEY",
            "StorageConfig::access_key",
        ),
        (
            StorageConfig::SECRET_KEY,
            "SECRET_KEY",
            "StorageConfig::secret_key",
        ),
        (
            StorageConfig::SESSION_TOKEN,
            "SESSION_TOKEN",
            "StorageConfig::session_token",
        ),
        (
            StorageConfig::ALLOW_HTTP,
            "ALLOW_HTTP",
            "StorageConfig::allow_http",
        ),
        (StorageConfig::TLS, "TLS", "StorageConfig::tls"),
    ] {
        assert_eq!((field.key(), field.path()), (key, path));
    }
    assert_eq!(
        StorageConfig::OPERATION_TIMEOUT.key(),
        "OPERATION_TIMEOUT_SECS"
    );
    assert_eq!(StorageConfig::READ_TIMEOUT.key(), "READ_TIMEOUT_SECS");
}

/// A store pinned by its URL and its pair takes nothing else from a `.env`
/// file: the endpoint, the region, the addressing and what signs stay the
/// pin's, and a region the process exports is read over it.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_pinned_store_reads_its_other_settings_from_the_process_never_a_dotenv_file() {
    let var = |field: Field| var_name(StorageConfig::NAMESPACE, field.key());
    let pinned = || StorageConfig {
        url: "s3://acme-media".into(),
        access_key: "AKIAPINNED".into(),
        secret_key: "pinned-secret".into(),
        ..StorageConfig::default()
    };
    figment::Jail::expect_with(|jail| {
        jail.set_env(Environment::var_name(), "test");
        jail.create_file(
            ".env.test",
            &format!(
                "{}=s3://suites\n{}=https://rustfs.invalid:9000\n{}=eu-west-1\n{}=false\n{}=chain\n",
                var(StorageConfig::URL),
                var(StorageConfig::ENDPOINT),
                var(StorageConfig::REGION),
                var(StorageConfig::FORCE_PATH_STYLE),
                var(StorageConfig::CREDENTIALS),
            ),
        )?;

        let bare = StorageConfig::load().expect("a bare read takes the file whole");
        assert_eq!(
            (
                bare.region.as_str(),
                bare.force_path_style,
                bare.credentials
            ),
            ("eu-west-1", false, StorageCredentials::Chain),
            "the file is read where nothing is pinned"
        );

        let read = StorageConfig::resolve(Some(pinned())).expect("the pin's pair signs");
        assert_eq!(read.endpoint, None);
        assert_eq!(
            (
                read.region.as_str(),
                read.force_path_style,
                read.credentials
            ),
            ("us-east-1", true, StorageCredentials::Static)
        );

        jail.set_env(var(StorageConfig::REGION), "eu-central-1");
        let read = StorageConfig::resolve(Some(pinned())).expect("the pin's pair signs");
        assert_eq!(read.region, "eu-central-1");
        Ok(())
    });
}
