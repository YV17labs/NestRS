use std::time::Duration;

use nest_rs_core::Secret;

/// An access token a mailer signs in with, and how long it is good for.
#[derive(Clone, Debug)]
pub struct MailToken {
    pub(crate) access_token: Secret<String>,
    /// `None` where whoever issued it did not say: kept until the server refuses it.
    pub(crate) expires_in: Option<Duration>,
}

impl MailToken {
    /// A token good for `expires_in` from now.
    pub fn new(access_token: impl Into<Secret<String>>, expires_in: Duration) -> Self {
        Self {
            access_token: access_token.into(),
            expires_in: Some(expires_in),
        }
    }
}
