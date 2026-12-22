use std::fmt;
use std::time::Duration;

use nest_rs_config::{
    Bound, BoundedSetting, Config, ConfigError, ConfigService, DurationBounds, Environment, Field,
    Floor, Namespaced, config, endpoint_shown,
};

use crate::Mailbox;
use crate::backend::{Backend, Unsendable};

const DEFAULT_SEND_TIMEOUT_SECS: u64 = 15;

/// How mail is sent, read from the `<PREFIX>_MAIL__*` keys: [`url`](Self::url)
/// names the mail server, and [`from`](Self::from) who sends.
///
/// `Default` names neither, since both are the deployment's: a boot reading no
/// sender is refused, and so is one naming no server, but where the app or a test
/// binds a transport of its own.
#[config(namespace = "mail", from_env = "manual")]
#[derive(Clone)]
pub struct MailConfig {
    /// What sends: `memory:///` accepts every mail and sends none, in a declared
    /// development or test profile alone. Blank is unset.
    pub url: String,
    /// Who a mail is from when it names no sender of its own, `ada@acme.test` or
    /// `Acme <no-reply@acme.test>`: its domain is a mail's Message-ID's too.
    pub from: Option<Mailbox>,
    /// The most `Mailer::send` waits for a mail to be accepted, the wait for a
    /// connection included. Read from `<PREFIX>_MAIL__SEND_TIMEOUT_SECS`, whole
    /// seconds from 1 to 300, and in code anything above zero up to five minutes;
    /// defaults to 15s. The boot refuses it at or past a net reaching the mailer.
    pub send_timeout: Duration,
}

impl fmt::Debug for MailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailConfig")
            .field("url", &endpoint_shown(&self.url))
            .field("from", &self.from)
            .field("send_timeout", &self.send_timeout)
            .finish()
    }
}

impl Default for MailConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            from: None,
            send_timeout: Duration::from_secs(DEFAULT_SEND_TIMEOUT_SECS),
        }
    }
}

impl Config for MailConfig {
    fn from_env(env: &ConfigService, base: Self) -> nest_rs_config::Result<Self> {
        let url = env
            .setting(Self::URL.key())?
            .filter(|url| !url.value.trim().is_empty());
        let backend = match &url {
            Some(set) => Some(Backend::parse(&set.value).map_err(|why| set.refuse(why))?),
            None if base.url.trim().is_empty() => None,
            None => Some(Backend::parse(&base.url).map_err(|why| refuse_url(env, &why))?),
        };
        if backend == Some(Backend::Memory) {
            refuse_memory_deployed(env)?;
        }
        let from = match env.setting(Self::FROM.key())? {
            Some(set) => Some(
                set.value
                    .parse::<Mailbox>()
                    .map_err(|refused| set.refuse(refused.reason()))?,
            ),
            None => base.from,
        };
        let resolved = Self {
            url: url.map_or(base.url, |set| set.value),
            from,
            send_timeout: Self::SEND_TIMEOUT.read(env, base.send_timeout)?,
        };
        resolved.sender()?;
        Ok(resolved)
    }
}

impl MailConfig {
    // The overlay is written by hand, so each field is bound here as `#[config]`
    // binds it.

    /// [`url`](Self::url)'s key and path.
    pub const URL: Field = Field::new("URL", "MailConfig::url");
    /// [`from`](Self::from)'s key and path.
    pub const FROM: Field = Field::new("FROM", "MailConfig::from");
    /// The whole send's bound, bound to [`send_timeout`](Self::send_timeout).
    pub const SEND_TIMEOUT: BoundedSetting<Duration> = BoundedSetting::new(
        DurationBounds::secs(
            Floor::AboveZero("a zero bound gives up on every mail before the server is asked"),
            Bound::new(
                5 * 60,
                "a caller waiting longer than five minutes on a mail pushes it on the queue",
            ),
        ),
        Field::new("SEND_TIMEOUT", "MailConfig::send_timeout"),
    );

    /// Who sends a mail that names no sender, refused where none is configured,
    /// for a config built in code too.
    pub(crate) fn sender(&self) -> nest_rs_config::Result<&Mailbox> {
        self.from.as_ref().ok_or_else(|| {
            ConfigError::unset(
                Self::NAMESPACE,
                Self::FROM.key(),
                "a mail names who sends it",
            )
        })
    }

    /// The transport this config names, once every refusal the read makes holds
    /// for one built in code too.
    pub(crate) fn backend(&self) -> nest_rs_config::Result<Backend> {
        if self.url.trim().is_empty() {
            return Err(ConfigError::unset(
                Self::NAMESPACE,
                Self::URL.key(),
                "a mail leaves through the server it names, or `memory:///` in development",
            ));
        }
        let env = ConfigService::for_namespace(Self::NAMESPACE);
        let backend = Backend::parse(&self.url).map_err(|why| refuse_url(&env, &why))?;
        match backend {
            Backend::Memory => refuse_memory_deployed(&env)?,
        }
        Ok(backend)
    }
}

/// A URL that names no transport, refused naming the variable, never quoting it.
fn refuse_url(env: &ConfigService, why: &Unsendable) -> ConfigError {
    ConfigError::parse(env.var_name(MailConfig::URL.key()), why.to_string())
}

/// Refuse the transport that sends nothing outside a declared development or
/// test profile: the app would answer that a mail left.
fn refuse_memory_deployed(env: &ConfigService) -> nest_rs_config::Result<()> {
    let environment = Environment::from_env();
    if !environment.is_deployed() {
        return Ok(());
    }
    Err(ConfigError::parse(
        env.var_name(MailConfig::URL.key()),
        format!(
            "names memory, which accepts every mail and sends none — refused in a {} profile, \
             and in one {} does not declare: name the mail server, `smtps://<host>` or \
             `smtp://<host>`",
            environment.as_str(),
            Environment::var_name(),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use nest_rs_config::var_name;

    use super::*;

    fn read(set: &[(&str, &str)]) -> Result<MailConfig, String> {
        MailConfig::from_env(
            &ConfigService::with_vars("mail", set.iter().copied()),
            MailConfig::default(),
        )
        .map_err(|refused| refused.to_string())
    }

    fn under(profile: Option<&str>, test: impl Fn()) {
        #[expect(
            clippy::result_large_err,
            reason = "figment::Jail fixes the closure's error type"
        )]
        figment::Jail::expect_with(|jail| {
            jail.clear_env();
            if let Some(profile) = profile {
                jail.set_env(Environment::var_name(), profile);
            }
            test();
            Ok(())
        });
    }

    #[test]
    fn a_sender_is_read_and_one_that_is_none_is_refused_without_being_quoted() {
        let from = ("FROM", "Acme <no-reply@acme.test>");
        let config = read(&[from]).expect("a sender");
        assert_eq!(
            config.from.as_ref().map(Mailbox::address),
            Some("no-reply@acme.test")
        );
        let refused = read(&[("FROM", "s3cr3t")]).expect_err("no address");
        assert_eq!(
            refused,
            format!(
                "invalid value for {}: is no mail address: write `ada@acme.test` or \
                 `Ada <ada@acme.test>`",
                var_name("mail", "FROM")
            )
        );
        let unset = read(&[]).expect_err("no sender");
        assert!(
            unset.contains(&var_name("mail", "FROM"))
                && unset.contains("a mail names who sends it"),
            "{unset}"
        );
    }

    #[test]
    fn memory_is_refused_wherever_it_would_lose_a_mail_somebody_awaits() {
        let memory = [("FROM", "no-reply@acme.test"), ("URL", "memory:///")];
        let built = MailConfig {
            url: "memory:///".into(),
            ..MailConfig::default()
        };
        for profile in ["development", "test"] {
            under(Some(profile), || {
                read(&memory).expect(profile);
                assert_eq!(built.backend().expect(profile), Backend::Memory);
            });
        }
        for profile in [Some("production"), Some("staging"), None] {
            under(profile, || {
                for refused in [
                    read(&memory).expect_err("sends nothing"),
                    built.backend().expect_err("sends nothing").to_string(),
                ] {
                    assert!(refused.contains(&var_name("mail", "URL")), "{refused}");
                    assert!(refused.contains("sends none"), "{refused}");
                }
            });
        }
    }

    #[test]
    fn a_url_naming_no_server_is_refused_without_being_quoted_and_a_blank_one_is_unset() {
        let from = ("FROM", "no-reply@acme.test");
        let refused = read(&[from, ("URL", "https://ada:s3cr3t@mail.test")]).expect_err("https");
        assert!(refused.contains("names no mail server"), "{refused}");
        assert!(!refused.contains("s3cr3t"), "{refused}");
        assert_eq!(read(&[from, ("URL", " ")]).expect("unset").url, "");
    }

    #[test]
    fn the_send_is_held_to_five_minutes() {
        let from = ("FROM", "no-reply@acme.test");
        assert_eq!(
            read(&[from]).expect("the default").send_timeout,
            Duration::from_secs(15)
        );
        for refused in ["0", "301"] {
            read(&[from, ("SEND_TIMEOUT_SECS", refused)]).expect_err(refused);
        }
    }

    #[test]
    fn debug_prints_no_address_and_no_credential() {
        let config = MailConfig {
            url: "smtps://ada:s3cr3t@mail.test".into(),
            from: "Acme <no-reply@acme.test>".parse().ok(),
            ..MailConfig::default()
        };
        let printed = format!("{config:?}");
        for marked in ["s3cr3t", "no-reply", "acme", "Acme"] {
            assert!(!printed.contains(marked), "{printed}");
        }
        assert!(printed.contains("smtps://mail.test"), "{printed}");
    }
}
