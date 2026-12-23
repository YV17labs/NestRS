//! [`MailDkim`] — the keys a mailer's mails are signed with.

use nest_rs_config::{ConfigField, ConfigService};
use nest_rs_core::Secret;

use crate::config::{resolve_credential, resolve_text};

/// The keys a mailer signs its mails with by SMTP (DKIM, RFC 6376), read from
/// `<PREFIX>_MAIL__DKIM_*`: none signs nothing, and a second one signs beside the
/// first, for a rotation or for Ed25519 beside RSA.
///
/// A key is PEM, PKCS#8 or, for RSA, PKCS#1, and its algorithm is read off it:
/// `rsa-sha256` from 2048 bits, or `ed25519-sha256`.
///
/// Set it for a server that relays a mail as it is; a provider that rewrites headers, as
/// Amazon SES does `Date` and `Message-ID`, signs for you: leave it unset.
#[derive(Clone, Debug, Default)]
pub struct MailDkim {
    /// The name the key is published under, `<selector>._domainkey.<domain>`. Read
    /// from `<PREFIX>_MAIL__DKIM_SELECTOR`; blank is unset.
    pub selector: String,
    /// The private key, in PEM. Read from `<PREFIX>_MAIL__DKIM_KEY`.
    pub key: Secret<String>,
    /// The domain the keys are published under, the configured sender's or a parent
    /// of it: the sender's where unset. Read from `<PREFIX>_MAIL__DKIM_DOMAIN`; blank
    /// is unset.
    pub domain: String,
    /// The second key's name. Read from `<PREFIX>_MAIL__DKIM_SECOND_SELECTOR`; blank
    /// is unset.
    pub second_selector: String,
    /// The second private key, in PEM. Read from `<PREFIX>_MAIL__DKIM_SECOND_KEY`.
    pub second_key: Secret<String>,
}

impl MailDkim {
    pub(crate) const SELECTOR: &str = "DKIM_SELECTOR";
    pub(crate) const KEY: &str = "DKIM_KEY";
    pub(crate) const DOMAIN: &str = "DKIM_DOMAIN";
    pub(crate) const SECOND_SELECTOR: &str = "DKIM_SECOND_SELECTOR";
    pub(crate) const SECOND_KEY: &str = "DKIM_SECOND_KEY";
}

impl ConfigField for MailDkim {
    fn overlay(env: &ConfigService, key: &str, base: Self) -> nest_rs_config::Result<Self> {
        let named = |member: &str| format!("{key}_{member}");
        let text = |member: &str, base| resolve_text(env, &named(member), base);
        let secret = |member: &str, base| resolve_credential(env.setting(&named(member))?, base);
        Ok(Self {
            selector: text("SELECTOR", base.selector)?,
            key: secret("KEY", base.key)?,
            domain: text("DOMAIN", base.domain)?,
            second_selector: text("SECOND_SELECTOR", base.second_selector)?,
            second_key: secret("SECOND_KEY", base.second_key)?,
        })
    }
}
