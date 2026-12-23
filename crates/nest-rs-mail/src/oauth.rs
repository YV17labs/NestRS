//! [`MailOAuth`] — the endpoint a mailer's token is asked of.

use std::fmt;
use std::sync::Arc;

use nest_rs_config::{ConfigError, ConfigField, ConfigService, endpoint_shown};
use nest_rs_core::Secret;

use crate::MailTokenSource;
use crate::config::{held, resolve_credential, resolve_text};

/// The endpoint a mailer asks the token it signs in with of, read from
/// `<PREFIX>_MAIL__OAUTH_*`: by the client credentials grant (RFC 6749 section 4.4),
/// or by a refresh token where one is set.
#[derive(Clone, Default)]
pub struct MailOAuth {
    /// The token endpoint, `https` alone. Read from `<PREFIX>_MAIL__OAUTH_TOKEN_URL`;
    /// blank is unset.
    pub token_url: String,
    /// The client registered with the endpoint. Read from
    /// `<PREFIX>_MAIL__OAUTH_CLIENT_ID`; blank is unset.
    pub client_id: String,
    /// The client's secret. Read from `<PREFIX>_MAIL__OAUTH_CLIENT_SECRET`.
    pub client_secret: Secret<String>,
    /// The scopes asked for, the endpoint's own where none is. Read from
    /// `<PREFIX>_MAIL__OAUTH_SCOPES`, separated by commas.
    pub scopes: Vec<String>,
    /// The refresh token each access token is asked with; one the endpoint issues in
    /// its place is held in memory alone. Read from
    /// `<PREFIX>_MAIL__OAUTH_REFRESH_TOKEN`.
    pub refresh_token: Secret<String>,
}

impl fmt::Debug for MailOAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailOAuth")
            .field("token_url", &endpoint_shown(&self.token_url))
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret)
            .field("scopes", &self.scopes)
            .field("refresh_token", &self.refresh_token)
            .finish()
    }
}

impl ConfigField for MailOAuth {
    fn overlay(env: &ConfigService, key: &str, base: Self) -> nest_rs_config::Result<Self> {
        let named = |member: &str| format!("{key}_{member}");
        let text = |member: &str, base| resolve_text(env, &named(member), base);
        let secret = |member: &str, base| resolve_credential(env.setting(&named(member))?, base);
        Ok(Self {
            token_url: text("TOKEN_URL", base.token_url)?,
            client_id: text("CLIENT_ID", base.client_id)?,
            client_secret: secret("CLIENT_SECRET", base.client_secret)?,
            scopes: Vec::overlay(env, &named("SCOPES"), base.scopes)?,
            refresh_token: secret("REFRESH_TOKEN", base.refresh_token)?,
        })
    }
}

impl MailOAuth {
    pub(crate) const TOKEN_URL: &str = "OAUTH_TOKEN_URL";
    pub(crate) const CLIENT_ID: &str = "OAUTH_CLIENT_ID";
    pub(crate) const CLIENT_SECRET: &str = "OAUTH_CLIENT_SECRET";
    pub(crate) const SCOPES: &str = "OAUTH_SCOPES";
    pub(crate) const REFRESH_TOKEN: &str = "OAUTH_REFRESH_TOKEN";

    fn is_set(&self) -> bool {
        !self.token_url.trim().is_empty()
            || !self.client_id.trim().is_empty()
            || held(&self.client_secret)
            || !self.scopes.is_empty()
            || held(&self.refresh_token)
    }
}

#[cfg(not(feature = "oauth"))]
impl MailOAuth {
    /// None, and what this build cannot ask a token with is refused.
    pub(crate) fn source(
        &self,
        env: &ConfigService,
    ) -> nest_rs_config::Result<Option<Arc<dyn MailTokenSource>>> {
        if !self.is_set() {
            return Ok(None);
        }
        Err(ConfigError::parse(
            env.var_name(Self::TOKEN_URL),
            "asks for a token in a build that asks for none: turn on the feature `oauth-client` \
             of `nest-rs`, or provide a `MailTokenSource`",
        ))
    }
}

#[cfg(feature = "oauth")]
mod endpoint {
    use nest_rs_config::ClientTls;
    use nest_rs_core::{async_trait, error_message};
    use nest_rs_oauth_client::__private::{TokenEndpoint, TokenRequest};
    use nest_rs_oauth_client::OAuthClientConfig;
    use url::Url;

    use super::{Arc, ConfigError, ConfigService, MailOAuth, MailTokenSource, held};
    use crate::{MailError, MailToken};

    impl MailOAuth {
        /// The endpoint these name, if any; it is dialled at the first token.
        pub(crate) fn source(
            &self,
            env: &ConfigService,
        ) -> nest_rs_config::Result<Option<Arc<dyn MailTokenSource>>> {
            if !self.is_set() {
                return Ok(None);
            }
            for (key, set) in [
                (Self::TOKEN_URL, !self.token_url.trim().is_empty()),
                (Self::CLIENT_ID, !self.client_id.trim().is_empty()),
                (Self::CLIENT_SECRET, held(&self.client_secret)),
            ] {
                if !set {
                    return Err(ConfigError::unset(
                        env.namespace(),
                        key,
                        "a token is asked of its endpoint with a URL, a client id and a client \
                         secret: set the three",
                    ));
                }
            }
            if !Url::parse(&self.token_url).is_ok_and(|url| url.scheme() == "https") {
                return Err(ConfigError::parse(
                    env.var_name(Self::TOKEN_URL),
                    "must be an https URL: RFC 6749 section 3.2 requires TLS at the token \
                     endpoint, which receives the client secret",
                ));
            }
            if OAuthClientConfig::validate_scopes(&self.scopes).is_err() {
                return Err(ConfigError::parse(
                    env.var_name(Self::SCOPES),
                    "holds an entry that is no scope (RFC 6749 section 3.3)",
                ));
            }
            let endpoint = TokenEndpoint::new(TokenRequest {
                token_url: self.token_url.clone(),
                client_id: self.client_id.clone(),
                client_secret: self.client_secret.clone(),
                scopes: self.scopes.clone(),
                refresh_token: held(&self.refresh_token).then(|| self.refresh_token.clone()),
                tls: ClientTls::default(),
            })
            .map_err(|error| {
                ConfigError::parse(
                    env.var_name(Self::TOKEN_URL),
                    format!("cannot be asked for a token: {}", error_message(&error)),
                )
            })?;
            Ok(Some(Arc::new(endpoint)))
        }
    }

    #[async_trait]
    impl MailTokenSource for TokenEndpoint {
        async fn token(&self) -> Result<MailToken, MailError> {
            // The endpoint's own, which an inherent method is before a trait's.
            let issued = Self::token(self).await.map_err(MailError::unavailable)?;
            Ok(MailToken {
                access_token: issued.access_token,
                expires_in: issued.expires_in,
            })
        }
    }
}
