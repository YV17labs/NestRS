//! [`MailInstance`] — the mailer a module, a line and a refusal speak of.

use std::borrow::Cow;

use nest_rs_config::{ConfigService, Namespaced as _, instance_namespace};
use nest_rs_core::Instance;

use crate::MailConfig;

/// The instance a mailer was opened for: the name its lines carry as `instance`,
/// none for the default one, and the namespace its variables are read under.
#[derive(Clone, Debug)]
pub(crate) struct MailInstance {
    name: Option<&'static str>,
    namespace: Cow<'static, str>,
}

impl MailInstance {
    /// The instance `I`: `<PREFIX>_MAIL__*` for the default one,
    /// `<PREFIX>_MAIL__NEWSLETTER__*` for `Newsletter`.
    pub(crate) fn of<I: Instance>() -> Self {
        Self {
            name: (!I::NAME.is_empty()).then_some(I::NAME),
            namespace: instance_namespace::<I>(MailConfig::NAMESPACE),
        }
    }

    /// The `instance` field of a line, left out for the default instance.
    pub(crate) const fn name(&self) -> Option<&'static str> {
        self.name
    }

    /// The name another mailer's `FALLBACK` gives it: `default` for the default
    /// instance.
    pub(crate) const fn label(&self) -> &'static str {
        match self.name {
            Some(name) => name,
            None => "default",
        }
    }

    /// The namespace the instance's [`MailConfig`] is read under.
    pub(crate) fn namespace(&self) -> &str {
        &self.namespace
    }

    /// A reader of the instance's namespace, for what a refusal names.
    pub(crate) fn reader(&self) -> ConfigService {
        ConfigService::for_namespace(&self.namespace)
    }
}
