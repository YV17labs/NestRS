//! [`MailRedirect`] — who a mailer's mails really go to, and what each profile says
//! of it.

use std::borrow::Cow;

use nest_rs_config::{ConfigError, Environment, FromSetting};

use crate::instance::MailInstance;
use crate::{MailConfig, Mailbox, TARGET};

/// What a mailer does with the addresses its mails are written to: `none`, or the
/// one address that receives them all, as `<PREFIX>_MAIL__REDIRECT_TO` says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MailRedirect {
    /// Nothing said: each mail goes to its recipients, but in staging, where the
    /// boot asks for an answer.
    #[default]
    ByProfile,
    /// Each mail goes to its recipients, in staging too: `none`.
    Off,
    /// Every mail goes to this one address in place of all its recipients, which a
    /// production profile refuses.
    To(Mailbox),
}

impl FromSetting for MailRedirect {
    fn from_setting(text: &str) -> Result<Self, Cow<'static, str>> {
        if text == "none" {
            return Ok(Self::Off);
        }
        text.parse().map(Self::To).map_err(|refused| {
            let why = refused.reason();
            format!("{why}, or `none` to write to their real recipients").into()
        })
    }
}

impl MailRedirect {
    /// The address `instance`'s mails all go to under the process's profile, if any,
    /// said once where a deployment reads it.
    pub(crate) fn resolved(
        &self,
        instance: &MailInstance,
    ) -> nest_rs_config::Result<Option<Mailbox>> {
        let environment = Environment::from_env();
        match (self, environment) {
            (Self::To(_), Environment::Production) => Err(ConfigError::parse(
                instance.reader().var_name(MailConfig::REDIRECT_TO.key()),
                format!(
                    "sends every mail to one address, refused in a production profile and in one \
                     {} does not declare: unset it",
                    Environment::var_name()
                ),
            )),
            (Self::To(address), _) => {
                tracing::info!(
                    target: TARGET,
                    instance = instance.name(),
                    environment = environment.as_str(),
                    "every mail goes to one address, whoever it is written to",
                );
                Ok(Some(address.clone()))
            }
            (Self::ByProfile, Environment::Staging) => Err(ConfigError::unset(
                instance.namespace(),
                MailConfig::REDIRECT_TO.key(),
                "a staging deployment says where its mails go: one address that receives them \
                 all, or `none` to write to their real recipients",
            )),
            (Self::Off, Environment::Staging) => {
                tracing::warn!(
                    target: TARGET,
                    instance = instance.name(),
                    environment = environment.as_str(),
                    "a staging deployment writes to its mails' real recipients",
                );
                Ok(None)
            }
            (Self::ByProfile | Self::Off, _) => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_redirect_is_none_or_an_address_and_nothing_else() {
        assert_eq!(MailRedirect::from_setting("none"), Ok(MailRedirect::Off));
        assert_eq!(
            MailRedirect::from_setting("QA <qa@acme.test>"),
            Ok(MailRedirect::To(
                "QA <qa@acme.test>".parse().expect("an address")
            ))
        );
        for refused in ["s3cr3t", "", "no", "s3cr3t@acme.test, bob@acme.test"] {
            let why = MailRedirect::from_setting(refused).expect_err(refused);
            assert_eq!(
                why,
                "is no mail address: write `ada@acme.test` or `Ada <ada@acme.test>`, or `none` \
                 to write to their real recipients"
            );
        }
    }
}
