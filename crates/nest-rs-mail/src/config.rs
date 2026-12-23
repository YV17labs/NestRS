use std::fmt;
use std::time::Duration;

use nest_rs_config::{
    Bound, BoundedSetting, ClientTls, Config, ConfigError, ConfigField as _, ConfigService,
    CountBounds, DurationBounds, Environment, Field, Floor, Namespaced, Setting, config,
    endpoint_shown,
};
use nest_rs_core::Secret;

use crate::Mailbox;
use crate::backend::{Backend, Security};

const DEFAULT_MAX_CONNECTIONS: u32 = 5;
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 10;
const DEFAULT_SEND_TIMEOUT_SECS: u64 = 15;

/// Why a bound of the SMTP exchange is held to the whole send's longest.
const WITHIN_A_SEND: Bound = Bound::new(5 * 60, "the whole send waits no longer");

/// How mail is sent, read from the `<PREFIX>_MAIL__*` keys: [`url`](Self::url)
/// names the mail server, and [`from`](Self::from) who sends.
///
/// `Default` names neither, since both are the deployment's: a boot reading no
/// sender is refused, and so is one naming no server, but where the app or a test
/// binds a transport of its own.
#[config(namespace = "mail", from_env = "manual")]
#[derive(Clone)]
pub struct MailConfig {
    /// What sends. `smtps://<host>` speaks TLS from its first byte, on port 465
    /// unless the URL names one; `smtp://<host>` requires STARTTLS, on 587;
    /// `smtp://<host>?tls=none` is in plaintext, said at `warn` in a deployment
    /// whose server is off the loopback. The certificate and its host are always
    /// verified. `memory:///` accepts every mail and sends none, in a declared
    /// development or test profile alone. Blank is unset.
    pub url: String,
    /// Who a mail is from when it names no sender of its own, `ada@acme.test` or
    /// `Acme <no-reply@acme.test>`. Its domain is also the name each connection
    /// gives the mail server in EHLO, whatever sender a mail names.
    pub from: Option<Mailbox>,
    /// The user the server is signed in to as, by AUTH PLAIN or LOGIN; blank
    /// signs in to none. Set with [`password`](Self::password), never alone.
    pub username: Secret<String>,
    /// The password [`username`](Self::username) signs in with.
    pub password: Secret<String>,
    /// The authorities the server's certificate must chain to, in place of the
    /// system's, and the certificate presented to it, read from
    /// `<PREFIX>_MAIL__TLS_CA_CERT`, `TLS_CERT` and `TLS_KEY`.
    pub tls: ClientTls,
    /// The most connections open to the server at once, reused from mail to mail.
    /// Queued mails hold all of them but one, kept for a mail sent at once; a
    /// pool of one is shared. A mail with no connection left waits for one within
    /// its own bound: [`send_timeout`](Self::send_timeout), or a queued mail's ten
    /// minutes. Read from `<PREFIX>_MAIL__MAX_CONNECTIONS`, from 1 to 100; defaults
    /// to 5.
    pub max_connections: u32,
    /// The most a connection to the server waits to open, and its TLS handshake
    /// again. Read from `<PREFIX>_MAIL__CONNECT_TIMEOUT_SECS`; defaults to 5s, and
    /// is refused at or past [`send_timeout`](Self::send_timeout).
    pub connect_timeout: Duration,
    /// The most each exchange with the server waits for its answer, the greeting
    /// and EHLO counting as one; a mail's own transfer is held by the whole send's
    /// bound alone. Read from `<PREFIX>_MAIL__COMMAND_TIMEOUT_SECS`; defaults to
    /// 10s, and is refused at or past [`send_timeout`](Self::send_timeout).
    pub command_timeout: Duration,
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
            .field("username", &self.username)
            .field("password", &self.password)
            .field("tls", &self.tls)
            .field("max_connections", &self.max_connections)
            .field("connect_timeout", &self.connect_timeout)
            .field("command_timeout", &self.command_timeout)
            .field("send_timeout", &self.send_timeout)
            .finish()
    }
}

impl Default for MailConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            from: None,
            username: Secret::new(String::new()),
            password: Secret::new(String::new()),
            tls: ClientTls::default(),
            max_connections: DEFAULT_MAX_CONNECTIONS,
            connect_timeout: Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS),
            command_timeout: Duration::from_secs(DEFAULT_COMMAND_TIMEOUT_SECS),
            send_timeout: Duration::from_secs(DEFAULT_SEND_TIMEOUT_SECS),
        }
    }
}

impl Config for MailConfig {
    fn from_env(env: &ConfigService, base: Self) -> nest_rs_config::Result<Self> {
        let url = env
            .setting(Self::URL.key())?
            .filter(|url| !url.value.trim().is_empty());
        if let Some(set) = &url {
            Backend::parse(&set.value).map_err(|why| set.refuse(why))?;
        }
        let from = match env.setting(Self::FROM.key())? {
            Some(set) => Some(
                set.value
                    .parse::<Mailbox>()
                    .map_err(|refused| set.refuse(refused.reason()))?,
            ),
            None => base.from,
        };
        let username = env.setting(Self::USERNAME.key())?;
        let password = env.setting(Self::PASSWORD.key())?;
        refuse_half_a_credential(username.as_ref(), password.as_ref())?;
        let resolved = Self {
            url: url.map_or(base.url, |set| set.value),
            from,
            username: resolve_credential(username, base.username)?,
            password: resolve_credential(password, base.password)?,
            tls: ClientTls::overlay(env, "TLS", base.tls)?,
            max_connections: Self::MAX_CONNECTIONS.read(env, base.max_connections)?,
            connect_timeout: Self::CONNECT_TIMEOUT.read(env, base.connect_timeout)?,
            command_timeout: Self::COMMAND_TIMEOUT.read(env, base.command_timeout)?,
            send_timeout: Self::SEND_TIMEOUT.read(env, base.send_timeout)?,
        };
        if resolved.checked(env)? == Some(Backend::Memory) {
            refuse_smtp_settings(env)?;
        }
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
    /// [`username`](Self::username)'s key and path.
    pub const USERNAME: Field = Field::new("USERNAME", "MailConfig::username");
    /// [`password`](Self::password)'s key and path.
    pub const PASSWORD: Field = Field::new("PASSWORD", "MailConfig::password");
    /// The pool's size, bound to [`max_connections`](Self::max_connections).
    pub const MAX_CONNECTIONS: BoundedSetting<u32> = BoundedSetting::new(
        CountBounds::new(
            Bound::new(1, "with none, no mail leaves"),
            Bound::new(
                100,
                "a mail server refuses a client opening more at once, and mail sent by the \
                 hundred is the queue's",
            ),
        ),
        Field::new("MAX_CONNECTIONS", "MailConfig::max_connections"),
    );
    /// The dial's bound, bound to [`connect_timeout`](Self::connect_timeout).
    pub const CONNECT_TIMEOUT: BoundedSetting<Duration> = BoundedSetting::new(
        DurationBounds::secs(
            Floor::AboveZero("a zero bound reaches no server"),
            WITHIN_A_SEND,
        ),
        Field::new("CONNECT_TIMEOUT", "MailConfig::connect_timeout"),
    );
    /// Each exchange's bound, bound to [`command_timeout`](Self::command_timeout).
    pub const COMMAND_TIMEOUT: BoundedSetting<Duration> = BoundedSetting::new(
        DurationBounds::secs(
            Floor::AboveZero("a zero bound reads no answer"),
            WITHIN_A_SEND,
        ),
        Field::new("COMMAND_TIMEOUT", "MailConfig::command_timeout"),
    );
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
        Self::MAX_CONNECTIONS.check(Self::NAMESPACE, self.max_connections)?;
        Self::CONNECT_TIMEOUT.check(Self::NAMESPACE, self.connect_timeout)?;
        Self::COMMAND_TIMEOUT.check(Self::NAMESPACE, self.command_timeout)?;
        self.checked(&ConfigService::for_namespace(Self::NAMESPACE))?
            .ok_or_else(|| {
                ConfigError::unset(
                    Self::NAMESPACE,
                    Self::URL.key(),
                    "a mail leaves through the server it names, or `memory:///` in development",
                )
            })
    }

    /// What the settings refuse of one another, wherever each was set, and the
    /// transport they name, if any.
    fn checked(&self, env: &ConfigService) -> nest_rs_config::Result<Option<Backend>> {
        if let Some(missing) = match (held(&self.username), held(&self.password)) {
            (true, false) => Some(Self::PASSWORD),
            (false, true) => Some(Self::USERNAME),
            _ => None,
        } {
            return Err(ConfigError::unset(
                Self::NAMESPACE,
                missing.key(),
                "a user signs in with a password: set both, or neither",
            ));
        }
        self.tls.check(env)?;
        if self.url.trim().is_empty() {
            return Ok(None);
        }
        let backend = Backend::parse(&self.url)
            .map_err(|why| ConfigError::parse(env.var_name(Self::URL.key()), why.to_string()))?;
        match &backend {
            Backend::Memory => refuse_memory_deployed(env)?,
            Backend::Smtp(server) => {
                if server.security == Security::Plaintext {
                    self.tls
                        .refuse_beside_plaintext(env, &env.var_name(Self::URL.key()))?;
                }
                self.refuse_past_the_send(Self::CONNECT_TIMEOUT, self.connect_timeout)?;
                self.refuse_past_the_send(Self::COMMAND_TIMEOUT, self.command_timeout)?;
            }
        }
        Ok(Some(backend))
    }

    /// Refuse a bound of the exchange the whole send's would always meet first.
    fn refuse_past_the_send(
        &self,
        setting: BoundedSetting<Duration>,
        value: Duration,
    ) -> nest_rs_config::Result<()> {
        if value < self.send_timeout {
            return Ok(());
        }
        Err(ConfigError::parse(
            setting.var_or_field(Self::NAMESPACE),
            format!(
                "is {value:?}, at or past the {:?} of {}, which cuts the whole send first: lower \
                 it, or raise the other",
                self.send_timeout,
                Self::SEND_TIMEOUT.var_or_field(Self::NAMESPACE),
            ),
        ))
    }
}

/// Whether `credential` holds one: blank is unset.
pub(crate) fn held(credential: &Secret<String>) -> bool {
    !credential.expose_secret().trim().is_empty()
}

/// Refuse a user or a password the environment set without the other, whatever
/// the code pins: the environment replaces the pair whole or not at all.
fn refuse_half_a_credential(
    username: Option<&Setting>,
    password: Option<&Setting>,
) -> nest_rs_config::Result<()> {
    let (set, other) = match (username, password) {
        (Some(set), None) => (set, MailConfig::PASSWORD),
        (None, Some(set)) => (set, MailConfig::USERNAME),
        _ => return Ok(()),
    };
    Err(ConfigError::unset(
        MailConfig::NAMESPACE,
        other.key(),
        format!("{} is set: set both, or neither", set.var()),
    ))
}

/// The resolved credential: the setting's, refusing a blank one under the
/// spelling that set it, or `base` when unset.
fn resolve_credential(
    setting: Option<Setting>,
    base: Secret<String>,
) -> nest_rs_config::Result<Secret<String>> {
    match setting {
        Some(setting) if setting.value.trim().is_empty() => {
            Err(setting.refuse("is blank — it must hold the credential, or be unset"))
        }
        Some(setting) => Ok(Secret::new(setting.value)),
        None => Ok(base),
    }
}

/// Refuse an SMTP setting the environment set beside `memory:///`, which reads
/// none of it, naming the first one set.
fn refuse_smtp_settings(env: &ConfigService) -> nest_rs_config::Result<()> {
    const UNREAD: &str = "is set beside `memory:///`, which sends nothing and reads none of it: \
                          unset it, or name the mail server";
    for key in [
        MailConfig::USERNAME.key(),
        MailConfig::PASSWORD.key(),
        "TLS_CA_CERT",
        "TLS_CERT",
        "TLS_KEY",
        MailConfig::MAX_CONNECTIONS.field().key(),
    ] {
        if let Some(set) = env.setting(key)? {
            return Err(set.refuse(UNREAD));
        }
    }
    for bound in [MailConfig::CONNECT_TIMEOUT, MailConfig::COMMAND_TIMEOUT] {
        // Over no base, what is read is what the environment set.
        let set = BoundedSetting::<Option<Duration>>::new(bound.bounds(), bound.field());
        if set.read(env, None)?.is_some() {
            return Err(ConfigError::parse(bound.var(MailConfig::NAMESPACE), UNREAD));
        }
    }
    Ok(())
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
    fn half_a_credential_or_a_blank_one_is_refused_naming_its_setting() {
        const FROM: (&str, &str) = ("FROM", "no-reply@acme.test");
        for (set, missing) in [("USERNAME", "PASSWORD"), ("PASSWORD", "USERNAME")] {
            let refused = read(&[FROM, (set, "s3cr3t")]).expect_err("half a credential");
            for key in [set, missing] {
                assert!(refused.contains(&var_name("mail", key)), "{refused}");
            }
            assert!(!refused.contains("s3cr3t"), "{refused}");
        }
        let refused =
            read(&[FROM, ("USERNAME", "ada"), ("PASSWORD", " ")]).expect_err("a blank one");
        assert!(refused.contains(&var_name("mail", "PASSWORD")), "{refused}");
        assert!(refused.contains("is blank"), "{refused}");
        read(&[FROM, ("USERNAME", "ada"), ("PASSWORD", "s3cr3t")]).expect("both");

        let built = MailConfig {
            url: "smtps://mail.test".into(),
            username: Secret::new("ada".into()),
            ..MailConfig::default()
        };
        let refused = built.backend().expect_err("half a credential").to_string();
        assert!(refused.contains(&var_name("mail", "PASSWORD")), "{refused}");
    }

    #[test]
    fn tls_material_beside_a_plaintext_url_is_refused() {
        let tls = nest_rs_testing::TestAuthority::new().client_tls();
        let config = |url: &str| MailConfig {
            url: url.into(),
            tls: tls.clone(),
            ..MailConfig::default()
        };
        config("smtps://mail.test").backend().expect("verified");
        let refused = config("smtp://mail.test?tls=none")
            .backend()
            .expect_err("unused")
            .to_string();
        assert!(refused.contains("TLS_CA_CERT"), "{refused}");
        assert!(refused.contains(&var_name("mail", "URL")), "{refused}");
    }

    #[test]
    fn a_bound_of_the_exchange_stands_under_the_whole_send_s() {
        const SERVER: [(&str, &str); 2] =
            [("FROM", "no-reply@acme.test"), ("URL", "smtps://mail.test")];
        let defaults = read(&SERVER).expect("the defaults stand");
        assert_eq!(defaults.connect_timeout, Duration::from_secs(5));
        assert_eq!(defaults.command_timeout, Duration::from_secs(10));
        for key in ["CONNECT_TIMEOUT_SECS", "COMMAND_TIMEOUT_SECS"] {
            for value in ["15", "16"] {
                let refused = read(&[SERVER[0], SERVER[1], (key, value)]).expect_err(value);
                for named in [key, "SEND_TIMEOUT_SECS"] {
                    assert!(refused.contains(&var_name("mail", named)), "{refused}");
                }
            }
            read(&[SERVER[0], SERVER[1], (key, "14")]).expect("under it");
        }
        let built = MailConfig {
            url: "smtps://mail.test".into(),
            command_timeout: Duration::from_secs(20),
            ..MailConfig::default()
        };
        built.backend().expect_err("past the send's");
    }

    #[test]
    fn an_smtp_setting_beside_memory_is_refused_in_every_profile() {
        let authority = nest_rs_testing::TestAuthority::new();
        let client = authority.client("mailer");
        let settings: [&[(&str, &str)]; 6] = [
            &[("USERNAME", "s3cr3t"), ("PASSWORD", "s3cr3t")],
            &[("TLS_CA_CERT", authority.pem())],
            &[("TLS_CERT", &client.cert), ("TLS_KEY", &client.key)],
            &[("MAX_CONNECTIONS", "3")],
            &[("CONNECT_TIMEOUT_SECS", "3")],
            &[("COMMAND_TIMEOUT_SECS", "3")],
        ];
        for profile in ["development", "test"] {
            under(Some(profile), || {
                for set in settings {
                    let mut vars = vec![("FROM", "no-reply@acme.test"), ("URL", "memory:///")];
                    vars.extend(set);
                    let first = set[0].0;
                    let refused = read(&vars).expect_err(first);
                    assert!(refused.contains("is set beside `memory:///`"), "{refused}");
                    assert!(refused.contains(&var_name("mail", first)), "{refused}");
                    for marked in ["s3cr3t", "-----BEGIN"] {
                        assert!(!refused.contains(marked), "{refused}");
                    }
                }
            });
        }
    }

    #[test]
    fn the_pool_holds_one_connection_to_a_hundred() {
        let from = ("FROM", "no-reply@acme.test");
        assert_eq!(read(&[from]).expect("the default").max_connections, 5);
        for held in ["1", "100"] {
            read(&[from, ("MAX_CONNECTIONS", held)]).expect(held);
        }
        for refused in ["0", "101"] {
            read(&[from, ("MAX_CONNECTIONS", refused)]).expect_err(refused);
        }
    }

    #[test]
    fn the_send_is_held_to_five_minutes() {
        let from = ("FROM", "no-reply@acme.test");
        assert_eq!(
            read(&[from]).expect("the default").send_timeout,
            Duration::from_secs(15)
        );
        read(&[from, ("SEND_TIMEOUT_SECS", "300")]).expect("five minutes");
        for refused in ["0", "301"] {
            read(&[from, ("SEND_TIMEOUT_SECS", refused)]).expect_err(refused);
        }
    }

    #[test]
    fn debug_prints_no_address_and_no_credential() {
        let config = MailConfig {
            url: "smtps://ada:s3cr3t@mail.test".into(),
            username: Secret::new("s3cr3t".into()),
            password: Secret::new("s3cr3t".into()),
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
