//! Covers `src/encrypter.rs`.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nest_rs_core::Secret;
use nest_rs_encryption::{Encrypter, EncryptionError};
use serde::{Deserialize, Serialize};

use crate::{CARD, IBAN, encrypter, key, ring};

const VALUE: &str = "FR7630006000011234567890189";

/// Written by Node's `crypto` under the key `[7; 32]`.
const FROM_NODE: &str = "v1.4bb06f8e4e3a7715.AgICAgICAgICAgICAQEBAQEBAQEBAQEBVKbDah489u_DwEE-2zOewyRWM2maR7-w1ftiqUSujkRIaw57hlu-1OBmxKVz";

#[test]
fn another_implementations_value_decrypts_and_its_hash_matches() {
    let encrypter = encrypter(7, &[]);
    let read: Secret<String> = encrypter
        .decrypt(IBAN, &[&"account-1"], FROM_NODE)
        .expect("Node's value decrypts");
    assert_eq!(read.expose_secret(), VALUE);
    assert_eq!(
        encrypter.keyed_hash(IBAN, &[], VALUE).expect("hashed"),
        "d6b4b7c894505e919876788cc319e2d8e3ef57c78548c739f195b13adb6a2a71"
    );
}

#[test]
fn a_value_decrypts_under_its_own_purpose_context_and_key_alone() {
    let encrypter = encrypter(1, &[2]);
    let stored = encrypter.encrypt(IBAN, &[&"a", &"bc"], VALUE).unwrap();
    let read: String = encrypter.decrypt(IBAN, &[&"a", &"bc"], &stored).unwrap();
    assert_eq!(read, VALUE);

    let refused = |purpose, context: &[&dyn std::fmt::Display], stored: &str| {
        let refused = encrypter
            .decrypt::<String>(purpose, context, stored)
            .expect_err("not what was encrypted");
        assert!(matches!(refused, EncryptionError::Decrypt), "{refused:?}");
    };
    refused(CARD, &[&"a", &"bc"], &stored);
    for context in [
        &[&"ab" as &dyn std::fmt::Display, &"c"][..],
        &[&"a"],
        &[],
        &[&"a", &"bc", &""],
    ] {
        refused(IBAN, context, &stored);
    }
    // The same ring's other key, named in place of the one that encrypted it.
    refused(
        IBAN,
        &[&"a", &"bc"],
        &stored.replace(key(1).id(), key(2).id()),
    );

    let (named, sealed) = stored.rsplit_once('.').unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(sealed).unwrap();
    for at in 0..bytes.len() {
        let mut altered = bytes.clone();
        altered[at] ^= 1;
        refused(
            IBAN,
            &[&"a", &"bc"],
            &format!("{named}.{}", URL_SAFE_NO_PAD.encode(altered)),
        );
    }
    for short in [0, 11, 12, 23, 24, 39] {
        let cut = URL_SAFE_NO_PAD.encode(&bytes[..short]);
        refused(IBAN, &[&"a", &"bc"], &format!("{named}.{cut}"));
    }
}

#[test]
fn two_encryptions_of_one_value_share_neither_their_random_bytes_nor_their_nonce() {
    let encrypter = encrypter(1, &[]);
    let [one, two] = [(); 2].map(|()| {
        let stored = encrypter.encrypt(IBAN, &[], VALUE).unwrap();
        URL_SAFE_NO_PAD
            .decode(stored.rsplit_once('.').unwrap().1)
            .unwrap()
    });
    assert_ne!(one[..12], two[..12]);
    assert_ne!(one[12..24], two[12..24]);
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Account {
    holder: String,
    iban: Secret<String>,
}

#[test]
fn a_secret_in_a_value_comes_back_whole_and_is_redacted_everywhere_else() {
    let encrypter = encrypter(1, &[]);
    let account = Account {
        holder: "Ada".to_owned(),
        iban: Secret::from(VALUE),
    };
    let stored = encrypter.encrypt(IBAN, &[], &account).unwrap();
    let read: Account = encrypter.decrypt(IBAN, &[], &stored).unwrap();
    assert_eq!(read, account);
    assert_eq!(
        serde_json::to_string(&account).unwrap(),
        r#"{"holder":"Ada","iban":"<redacted>"}"#
    );
}

#[test]
fn a_hash_is_its_purposes_its_contexts_and_its_keys() {
    let encrypter = encrypter(1, &[]);
    let hash = encrypter.keyed_hash(IBAN, &[], VALUE).unwrap();
    assert_eq!(hash, encrypter.keyed_hash(IBAN, &[], VALUE).unwrap());
    assert_eq!(hash.len(), 64);
    let others = [
        encrypter.keyed_hash(CARD, &[], VALUE),
        encrypter.keyed_hash(IBAN, &[&""], VALUE),
        encrypter.keyed_hash(IBAN, &[&"fr"], VALUE),
        encrypter.keyed_hash(IBAN, &[], "FR76"),
        crate::encrypter(2, &[1]).keyed_hash(IBAN, &[], VALUE),
    ];
    for other in others {
        assert_ne!(hash, other.unwrap());
    }
}

#[test]
fn keyed_hashes_answer_one_per_key_held_the_current_keys_first() {
    let of = |byte| encrypter(byte, &[]).keyed_hash(IBAN, &[], VALUE).unwrap();
    let rotated = encrypter(3, &[1, 2]);
    assert_eq!(
        rotated.keyed_hashes(IBAN, &[], VALUE).unwrap(),
        [of(3), of(1), of(2)]
    );
    assert_eq!(rotated.keyed_hash(IBAN, &[], VALUE).unwrap(), of(3));
}

#[test]
fn a_ring_encrypts_under_its_own_key_and_under_the_one_a_stored_value_names() {
    let before = encrypter(1, &[]).encrypt(IBAN, &[], VALUE).unwrap();
    let rotated = encrypter(2, &[1]);
    let named_by = |stored: &str, byte| stored.starts_with(&format!("v1.{}.", key(byte).id()));

    assert!(named_by(&rotated.encrypt(IBAN, &[], VALUE).unwrap(), 2));
    let beside = rotated.with_key_of(&before).unwrap();
    let stored = beside.encrypt(IBAN, &[], VALUE).unwrap();
    assert!(named_by(&stored, 1));
    let read: String = encrypter(1, &[]).decrypt(IBAN, &[], &stored).unwrap();
    assert_eq!(read, VALUE);
}

#[test]
fn a_key_not_held_is_refused_naming_it_and_the_ones_held() {
    let stored = encrypter(1, &[]).encrypt(IBAN, &[], VALUE).unwrap();
    for (ring, held) in [
        (
            encrypter(2, &[3]),
            format!("{}, {}", key(2).id(), key(3).id()),
        ),
        (Encrypter::default(), "none".to_owned()),
    ] {
        for refused in [
            ring.decrypt::<String>(IBAN, &[], &stored).unwrap_err(),
            ring.with_key_of(&stored).unwrap_err(),
        ] {
            assert_eq!(
                refused.to_string(),
                format!(
                    "the value is encrypted under key {}, which this process does not hold (it \
                     holds {held}): add that key to NESTRS_ENCRYPTION__PREVIOUS_KEYS (or \
                     NESTRS_ENCRYPTION__PREVIOUS_KEYS_FILE)",
                    key(1).id()
                )
            );
        }
    }
}

#[test]
fn a_text_encrypt_never_wrote_is_refused_unquoted() {
    let encrypter = encrypter(1, &[]);
    let id = key(1).id().to_owned();
    for stored in [
        String::new(),
        "marked".to_owned(),
        "v1.marked.AAAA".to_owned(),
        format!("v1.{}.AAAA", id.to_uppercase()),
        format!("v2.{id}.AAAA"),
        format!("v1{id}.AAAA"),
        format!("v1.{id}"),
        format!("v1.{id}.marked!"),
        format!("v1.{id}."),
    ] {
        let refused = encrypter.decrypt::<String>(IBAN, &[], &stored).unwrap_err();
        assert!(matches!(refused, EncryptionError::Decrypt), "{stored}");
        assert!(!refused.to_string().contains("marked"));
    }
    let refused = encrypter.with_key_of("v1.marked.AAAA").unwrap_err();
    assert!(matches!(refused, EncryptionError::Decrypt));
}

#[test]
fn with_no_current_key_nothing_encrypts_or_hashes_and_previous_ones_are_read() {
    let stored = encrypter(1, &[]).encrypt(IBAN, &[], VALUE).unwrap();
    let reads = Encrypter::new(&ring(None, &[1]));
    let read: String = reads.decrypt(IBAN, &[], &stored).unwrap();
    assert_eq!(read, VALUE);
    for refused in [
        Encrypter::default()
            .keyed_hashes(IBAN, &[], VALUE)
            .unwrap_err(),
        reads.require_key().unwrap_err(),
        reads.encrypt(IBAN, &[], VALUE).unwrap_err(),
        reads.keyed_hash(IBAN, &[], VALUE).unwrap_err(),
        reads.keyed_hashes(IBAN, &[], VALUE).unwrap_err(),
    ] {
        assert_eq!(
            refused.to_string(),
            "no encryption key is set: set NESTRS_ENCRYPTION__KEY (or NESTRS_ENCRYPTION__KEY_FILE) \
             to 32 random bytes in base64, as `openssl rand -base64 32` prints, the same in every \
             process that writes or reads what it encrypts"
        );
    }
}

#[test]
fn debug_prints_the_ids_alone() {
    assert_eq!(
        format!("{:?}", encrypter(1, &[2])),
        format!("[{:?}, {:?}]", key(1).id(), key(2).id())
    );
}
