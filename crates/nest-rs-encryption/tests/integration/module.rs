//! Covers `src/module.rs` — the bare import, the pin, and the boots refused.

use std::future::Future;
use std::sync::Arc;

use nest_rs_core::{App, Module, Secret, injectable, module};
use nest_rs_encryption::{Encrypter, EncryptionError, EncryptionModule};

use crate::{IBAN, in_base64, key, ring};

/// Runs `boot` in a process holding `vars` of the ring's namespace, read off the
/// process environment, which `figment::Jail` scopes to its closure.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
pub(crate) fn jailed<F, T>(vars: &[(&str, String)], boot: impl FnOnce() -> F) -> T
where
    F: Future<Output = T>,
{
    let mut out = None;
    figment::Jail::expect_with(|jail| {
        for (key, value) in vars {
            jail.set_env(nest_rs_config::var_name("encryption", key), value);
        }
        out = Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(boot()),
        );
        Ok(())
    });
    out.expect("the jailed boot ran")
}

/// What an app writes: the purpose, the row, the value.
#[injectable]
struct AccountsService {
    #[inject]
    encrypter: Arc<Encrypter>,
}

impl AccountsService {
    fn file(
        &self,
        account: u32,
        iban: &Secret<String>,
    ) -> Result<(String, String), EncryptionError> {
        Ok((
            self.encrypter.encrypt(IBAN, &[&account], iban)?,
            self.encrypter.keyed_hash(IBAN, &[], iban.expose_secret())?,
        ))
    }

    fn read(&self, account: u32, stored: &str) -> Result<Secret<String>, EncryptionError> {
        self.encrypter.decrypt(IBAN, &[&account], stored)
    }
}

#[module(imports = [EncryptionModule], providers = [AccountsService])]
struct BareModule;

#[module(imports = [EncryptionModule::for_root(ring(Some(1), &[]))], providers = [AccountsService])]
struct PinnedModule;

/// The id of the key a booted `M` encrypts under.
async fn boots<M: Module + 'static>() -> anyhow::Result<String> {
    let app = App::builder().module::<M>().build().await?;
    let svc = app.container().get::<AccountsService>().expect("listed");
    let iban = Secret::from("FR7630006000011234567890189");
    let (stored, hash) = svc.file(1, &iban)?;
    assert_eq!(svc.read(1, &stored)?, iban);
    assert!(svc.read(2, &stored).is_err(), "copied onto another account");
    assert_eq!(hash, svc.file(2, &iban)?.1, "found by its value");
    Ok(stored.split('.').nth(1).expect("named").to_owned())
}

#[test]
fn the_bare_import_reads_the_key_from_a_file() {
    let file = tempfile::NamedTempFile::new().expect("a file");
    std::fs::write(file.path(), format!("{}\n", in_base64(2))).expect("written");
    let path = file.path().display().to_string();
    let id = jailed(&[("KEY_FILE", path)], boots::<BareModule>).expect("boots");
    assert_eq!(id, key(2).id());
}

#[test]
fn for_root_pins_the_keys_under_the_process_variables() {
    let id = jailed(&[], boots::<PinnedModule>).expect("boots");
    assert_eq!(id, key(1).id());
    let id = jailed(&[("KEY", in_base64(2))], boots::<PinnedModule>).expect("boots");
    assert_eq!(id, key(2).id());
}

#[test]
fn no_key_to_encrypt_under_refuses_the_boot_naming_the_variable() {
    for vars in [vec![], vec![("PREVIOUS_KEYS", in_base64(1))]] {
        // The boot alone: encrypting would answer the same sentence.
        let boot = || App::builder().module::<BareModule>().build();
        let Err(refused) = jailed(&vars, boot) else {
            panic!("nothing encrypts");
        };
        let said = format!("{refused:#}");
        assert!(
            said.contains("no encryption key is set: set NESTRS_ENCRYPTION__KEY "),
            "{said}"
        );
    }
}

#[module(providers = [AccountsService])]
struct WithoutTheImport;

#[tokio::test]
async fn an_encrypter_no_import_provides_is_refused_naming_its_module() {
    let Err(refused) = App::builder().module::<WithoutTheImport>().build().await else {
        panic!("no module provides the Encrypter");
    };
    let said = format!("{refused:#}");
    assert!(
        said.contains("nest_rs::encryption::EncryptionModule"),
        "{said}"
    );
}
