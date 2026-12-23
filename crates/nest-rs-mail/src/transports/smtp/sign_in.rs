use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use nest_rs_config::{ConfigError, ConfigService};
use nest_rs_core::Secret;

use super::tokens::SmtpTokens;
use crate::backend::{Security, SmtpServer};
use crate::config::held;
use crate::instance::MailInstance;
use crate::{MailConfig, MailOAuth, MailTokenSource};

/// The longest a command that opens a sign-in may be, CRLF included (RFC 4954
/// section 4).
const LONGEST_LINE: usize = 512;

/// Who the server is signed in to as.
pub(super) enum SmtpSignIn {
    Nobody,
    /// A user and its password.
    Password(Secret<(String, String)>),
    Token(SmtpTokens),
}

impl SmtpSignIn {
    /// What `config` says, a user alone awaiting the token source of the app.
    pub(super) fn of(
        config: &MailConfig,
        server: &SmtpServer,
        instance: &MailInstance,
    ) -> nest_rs_config::Result<Self> {
        let env = &instance.reader();
        let source = config.oauth.source(env)?;
        let (user, password) = (&config.username, &config.password);
        if !held(user) {
            if !held(password) && source.is_none() {
                return Ok(Self::Nobody);
            }
            return Err(ConfigError::unset(
                env.namespace(),
                MailConfig::USERNAME.key(),
                "a password or a token signs a user in: name that user",
            ));
        }
        if source.is_some() {
            refuse_a_token_in_plaintext(env, server)?;
        }
        if !held(password) {
            let tokens = SmtpTokens::new(instance.name(), user.clone(), source);
            return Ok(Self::Token(tokens));
        }
        if source.is_some() {
            return Err(ConfigError::parse(
                env.var_name(MailConfig::PASSWORD.key()),
                "is set beside a token: a user signs in one way, so unset one of the two",
            ));
        }
        let both = (
            user.expose_secret().clone(),
            password.expose_secret().clone(),
        );
        Ok(Self::Password(Secret::new(both)))
    }

    /// Take the token `source` the app provides, if any, refusing what `env` sets
    /// beside it, and a user no password and no token signs in.
    pub(super) fn by(
        &self,
        source: Option<Arc<dyn MailTokenSource>>,
        server: &SmtpServer,
        env: &ConfigService,
    ) -> nest_rs_config::Result<()> {
        let signed_in_by = match self {
            Self::Nobody => None,
            Self::Password(_) => Some(MailConfig::PASSWORD.key()),
            Self::Token(tokens) if tokens.has_source() => Some(MailOAuth::TOKEN_URL),
            Self::Token(tokens) => {
                let Some(source) = source else {
                    return Err(ConfigError::unset(
                        env.namespace(),
                        MailConfig::PASSWORD.key(),
                        "a user signs in with a password or a token: set one, or provide a \
                         `MailTokenSource`",
                    ));
                };
                refuse_a_token_in_plaintext(env, server)?;
                tokens.ask(source);
                return Ok(());
            }
        };
        match (source, signed_in_by) {
            (None, _) => Ok(()),
            (Some(_), None) => Err(ConfigError::unset(
                env.namespace(),
                MailConfig::USERNAME.key(),
                "the app provides a token source, and a token signs a user in",
            )),
            (Some(_), Some(beside)) => Err(ConfigError::parse(
                env.var_name(beside),
                "is set while the app provides a token source: a user signs in one way, so unset \
                 it or drop the source",
            )),
        }
    }
}

/// Refuse a token sent in plaintext: it signs in whoever reads it until it expires.
fn refuse_a_token_in_plaintext(
    env: &ConfigService,
    server: &SmtpServer,
) -> nest_rs_config::Result<()> {
    if server.security != Security::Plaintext {
        return Ok(());
    }
    Err(ConfigError::parse(
        env.var_name(MailConfig::URL.key()),
        "opens the connection in plaintext, which would show the token: drop `?tls=none`",
    ))
}

/// How a token is sent. Written here: lettre has no OAUTHBEARER, and its XOAUTH2
/// answers a refusal's challenge with the token again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TokenMechanism {
    /// RFC 7628.
    OAuthBearer,
    /// What Google and Microsoft spoke before it.
    XOAuth2,
}

impl TokenMechanism {
    /// What signs `user` in to `server` with `token`, each line said at the server's
    /// 334: the last one answers the challenge a refusal opens with, whose words are
    /// never read, and the server's code follows it.
    pub(super) fn lines(self, user: &str, token: &str, server: &SmtpServer) -> Vec<String> {
        let (name, yielding) = match self {
            Self::OAuthBearer => ("OAUTHBEARER", "AQ=="),
            Self::XOAuth2 => ("XOAUTH2", ""),
        };
        let response = BASE64.encode(self.response(user, token, server));
        let whole = format!("AUTH {name} {response}\r\n");
        let mut lines = if whole.len() <= LONGEST_LINE {
            vec![whole]
        } else {
            vec![format!("AUTH {name}\r\n"), format!("{response}\r\n")]
        };
        lines.push(format!("{yielding}\r\n"));
        lines
    }

    fn response(self, user: &str, token: &str, server: &SmtpServer) -> String {
        match self {
            Self::OAuthBearer => {
                // RFC 5801 section 4: a name holds neither as itself.
                let user = user.replace('=', "=3D").replace(',', "=2C");
                let SmtpServer { host, port, .. } = server;
                format!("n,a={user},\x01host={host}\x01port={port}\x01auth=Bearer {token}\x01\x01")
            }
            Self::XOAuth2 => format!("user={user}\x01auth=Bearer {token}\x01\x01"),
        }
    }
}

#[cfg(test)]
mod tests {
    use url::Host;

    use super::*;

    fn server() -> SmtpServer {
        SmtpServer {
            host: Host::Domain("mail.acme.test".into()),
            port: 587,
            security: Security::StartTls,
        }
    }

    #[test]
    fn a_token_is_sent_byte_for_byte_as_each_mechanism_writes_it() {
        for (mechanism, user, response) in [
            (
                TokenMechanism::OAuthBearer,
                "a=d,a",
                "n,a=a=3Dd=2Ca,\x01host=mail.acme.test\x01port=587\x01auth=Bearer t0k3n\x01\x01",
            ),
            (
                TokenMechanism::XOAuth2,
                "a=d,a",
                "user=a=d,a\x01auth=Bearer t0k3n\x01\x01",
            ),
        ] {
            assert_eq!(mechanism.response(user, "t0k3n", &server()), response);
        }
        // Google's own example of the mechanism.
        let said = TokenMechanism::XOAuth2.lines(
            "someuser@example.com",
            "ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg",
            &server(),
        );
        assert_eq!(
            said,
            [
                "AUTH XOAUTH2 dXNlcj1zb21ldXNlckBleGFtcGxlLmNvbQFhdXRoPUJlYXJlciB5YTI5LnZGOWRmdDRxbVRjMk52YjNSbGNrQmhkSFJoZG1semRHRXVZMjl0Q2cBAQ==\r\n",
                "\r\n",
            ]
        );
    }
}
