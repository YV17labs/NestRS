//! Covers `src/config.rs` — what a deployment sets, and what it is told of a
//! key that is none.

use std::sync::Arc;

use nest_rs_core::{App, injectable, module};
use nest_rs_encryption::EncryptionConfig;

use crate::module::jailed;
use crate::{in_base64, key, ring};

#[injectable]
struct ReadsTheRing {
    #[inject]
    ring: Arc<EncryptionConfig>,
}

#[module(providers = [ReadsTheRing])]
struct RingModule;

async fn read() -> anyhow::Result<EncryptionConfig> {
    let app = App::builder().module::<RingModule>().build().await?;
    let read = app.container().get::<ReadsTheRing>().expect("listed");
    Ok(EncryptionConfig::clone(&read.ring))
}

#[test]
fn the_keys_read_from_their_variables() {
    let previous = format!("{}, {}", in_base64(2), in_base64(3));
    let config = jailed(&[("KEY", in_base64(1)), ("PREVIOUS_KEYS", previous)], read)
        .expect("the ring reads");
    assert_eq!(config.key.expect("a key").id(), key(1).id());
    let ids: Vec<_> = config.previous_keys.iter().map(|key| key.id()).collect();
    assert_eq!(ids, [key(2).id(), key(3).id()]);
}

#[test]
fn a_key_that_is_none_refuses_the_boot_by_its_variable_and_its_place_never_its_value() {
    for (variable, value, place) in [
        ("KEY", "marked".to_owned(), "is not 32 bytes in base64"),
        (
            "PREVIOUS_KEYS",
            format!("{},marked", in_base64(1)),
            "entry 2 of the list is not 32 bytes in base64",
        ),
    ] {
        let refused = jailed(&[(variable, value)], read).expect_err("no key");
        let said = nest_rs_testing::printed(refused.as_ref());
        let variable = nest_rs_config::var_name("encryption", variable);
        assert!(said.contains(&variable) && said.contains(place), "{said}");
        assert!(!said.contains("marked"), "{said}");
    }
}

#[test]
fn debug_prints_the_ids_alone() {
    assert_eq!(
        format!("{:?}", ring(Some(1), &[2])),
        format!(
            "EncryptionConfig {{ key: Some(EncryptionKey({:?})), previous_keys: \
             [EncryptionKey({:?})] }}",
            key(1).id(),
            key(2).id()
        )
    );
}
