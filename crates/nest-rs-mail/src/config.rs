use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use lettre::transport::smtp::extension::ClientId;
use nest_rs_config::{
    Bound, BoundedSetting, ClientTls, Config, ConfigError, ConfigField as _, ConfigService,
    CountBounds, DurationBounds, Environment, Field, Floor, Setting, TlsSetting, config,
    endpoint_shown,
};
use nest_rs_core::Secret;
use url::Host;

use crate::backend::{Backend, Security};
use crate::mailbox::host;
use crate::{MailDkim, MailOAuth, MailRedirect, Mailbox, headers};

const DEFAULT_MAX_CONNECTIONS: u32 = 5;
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 10;
const DEFAULT_SEND_TIMEOUT_SECS: u64 = 15;

/// Why a bound of the SMTP exchange is held to the whole send's longest.
const WITHIN_A_SEND: Bound = Bound::new(5 * 60, "the whole send waits no longer");

/// How mail is sent, read from the `<PREFIX>_MAIL__*` keys: [`url`](Self::url)
/// names the mail server, and [`from`](Self::from) who sends. A named mailer's are
/// under its instance's name, `<PREFIX>_MAIL__NEWSLETTER__*`.
///
/// `Default` names neither, since both are the deployment's: a boot reading no
/// sender is refused, and so is one naming no server, but where the app or a test
/// binds a transport of its own. Beside such a transport nothing the mailer opens reads
/// what a mail server alone needs, and the boot names each such setting left set.
#[config(namespace = "mail", from_env = "manual")]
#[derive(Clone)]
pub struct MailConfig {
    /// What sends. `smtps://<host>` speaks TLS from its first byte, on port 465
    /// unless the URL names one; `smtp://<host>` requires STARTTLS, on 587;
    /// `smtp://<host>?tls=none` is in plaintext, said at `warn` in a deployment
    /// whose server is off the loopback. The certificate and its host are always
    /// verified. In a declared development or test profile alone, `file:///` keeps each
    /// mail in `target/mail/`, or in the folder it names, for a browser to show, and
    /// `memory:///` keeps none. Blank is unset.
    pub url: String,
    /// Who a mail is from when it names no sender of its own, `ada@acme.test` or
    /// `Acme <no-reply@acme.test>`.
    pub from: Option<Mailbox>,
    /// Who the app says it is to the mail server in EHLO, a DNS name or an IP
    /// address, an IPv6 one in brackets: [`from`](Self::from)'s domain where unset,
    /// whatever sender a mail names. Read from `<PREFIX>_MAIL__HOSTNAME`.
    pub hostname: Option<String>,
    /// Where a mail its server could not deliver is returned to, in place of the
    /// mail's sender; no header shows it, and a name beside the address is said
    /// nowhere. Read from `<PREFIX>_MAIL__RETURN_PATH`.
    pub return_path: Option<Mailbox>,
    /// Where the answers to a mail naming no reply address go, in place of its sender.
    /// Read from `<PREFIX>_MAIL__REPLY_TO`.
    pub reply_to: Option<Mailbox>,
    /// The headers each mail leaves with, unless it writes its own: `X-PM-Tag`, or
    /// whatever its provider reads. Read from `<PREFIX>_MAIL__HEADERS`, a JSON object of
    /// strings.
    pub headers: BTreeMap<String, String>,
    /// Who the mails really go to: one address in place of all their recipients, or
    /// `none` for the recipients themselves. A staging deployment says one of the two,
    /// and a production profile, an undeclared one included, refuses an address. By
    /// SMTP the headers still show who a mail was written to. Read from
    /// `<PREFIX>_MAIL__REDIRECT_TO`.
    pub redirect_to: MailRedirect,
    /// The mailer whose server takes a mail this one's could not, or refused for now:
    /// its instance's name, `backup` for `MailModule<Backup>`, or `default`. The mail
    /// keeps this mailer's sender and Message-ID, and all are asked within one
    /// [`send_timeout`](Self::send_timeout). Read from `<PREFIX>_MAIL__FALLBACK`.
    pub fallback: Option<String>,
    /// The user the server is signed in to as: with [`password`](Self::password), or
    /// with a token, [`oauth`](Self::oauth)'s or the one a
    /// [`MailTokenSource`](crate::MailTokenSource) of the app answers. Blank signs in
    /// to none.
    pub username: Secret<String>,
    /// The password [`username`](Self::username) signs in with, by AUTH PLAIN or LOGIN.
    pub password: Secret<String>,
    /// Where the token [`username`](Self::username) signs in with is asked for, read
    /// from `<PREFIX>_MAIL__OAUTH_*`, with the feature `oauth-client` of `nest-rs`.
    pub oauth: MailOAuth,
    /// The authorities the server's certificate must chain to, in place of the
    /// system's, and the certificate presented to it, read from
    /// `<PREFIX>_MAIL__TLS_CA_CERT`, `TLS_CERT` and `TLS_KEY`.
    pub tls: ClientTls,
    /// The keys the mails sent by SMTP are signed with, read from
    /// `<PREFIX>_MAIL__DKIM_*`; none signs nothing. A mail whose sender stands outside
    /// their domain is refused where a server that signs may take it: the mailer's own, or
    /// one its [`fallback`](Self::fallback) leads to.
    pub dkim: MailDkim,
    /// The most connections open to the server at once, reused from mail to mail.
    /// The queue sends one mail fewer at once, keeping a connection for a mail
    /// somebody waits for. With one connection, that mail waits behind the queue's, so
    /// an app that sends mails and drains the queue too keeps two or more. A mail with
    /// no connection left waits for one within its own bound:
    /// [`send_timeout`](Self::send_timeout), or a queued mail's ten minutes. Read from
    /// `<PREFIX>_MAIL__MAX_CONNECTIONS`, from 1 to 100; defaults to 5.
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
            .field("hostname", &self.hostname)
            .field("return_path", &self.return_path)
            .field("reply_to", &self.reply_to)
            .field("headers", &self.headers.keys())
            .field("redirect_to", &self.redirect_to)
            .field("fallback", &self.fallback)
            .field("username", &self.username)
            .field("password", &self.password)
            .field("oauth", &self.oauth)
            .field("tls", &self.tls)
            .field("dkim", &self.dkim)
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
            hostname: None,
            return_path: None,
            reply_to: None,
            headers: BTreeMap::new(),
            redirect_to: MailRedirect::default(),
            fallback: None,
            username: Secret::new(String::new()),
            password: Secret::new(String::new()),
            oauth: MailOAuth::default(),
            tls: ClientTls::default(),
            dkim: MailDkim::default(),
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
            Backend::parse(&set.value).map_err(|why| set.refuse(why.reason(env)))?;
        }
        let url = url.map_or(base.url, |set| set.value);
        if matches!(Backend::parse(&url), Ok(Backend::Memory | Backend::File(_))) {
            refuse_smtp_settings(env)?;
        }
        let username = env.setting(Self::USERNAME.key())?;
        let password = env.setting(Self::PASSWORD.key())?;
        refuse_half_a_credential(env, username.as_ref(), password.as_ref(), &base.password)?;
        let resolved = Self {
            url,
            from: resolve_mailbox(env, Self::FROM, base.from)?,
            hostname: env
                .setting(Self::HOSTNAME.key())?
                .map(|set| set.value)
                .or(base.hostname),
            return_path: resolve_mailbox(env, Self::RETURN_PATH, base.return_path)?,
            reply_to: resolve_mailbox(env, Self::REPLY_TO, base.reply_to)?,
            headers: env.json(Self::HEADERS.key())?.unwrap_or(base.headers),
            redirect_to: MailRedirect::overlay(env, Self::REDIRECT_TO.key(), base.redirect_to)?,
            fallback: env
                .setting(Self::FALLBACK.key())?
                .map(|set| set.value)
                .or(base.fallback),
            username: resolve_credential(username, base.username)?,
            password: resolve_credential(password, base.password)?,
            oauth: MailOAuth::overlay(env, "OAUTH", base.oauth)?,
            tls: ClientTls::overlay(env, "TLS", base.tls)?,
            dkim: MailDkim::overlay(env, "DKIM", base.dkim)?,
            max_connections: Self::MAX_CONNECTIONS.read(env, base.max_connections)?,
            connect_timeout: Self::CONNECT_TIMEOUT.read(env, base.connect_timeout)?,
            command_timeout: Self::COMMAND_TIMEOUT.read(env, base.command_timeout)?,
            send_timeout: Self::SEND_TIMEOUT.read(env, base.send_timeout)?,
        };
        resolved.checked(env)?;
        resolved.sender(env)?;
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
    /// [`hostname`](Self::hostname)'s key and path.
    pub const HOSTNAME: Field = Field::new("HOSTNAME", "MailConfig::hostname");
    /// [`return_path`](Self::return_path)'s key and path.
    pub const RETURN_PATH: Field = Field::new("RETURN_PATH", "MailConfig::return_path");
    /// [`reply_to`](Self::reply_to)'s key and path.
    pub const REPLY_TO: Field = Field::new("REPLY_TO", "MailConfig::reply_to");
    /// [`headers`](Self::headers)'s key and path.
    pub const HEADERS: Field = Field::new("HEADERS", "MailConfig::headers");
    /// [`redirect_to`](Self::redirect_to)'s key and path.
    pub const REDIRECT_TO: Field = Field::new("REDIRECT_TO", "MailConfig::redirect_to");
    /// [`fallback`](Self::fallback)'s key and path.
    pub const FALLBACK: Field = Field::new("FALLBACK", "MailConfig::fallback");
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
    pub(crate) fn sender(&self, env: &ConfigService) -> nest_rs_config::Result<&Mailbox> {
        self.from.as_ref().ok_or_else(|| {
            ConfigError::unset(
                env.namespace(),
                Self::FROM.key(),
                "a mail names who sends it",
            )
        })
    }

    /// The name said to the server in EHLO.
    pub(crate) fn hello(&self, env: &ConfigService) -> nest_rs_config::Result<ClientId> {
        let Some(hostname) = &self.hostname else {
            return Ok(ClientId::Domain(self.sender(env)?.domain().to_owned()));
        };
        match host(hostname) {
            Some(Host::Domain(name)) => Ok(ClientId::Domain(name)),
            Some(Host::Ipv4(address)) => Ok(ClientId::Ipv4(address)),
            Some(Host::Ipv6(address)) => Ok(ClientId::Ipv6(address)),
            None => Err(ConfigError::parse(
                env.var_name(Self::HOSTNAME.key()),
                "is no name a mail server is told: write a DNS name, or an IP address, an IPv6 \
                 one in brackets",
            )),
        }
    }

    /// The transport this config names, once every refusal the read makes holds
    /// for one built in code too.
    pub(crate) fn backend(&self, env: &ConfigService) -> nest_rs_config::Result<Backend> {
        Self::MAX_CONNECTIONS.check(env.namespace(), self.max_connections)?;
        Self::CONNECT_TIMEOUT.check(env.namespace(), self.connect_timeout)?;
        Self::COMMAND_TIMEOUT.check(env.namespace(), self.command_timeout)?;
        self.checked(env)?.ok_or_else(|| {
            ConfigError::unset(
                env.namespace(),
                Self::URL.key(),
                "a mail leaves through the server it names, or `file:///` in development",
            )
        })
    }

    /// What the settings refuse of one another, wherever each was set, and the
    /// transport they name, if any.
    fn checked(&self, env: &ConfigService) -> nest_rs_config::Result<Option<Backend>> {
        self.tls.check(env)?;
        headers::check_added(&self.headers).map_err(|why| {
            ConfigError::parse(env.var_name(Self::HEADERS.key()), format!("a header {why}"))
        })?;
        let backend = (!self.url.trim().is_empty())
            .then(|| Backend::parse(&self.url))
            .transpose()
            .map_err(|why| ConfigError::parse(env.var_name(Self::URL.key()), why.reason(env)))?;
        let Some(backend) = backend else {
            return Ok(None);
        };
        match &backend {
            Backend::Memory => refuse_deployed(env, "memory, which accepts every mail")?,
            Backend::File(_) => refuse_deployed(env, "a folder, which keeps every mail")?,
            Backend::Smtp(server) => {
                if server.security == Security::Plaintext {
                    self.tls
                        .refuse_beside_plaintext(env, &env.var_name(Self::URL.key()))?;
                }
                self.refuse_past_the_send(env, Self::CONNECT_TIMEOUT, self.connect_timeout)?;
                self.refuse_past_the_send(env, Self::COMMAND_TIMEOUT, self.command_timeout)?;
                self.hello(env)?;
            }
        }
        Ok(Some(backend))
    }

    /// Each setting a mail server alone reads, by its key, and whether this config holds
    /// it, two bounds aside.
    fn server_settings(&self) -> [(&'static str, bool); 16] {
        let Self {
            oauth, tls, dkim, ..
        } = self;
        let is_set = |text: &str| !text.trim().is_empty();
        let material = |setting: TlsSetting| (setting.key(), tls.holds(setting));
        [
            (Self::HOSTNAME.key(), self.hostname.is_some()),
            (Self::USERNAME.key(), held(&self.username)),
            (Self::PASSWORD.key(), held(&self.password)),
            (MailOAuth::TOKEN_URL, is_set(&oauth.token_url)),
            (MailOAuth::CLIENT_ID, is_set(&oauth.client_id)),
            (MailOAuth::CLIENT_SECRET, held(&oauth.client_secret)),
            (MailOAuth::SCOPES, !oauth.scopes.is_empty()),
            (MailOAuth::REFRESH_TOKEN, held(&oauth.refresh_token)),
            material(TlsSetting::Authorities),
            material(TlsSetting::Certificate),
            material(TlsSetting::Key),
            (MailDkim::SELECTOR, is_set(&dkim.selector)),
            (MailDkim::KEY, held(&dkim.key)),
            (MailDkim::DOMAIN, is_set(&dkim.domain)),
            (MailDkim::SECOND_SELECTOR, is_set(&dkim.second_selector)),
            (MailDkim::SECOND_KEY, held(&dkim.second_key)),
        ]
    }

    /// The variable of each setting nothing reads where the mailer sends by a transport of
    /// the app's own, set in code included; the DKIM keys still count where a server that
    /// `signs` may take its mails.
    pub(crate) fn unread(
        &self,
        env: &ConfigService,
        signs: bool,
    ) -> nest_rs_config::Result<Vec<String>> {
        let url = (Self::URL.key(), !self.url.trim().is_empty());
        let mut unread: Vec<_> = std::iter::once(url)
            .chain(self.server_settings())
            .filter(|(key, held)| *held && !(signs && key.starts_with("DKIM_")))
            .map(|(key, _)| env.var_name(key))
            .collect();
        let default = Self::default();
        let connect = (self.connect_timeout, default.connect_timeout);
        let command = (self.command_timeout, default.command_timeout);
        for (bound, (value, default)) in [
            (Self::CONNECT_TIMEOUT, connect),
            (Self::COMMAND_TIMEOUT, command),
        ] {
            if value != default || is_set_in(env, bound)? {
                unread.push(bound.var(env.namespace()));
            }
        }
        Ok(unread)
    }

    /// Refuse a bound of the exchange the whole send's would always meet first.
    fn refuse_past_the_send(
        &self,
        env: &ConfigService,
        setting: BoundedSetting<Duration>,
        value: Duration,
    ) -> nest_rs_config::Result<()> {
        if value < self.send_timeout {
            return Ok(());
        }
        Err(ConfigError::parse(
            setting.var_or_field(env.namespace()),
            format!(
                "is {value:?}, at or past the {:?} of {}, which cuts the whole send first: lower \
                 it, or raise the other",
                self.send_timeout,
                Self::SEND_TIMEOUT.var_or_field(env.namespace()),
            ),
        ))
    }
}

/// Whether `credential` holds one: blank is unset.
pub(crate) fn held(credential: &Secret<String>) -> bool {
    !credential.expose_secret().trim().is_empty()
}

/// Refuse a password the environment set without its user, and a user it set over the
/// `pinned` password of another: the environment replaces the pair whole or not at all.
fn refuse_half_a_credential(
    env: &ConfigService,
    username: Option<&Setting>,
    password: Option<&Setting>,
    pinned: &Secret<String>,
) -> nest_rs_config::Result<()> {
    let (set, other) = match (username, password) {
        (Some(set), None) if held(pinned) => (set, MailConfig::PASSWORD),
        (None, Some(set)) => (set, MailConfig::USERNAME),
        _ => return Ok(()),
    };
    Err(ConfigError::unset(
        env.namespace(),
        other.key(),
        format!("{} is set: set both, or neither", set.var()),
    ))
}

/// The address the environment sets for `field`, refused where it is none, or
/// `base` when unset.
fn resolve_mailbox(
    env: &ConfigService,
    field: Field,
    base: Option<Mailbox>,
) -> nest_rs_config::Result<Option<Mailbox>> {
    let Some(set) = env.setting(field.key())? else {
        return Ok(base);
    };
    let read = set.value.parse::<Mailbox>();
    Ok(Some(read.map_err(|refused| set.refuse(refused.reason()))?))
}

/// The text the environment sets under `key`, blank counting as unset, or `base`.
pub(crate) fn resolve_text(
    env: &ConfigService,
    key: &str,
    base: String,
) -> nest_rs_config::Result<String> {
    let set = env.setting(key)?;
    let set = set.filter(|set| !set.value.trim().is_empty());
    Ok(set.map_or(base, |set| set.value))
}

/// The resolved credential: the setting's, refusing a blank one under the
/// spelling that set it, or `base` when unset.
pub(crate) fn resolve_credential(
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

/// Each setting refused beside a URL that sends nothing, two bounds aside.
fn smtp_keys() -> impl Iterator<Item = &'static str> {
    let of_a_server = MailConfig::default().server_settings();
    of_a_server.into_iter().map(|(key, _)| key).chain([
        MailConfig::FALLBACK.key(),
        MailConfig::MAX_CONNECTIONS.field().key(),
    ])
}

/// Whether the environment sets `bound`, to its default included.
fn is_set_in(env: &ConfigService, bound: BoundedSetting<Duration>) -> nest_rs_config::Result<bool> {
    // Over no base, what is read is what the environment set.
    let set = BoundedSetting::<Option<Duration>>::new(bound.bounds(), bound.field());
    Ok(set.read(env, None)?.is_some())
}

/// Refuse a setting of a mail server the environment set beside a URL that names none,
/// naming the first one set.
fn refuse_smtp_settings(env: &ConfigService) -> nest_rs_config::Result<()> {
    const UNREAD: &str = "is set beside a URL that sends nothing and reads none of it: unset it, \
                          or name the mail server";
    for key in smtp_keys() {
        if let Some(set) = env.setting(key)? {
            return Err(set.refuse(UNREAD));
        }
    }
    for bound in [MailConfig::CONNECT_TIMEOUT, MailConfig::COMMAND_TIMEOUT] {
        if is_set_in(env, bound)? {
            return Err(ConfigError::parse(bound.var(env.namespace()), UNREAD));
        }
    }
    Ok(())
}

/// Refuse a transport that sends nothing outside a declared development or test
/// profile: the app would answer that a mail left.
fn refuse_deployed(env: &ConfigService, named: &str) -> nest_rs_config::Result<()> {
    let environment = Environment::from_env();
    if !environment.is_deployed() {
        return Ok(());
    }
    Err(ConfigError::parse(
        env.var_name(MailConfig::URL.key()),
        format!(
            "names {named} and sends none — refused in a {} profile, and in one {} does not \
             declare: name the mail server, `smtps://<host>` or `smtp://<host>`",
            environment.as_str(),
            Environment::var_name(),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use nest_rs_config::{Material, TlsIdentity, var_name};

    use super::*;

    fn env() -> ConfigService {
        ConfigService::for_namespace("mail")
    }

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
    fn a_url_that_sends_nothing_is_refused_wherever_somebody_awaits_a_mail() {
        for url in ["memory:///", "file:///srv/mails"] {
            let set = [("FROM", "no-reply@acme.test"), ("URL", url)];
            let built = MailConfig {
                url: url.into(),
                ..MailConfig::default()
            };
            for profile in ["development", "test"] {
                under(Some(profile), || {
                    read(&set).expect(profile);
                    assert_eq!(built.backend(&env()).ok(), Backend::parse(url).ok());
                });
            }
            for profile in [Some("production"), Some("staging"), None] {
                under(profile, || {
                    for refused in [
                        read(&set).expect_err("sends nothing"),
                        built
                            .backend(&env())
                            .expect_err("sends nothing")
                            .to_string(),
                    ] {
                        assert!(refused.contains(&var_name("mail", "URL")), "{refused}");
                        assert!(refused.contains("sends none"), "{refused}");
                    }
                });
            }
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
        let refused = read(&[FROM, ("PASSWORD", "s3cr3t")]).expect_err("no user");
        for key in ["PASSWORD", "USERNAME"] {
            assert!(refused.contains(&var_name("mail", key)), "{refused}");
        }
        assert!(!refused.contains("s3cr3t"), "{refused}");
        // A token may yet sign a user in, but never with another's password beside.
        read(&[FROM, ("USERNAME", "ada")]).expect("a user alone");
        let pinned = MailConfig {
            username: "ada".into(),
            password: "s3cr3t".into(),
            ..MailConfig::default()
        };
        let set = ConfigService::with_vars("mail", [FROM, ("USERNAME", "eve")]);
        let refused = MailConfig::from_env(&set, pinned).expect_err("ada's password");
        let refused = refused.to_string();
        for key in ["PASSWORD", "USERNAME"] {
            assert!(refused.contains(&var_name("mail", key)), "{refused}");
        }
        let refused =
            read(&[FROM, ("USERNAME", "ada"), ("PASSWORD", " ")]).expect_err("a blank one");
        assert!(refused.contains(&var_name("mail", "PASSWORD")), "{refused}");
        assert!(refused.contains("is blank"), "{refused}");
        read(&[FROM, ("USERNAME", "ada"), ("PASSWORD", "s3cr3t")]).expect("both");
    }

    #[test]
    fn tls_material_beside_a_plaintext_url_is_refused() {
        let tls = nest_rs_testing::TestAuthority::new().client_tls();
        let config = |url: &str| MailConfig {
            url: url.into(),
            from: "no-reply@acme.test".parse().ok(),
            tls: tls.clone(),
            ..MailConfig::default()
        };
        config("smtps://mail.test")
            .backend(&env())
            .expect("verified");
        let refused = config("smtp://mail.test?tls=none")
            .backend(&env())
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
        built.backend(&env()).expect_err("past the send's");
    }

    #[test]
    fn an_smtp_setting_beside_memory_is_refused_in_every_profile() {
        for profile in ["development", "test"] {
            under(Some(profile), || {
                let texts = smtp_keys().map(|key| (key, "s3cr3t"));
                let bounds = [("CONNECT_TIMEOUT_SECS", "3"), ("COMMAND_TIMEOUT_SECS", "3")];
                for (key, value) in texts.chain(bounds) {
                    let memory = [("FROM", "no-reply@acme.test"), ("URL", "memory:///")];
                    let refused = read(&[memory[0], memory[1], (key, value)]).expect_err(key);
                    assert!(refused.contains("is set beside a URL"), "{refused}");
                    assert!(refused.contains(&var_name("mail", key)), "{refused}");
                    assert!(!refused.contains("s3cr3t"), "{refused}");
                }
            });
        }
    }

    #[test]
    fn each_setting_of_a_mail_server_is_named_where_no_server_reads_it() {
        const SERVER: [&str; 14] = [
            "URL",
            "HOSTNAME",
            "USERNAME",
            "PASSWORD",
            "OAUTH_TOKEN_URL",
            "OAUTH_CLIENT_ID",
            "OAUTH_CLIENT_SECRET",
            "OAUTH_SCOPES",
            "OAUTH_REFRESH_TOKEN",
            "TLS_CA_CERT",
            "TLS_CERT",
            "TLS_KEY",
            "CONNECT_TIMEOUT_SECS",
            "COMMAND_TIMEOUT_SECS",
        ];
        const DKIM: [&str; 5] = [
            "DKIM_SELECTOR",
            "DKIM_KEY",
            "DKIM_DOMAIN",
            "DKIM_SECOND_SELECTOR",
            "DKIM_SECOND_KEY",
        ];
        let authority = nest_rs_testing::TestAuthority::new();
        let presented = authority.client("mail");
        let secret = || Secret::new("s3cr3t".to_owned());
        let config = MailConfig {
            url: "smtps://mail.test".into(),
            from: "no-reply@acme.test".parse().ok(),
            hostname: Some("app.acme.test".into()),
            return_path: "bounces@acme.test".parse().ok(),
            reply_to: "help@acme.test".parse().ok(),
            headers: BTreeMap::from([("X-Tag".to_owned(), "a".to_owned())]),
            redirect_to: MailRedirect::To("ops@acme.test".parse().expect("an address")),
            fallback: Some("backup".into()),
            username: secret(),
            password: secret(),
            oauth: MailOAuth {
                token_url: "https://acme.test/token".into(),
                client_id: "app".into(),
                client_secret: secret(),
                scopes: vec!["mail".into()],
                refresh_token: secret(),
            },
            tls: authority.client_tls().overlaid(
                None,
                Some(TlsIdentity::new(
                    Material::inline(presented.cert),
                    Material::inline(presented.key),
                )),
            ),
            dkim: MailDkim {
                selector: "s2026".into(),
                key: secret(),
                domain: "acme.test".into(),
                second_selector: "s2027".into(),
                second_key: secret(),
            },
            max_connections: 3,
            connect_timeout: Duration::from_secs(3),
            command_timeout: Duration::from_secs(3),
            send_timeout: Duration::from_secs(12),
        };
        let unread = |config: &MailConfig, signs| {
            let mut said = config.unread(&env(), signs).expect("readable");
            said.sort();
            said
        };
        let named = |keys: &[&str]| {
            let mut named: Vec<_> = keys.iter().map(|key| var_name("mail", key)).collect();
            named.sort();
            named
        };
        assert_eq!(unread(&config, true), named(&SERVER));
        assert_eq!(
            unread(&config, false),
            named(&[&SERVER[..], &DKIM].concat())
        );

        let blank = MailConfig {
            url: " ".into(),
            username: Secret::new(" ".to_owned()),
            dkim: MailDkim {
                selector: " ".into(),
                ..MailDkim::default()
            },
            ..MailConfig::default()
        };
        for unset in [MailConfig::default(), blank] {
            assert_eq!(unread(&unset, false), [""; 0]);
        }
        // Set to what it is by default, a bound is set all the same.
        let set = ConfigService::with_vars("mail", [("CONNECT_TIMEOUT_SECS", "5")]);
        let said = MailConfig::default().unread(&set, false).expect("readable");
        assert_eq!(said, named(&["CONNECT_TIMEOUT_SECS"]));
    }

    #[test]
    fn the_server_is_told_a_name_or_an_address_and_nothing_else() {
        const SERVER: [(&str, &str); 2] =
            [("FROM", "no-reply@acme.test"), ("URL", "smtps://mail.test")];
        let told = |config: &MailConfig| config.hello(&env()).expect("a name").to_string();
        assert_eq!(told(&read(&SERVER).expect("unset")), "acme.test");
        for (hostname, said) in [
            ("mail.acme.test", "mail.acme.test"),
            ("Mail-7d9f", "mail-7d9f"),
            ("caf\u{e9}.example", "xn--caf-dma.example"),
            ("192.0.2.7", "[192.0.2.7]"),
            ("[2001:db8::7]", "[IPv6:2001:db8::7]"),
        ] {
            let read = read(&[SERVER[0], SERVER[1], ("HOSTNAME", hostname)]).expect(hostname);
            assert_eq!(told(&read), said);
        }
        // The environment's empty variable is unset, as every other is.
        let built = MailConfig {
            url: "smtps://mail.test".into(),
            from: "no-reply@acme.test".parse().ok(),
            hostname: Some(String::new()),
            ..MailConfig::default()
        };
        built.backend(&env()).expect_err("an empty one");
        let (label, whole) = ("a".repeat(64) + ".test", vec!["a".repeat(63); 4].join("."));
        for hostname in [
            " ",
            "2001:db8::7",
            "a%2Eb",
            "a\r\nQUIT",
            "$(POD_NAME)",
            "mail..acme.test",
            "mail.acme.test.",
            "-mail.acme.test",
            &label,
            &whole,
        ] {
            let built = MailConfig {
                hostname: Some(hostname.into()),
                ..built.clone()
            };
            for refused in [
                read(&[SERVER[0], SERVER[1], ("HOSTNAME", hostname)]).expect_err(hostname),
                built.backend(&env()).expect_err(hostname).to_string(),
            ] {
                assert_eq!(
                    refused,
                    format!(
                        "invalid value for {}: is no name a mail server is told: write a DNS \
                         name, or an IP address, an IPv6 one in brackets",
                        var_name("mail", "HOSTNAME")
                    )
                );
            }
        }
    }

    #[test]
    fn a_bounce_and_an_answer_go_to_an_address_every_transport_reads() {
        let from = ("FROM", "no-reply@acme.test");
        let bounced = ("RETURN_PATH", "bounces@acme.test");
        let answered = ("REPLY_TO", "Help <help@acme.test>");
        under(Some("test"), || {
            for set in [
                &[from, bounced, answered][..],
                &[from, bounced, answered, ("URL", "memory:///")],
            ] {
                let read = read(set).expect("two addresses");
                let address = read.return_path.as_ref().map(Mailbox::address);
                assert_eq!(address, Some("bounces@acme.test"));
                let address = read.reply_to.as_ref().map(Mailbox::address);
                assert_eq!(address, Some("help@acme.test"));
            }
        });
        for key in ["RETURN_PATH", "REPLY_TO"] {
            let refused = read(&[from, (key, "s3cr3t")]).expect_err("no address");
            assert!(refused.contains(&var_name("mail", key)), "{refused}");
            assert!(!refused.contains("s3cr3t"), "{refused}");
        }
    }

    #[test]
    fn a_header_is_read_and_one_no_mail_adds_is_refused_without_being_quoted() {
        let from = ("FROM", "no-reply@acme.test");
        let config = read(&[from, ("HEADERS", r#"{"X-Stream":"receipts"}"#)]).expect("a header");
        assert_eq!(
            config.headers,
            BTreeMap::from([("X-Stream".into(), "receipts".into())])
        );
        for (refused, said) in [
            (
                r#"{"Bcc":"s3cr3t"}"#,
                "a header is written by the mail itself",
            ),
            (
                r#"{"References":"s3cr3t"}"#,
                "a header is written by `unsubscribe` or `in_reply_to` alone",
            ),
            (r#"{"s3cr3t:":"a"}"#, "a header is not named by 1 to 76"),
            (
                r#"{"X-A":"s3cr3t\nBcc: b@b.test"}"#,
                "a header holds a control character",
            ),
            (r#"{"X-A":["s3cr3t"]}"#, "invalid type"),
        ] {
            let printed = read(&[from, ("HEADERS", refused)]).expect_err(refused);
            assert!(printed.contains(&var_name("mail", "HEADERS")), "{printed}");
            assert!(printed.contains(said), "{printed}");
            assert!(!printed.contains("s3cr3t"), "{printed}");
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
            oauth: MailOAuth {
                token_url: "https://ada:s3cr3t@login.test/token".into(),
                client_secret: "s3cr3t".into(),
                refresh_token: "s3cr3t".into(),
                ..MailOAuth::default()
            },
            from: "Acme <no-reply@acme.test>".parse().ok(),
            reply_to: "Acme <help@acme.test>".parse().ok(),
            headers: BTreeMap::from([("X-Stream".into(), "s3cr3t".into())]),
            ..MailConfig::default()
        };
        let printed = format!("{config:?}");
        for marked in ["s3cr3t", "no-reply", "help", "acme", "Acme"] {
            assert!(!printed.contains(marked), "{printed}");
        }
        for shown in ["smtps://mail.test", "X-Stream"] {
            assert!(printed.contains(shown), "{printed}");
        }
    }
}
