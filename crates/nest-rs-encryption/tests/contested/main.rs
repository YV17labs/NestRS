//! One purpose declared at two places, linked into one binary: the boot refuses,
//! naming both. Its own binary, since every app booted beside the pair would be
//! refused too.
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a suite fails by panicking; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

use nest_rs_core::{App, module};
use nest_rs_encryption::{EncryptionConfig, EncryptionKey, EncryptionModule, Purpose, purpose};

const IBAN: Purpose = purpose!("accounts:iban");
const AGAIN: Purpose = purpose!("accounts:iban");

#[module(imports = [EncryptionModule::for_root(EncryptionConfig {
    key: Some(EncryptionKey::new([7; 32])),
    ..EncryptionConfig::default()
})])]
struct EncryptsModule;

#[tokio::test]
async fn a_purpose_declared_at_two_places_refuses_the_boot_naming_both() {
    assert_eq!(IBAN, AGAIN);
    let Err(refused) = App::builder().module::<EncryptsModule>().build().await else {
        panic!("each would read what the other encrypted");
    };
    let said = format!("{refused:#}");
    for named in [
        "the purpose `accounts:iban` is declared at ",
        "tests/contested/main.rs:13",
        "tests/contested/main.rs:14",
    ] {
        assert!(said.contains(named), "{said}");
    }
}
