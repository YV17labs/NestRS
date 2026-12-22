use std::time::Duration;

use nest_rs_config::__private::{RetiredKey, RetiredKeys, carries_userinfo};
use nest_rs_config::{
    Bound, BoundedSetting, ClientTls, Config, ConfigError, ConfigField, ConfigService,
    DurationBounds, Environment, Field, Floor, Namespaced, Setting, Surface, config,
    endpoint_shown,
};
use nest_rs_core::Secret;

use crate::address::{Address, aws_host};
use crate::backend::{Backend, Unopened};
use crate::credentials::StorageCredentials;

/// How long a call waits for the store's answer by default: under the authentication
/// guard's 18-second net and the HTTP edge's 20-second request timeout.
const DEFAULT_OPERATION_TIMEOUT_SECS: u64 = 15;

/// How long a transfer waits for its next bytes by default: the 30 seconds
/// object_store waits for a request by default.
const DEFAULT_READ_TIMEOUT_SECS: u64 = 30;

// The URL names the store whole now, its scheme picking the backend.
nest_rs_core::inventory::submit! {
    RetiredKeys::under("storage", &[RetiredKey::renamed("BUCKET", "URL")])
}

/// What the boot says when a deployment reaches its store over plain HTTP.
pub(crate) const PLAINTEXT_OPEN: &str = "the object store is reached over plain HTTP outside a \
     dev profile: its credentials and presigned URLs travel unencrypted";

/// The object store's configuration, read from the framework-namespaced
/// `<PREFIX>_STORAGE__*` keys: [`url`](Self::url) names the store, and its
/// scheme picks the backend — `s3` or `memory`.
///
/// `Default` is the production-safe value: no store named, no static
/// credential, AWS's own endpoint, and plain HTTP left to the profile, allowed
/// under a declared development or test profile alone. The store, its endpoint
/// and its pair are the deployment's, or the profile's `.env` file's, in every
/// profile. The S3 settings are read for an `s3://` store alone: set beside
/// `memory:///`, the boot refuses them.
///
/// An `s3://` store signs as [`credentials`](field@Self::credentials) says: by
/// default with [`access_key`](Self::access_key) and
/// [`secret_key`](Self::secret_key), both required, with
/// [`session_token`](Self::session_token) beside them for temporary ones; under
/// [`StorageCredentials::Chain`], with what the AWS default chain resolves from
/// the deployment, none of the three then set.
#[config(namespace = "storage", from_env = "manual")]
#[derive(Clone)]
pub struct StorageConfig {
    /// The store, whose scheme picks the backend: `s3://<bucket>[/<prefix>]`
    /// for AWS S3 or a server speaking its API, `memory:///` for one in this
    /// process — development and tests alone, since a restart loses it. A
    /// prefix confines every key under it.
    pub url: String,
    /// S3 only: an S3-compatible server's endpoint (`https://rustfs:9000`), free of
    /// userinfo, which every presigned URL would hand on; `None` ⇒ AWS's own.
    pub endpoint: Option<String>,
    /// S3 only: the region requests are signed for.
    #[validate(length(min = 1, message = "must not be empty"))]
    pub region: String,
    /// S3 only: `true` ⇒ path-style addressing (`endpoint/bucket/key`), which
    /// most S3-compatible servers require; `false` ⇒ virtual-hosted-style
    /// (`bucket.endpoint/key`), AWS's.
    pub force_path_style: bool,
    /// S3 only: what requests are signed with, read from
    /// `<PREFIX>_STORAGE__CREDENTIALS` — `static`, the default, for the pair
    /// below, or `chain` for what the AWS default chain resolves
    /// ([`StorageCredentials`]).
    pub credentials: StorageCredentials,
    /// S3 only: the access key id requests are signed with, set with
    /// [`secret_key`](Self::secret_key).
    pub access_key: Secret<String>,
    /// S3 only: the secret access key requests are signed with.
    pub secret_key: Secret<String>,
    /// S3 only: the session token of temporary static credentials, set beside
    /// [`access_key`](Self::access_key) and [`secret_key`](Self::secret_key)
    /// alone; blank is unset.
    pub session_token: Secret<String>,
    /// S3 only: allow reaching the endpoint over plain `http://`
    /// (`<PREFIX>_STORAGE__ALLOW_HTTP`). `Default` leaves it to the profile:
    /// allowed under a declared development or test profile alone. Opening it
    /// outside one, [`Surface::Open`] or `true` from the environment, is honoured
    /// and logged at `warn` where the store opens.
    pub allow_http: Surface,
    /// The most a call waits for the store's answer, every retry included,
    /// and the boot for its proof; a download's body is held by
    /// [`read_timeout`](Self::read_timeout) instead. Read from
    /// `<PREFIX>_STORAGE__OPERATION_TIMEOUT_SECS`, whole seconds from 1 to
    /// 3600, and in code anything above zero up to an hour; defaults to 15s.
    /// The boot refuses it at or past a net reaching the client.
    pub operation_timeout: Duration,
    /// The most a download waits for its next bytes while it is read: one that
    /// stalls longer is resumed from where it stopped, and fails naming this
    /// bound if the resumed body sends nothing within it. Read from
    /// `<PREFIX>_STORAGE__READ_TIMEOUT_SECS`, whole seconds from 1 to 3600, and in
    /// code anything above zero up to an hour; defaults to 30s.
    pub read_timeout: Duration,
    /// S3 only: what an `https://` endpoint's certificate must chain to — the
    /// system's authorities unless `<PREFIX>_STORAGE__TLS_CA_CERT` names others,
    /// which replace them. The certificate is verified either way, and its name
    /// checked against the endpoint's host. A client certificate
    /// (`<PREFIX>_STORAGE__TLS_CERT` and `TLS_KEY`) is refused: object_store
    /// cannot present one.
    pub tls: ClientTls,
}

impl std::fmt::Debug for StorageConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageConfig")
            .field("url", &endpoint_shown(&self.url))
            .field("endpoint", &self.endpoint.as_deref().map(endpoint_shown))
            .field("region", &self.region)
            .field("force_path_style", &self.force_path_style)
            .field("credentials", &self.credentials)
            .field("access_key", &self.access_key)
            .field("secret_key", &self.secret_key)
            .field("session_token", &self.session_token)
            .field("allow_http", &self.allow_http)
            .field("operation_timeout", &self.operation_timeout)
            .field("read_timeout", &self.read_timeout)
            .field("tls", &self.tls)
            .finish()
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            endpoint: None,
            region: "us-east-1".into(),
            force_path_style: true,
            credentials: StorageCredentials::Static,
            access_key: Secret::default(),
            secret_key: Secret::default(),
            session_token: Secret::default(),
            allow_http: Surface::ByProfile,
            operation_timeout: Duration::from_secs(DEFAULT_OPERATION_TIMEOUT_SECS),
            read_timeout: Duration::from_secs(DEFAULT_READ_TIMEOUT_SECS),
            tls: ClientTls::default(),
        }
    }
}

impl Config for StorageConfig {
    fn from_env(env: &ConfigService, base: Self) -> nest_rs_config::Result<Self> {
        let d = base;
        let url = env.setting(Self::URL.key())?;
        let backend = match &url {
            Some(setting) => Backend::parse(&setting.value).map_err(|why| setting.refuse(why)),
            None => Backend::parse(&d.url).map_err(|why| refuse_url(env, why)),
        }?;
        let url = url.map_or(d.url.clone(), |setting| setting.value);
        let operation_timeout = Self::OPERATION_TIMEOUT.read(env, d.operation_timeout)?;
        let read_timeout = Self::READ_TIMEOUT.read(env, d.read_timeout)?;
        if let Backend::Memory { .. } = backend {
            refuse_memory_deployed(env)?;
            refuse_s3_settings(env)?;
            return Ok(Self {
                url,
                operation_timeout,
                read_timeout,
                ..d
            });
        }
        let allow_http = Surface::overlay(env, Self::ALLOW_HTTP.key(), d.allow_http)?;
        let credentials = StorageCredentials::overlay(env, Self::CREDENTIALS.key(), d.credentials)?;
        let (access_key, secret_key, session_token) = match credentials {
            StorageCredentials::Chain => {
                refuse_beside_chain(env)?;
                (d.access_key, d.secret_key, d.session_token)
            }
            StorageCredentials::Static => {
                let access_key = env.setting(Self::ACCESS_KEY.key())?;
                let secret_key = env.setting(Self::SECRET_KEY.key())?;
                let session_token = env.setting(Self::SESSION_TOKEN.key())?;
                refuse_half_a_credential(
                    env,
                    &d,
                    access_key.as_ref(),
                    secret_key.as_ref(),
                    session_token.as_ref(),
                )?;
                // A pair the environment set is replaced whole: a token pinned in
                // code never signs beside it.
                let token_base = if access_key.is_some() {
                    Secret::default()
                } else {
                    d.session_token
                };
                (
                    resolve_credential(access_key, d.access_key)?,
                    resolve_credential(secret_key, d.secret_key)?,
                    resolve_credential(session_token, token_base)?,
                )
            }
        };
        let endpoint = resolve_endpoint(
            env,
            env.setting(Self::ENDPOINT.key())?,
            d.endpoint,
            allow_http.is_open(),
        )?;
        let tls = ClientTls::overlay(env, Self::TLS.key(), d.tls)?;
        refuse_tls(env, endpoint.as_deref(), &tls)?;
        let resolved = Self {
            url,
            tls,
            endpoint,
            region: env.get(Self::REGION.key())?.unwrap_or(d.region),
            credentials,
            access_key,
            secret_key,
            session_token,
            force_path_style: env.flag(Self::FORCE_PATH_STYLE.key(), d.force_path_style)?,
            allow_http,
            operation_timeout,
            read_timeout,
        };
        resolved.signed_with()?;
        if let Backend::S3 { bucket, .. } = &backend {
            resolved.address(bucket)?;
        }
        Ok(resolved)
    }
}

impl StorageConfig {
    // The overlay is written by hand, so each field is bound here as `#[config]`
    // binds it.

    /// [`url`](Self::url)'s key and path.
    pub const URL: Field = Field::new("URL", "StorageConfig::url");
    /// [`endpoint`](Self::endpoint)'s key and path.
    pub const ENDPOINT: Field = Field::new("ENDPOINT", "StorageConfig::endpoint");
    /// [`region`](Self::region)'s key and path.
    pub const REGION: Field = Field::new("REGION", "StorageConfig::region");
    /// [`force_path_style`](Self::force_path_style)'s key and path.
    pub const FORCE_PATH_STYLE: Field =
        Field::new("FORCE_PATH_STYLE", "StorageConfig::force_path_style");
    /// [`credentials`](field@Self::credentials)'s key and path.
    pub const CREDENTIALS: Field = Field::new("CREDENTIALS", "StorageConfig::credentials");
    /// [`access_key`](Self::access_key)'s key and path.
    pub const ACCESS_KEY: Field = Field::new("ACCESS_KEY", "StorageConfig::access_key");
    /// [`secret_key`](Self::secret_key)'s key and path.
    pub const SECRET_KEY: Field = Field::new("SECRET_KEY", "StorageConfig::secret_key");
    /// [`session_token`](Self::session_token)'s key and path.
    pub const SESSION_TOKEN: Field = Field::new("SESSION_TOKEN", "StorageConfig::session_token");
    /// [`allow_http`](Self::allow_http)'s key and path.
    pub const ALLOW_HTTP: Field = Field::new("ALLOW_HTTP", "StorageConfig::allow_http");
    /// [`tls`](Self::tls)'s key and path.
    pub const TLS: Field = Field::new("TLS", "StorageConfig::tls");

    /// One `warn` when a deployment reaches its store over plain HTTP: honoured,
    /// since the deployment chose it, and said, since its credentials and presigned
    /// URLs then cross the network in clear.
    pub(crate) fn warn_when_open(&self) {
        let Some(endpoint) = self.endpoint.as_deref().filter(|url| is_plaintext(url)) else {
            return;
        };
        if let Some(environment) = self.allow_http.opened_in_deployment() {
            tracing::warn!(
                target: crate::TARGET,
                environment = environment.as_str(),
                endpoint = %endpoint_shown(endpoint),
                "{PLAINTEXT_OPEN}",
            );
        }
    }

    /// The operation budget, bound to
    /// [`operation_timeout`](Self::operation_timeout) as `#[config(bounds = …)]`
    /// binds a field — the overlay here is written by hand.
    pub const OPERATION_TIMEOUT: BoundedSetting<Duration> = BoundedSetting::new(
        DurationBounds::secs(
            Floor::AboveZero("a zero budget gives up on every call before the store is asked"),
            Bound::new(
                60 * 60,
                "the budget bounds every call a caller waits on, and a store silent for an hour \
                 is gone rather than slow",
            ),
        ),
        Field::new("OPERATION_TIMEOUT", "StorageConfig::operation_timeout"),
    );

    /// The read bound, bound to [`read_timeout`](Self::read_timeout).
    pub const READ_TIMEOUT: BoundedSetting<Duration> = BoundedSetting::new(
        DurationBounds::secs(
            Floor::AboveZero("a zero bound cuts every transfer before its first bytes"),
            Bound::new(
                60 * 60,
                "a transfer that moved nothing for an hour is a dead connection, not a slow one",
            ),
        ),
        Field::new("READ_TIMEOUT", "StorageConfig::read_timeout"),
    );

    /// The store this config names, once every refusal the read makes holds
    /// for a config built in code too — what [`Storage::connect`] checks
    /// before anything is sent.
    ///
    /// [`Storage::connect`]: crate::Storage::connect
    pub(crate) fn backend(&self) -> nest_rs_config::Result<Backend> {
        let env = ConfigService::for_namespace(Self::NAMESPACE);
        let backend = Backend::parse(&self.url).map_err(|why| refuse_url(&env, why))?;
        for (setting, value) in [
            (Self::OPERATION_TIMEOUT, self.operation_timeout),
            (Self::READ_TIMEOUT, self.read_timeout),
        ] {
            setting.check(Self::NAMESPACE, value)?;
        }
        if let Backend::Memory { .. } = backend {
            refuse_memory_deployed(&env)?;
            return Ok(backend);
        }
        refuse_tls(&env, self.endpoint.as_deref(), &self.tls)?;
        self.signed_with()?;
        if let Backend::S3 { bucket, .. } = &backend {
            self.address(bucket)?;
        }
        Ok(backend)
    }

    /// What an `s3://` store signs with, as [`credentials`](field@Self::credentials)
    /// says: the static pair and its session token, refused naming the first
    /// half blank; or the AWS default chain, refused naming the first static
    /// credential set beside it.
    pub(crate) fn signed_with(&self) -> nest_rs_config::Result<SignedWith<'_>> {
        let (key, secret) = (&self.access_key, &self.secret_key);
        let token = Some(&self.session_token).filter(|token| held(token));
        match self.credentials {
            StorageCredentials::Static if held(key) && held(secret) => {
                Ok(SignedWith::Pair { key, secret, token })
            }
            StorageCredentials::Static => Err(ConfigError::unset(
                Self::NAMESPACE,
                if !held(key) {
                    Self::ACCESS_KEY.key()
                } else {
                    Self::SECRET_KEY.key()
                },
                pair_why(),
            )),
            StorageCredentials::Chain => {
                let set = [held(key), held(secret), token.is_some()];
                match STATIC_CREDENTIALS
                    .into_iter()
                    .zip(set)
                    .find(|(_, set)| *set)
                {
                    None => Ok(SignedWith::Chain),
                    Some((field, _)) => Err(ConfigError::parse(
                        field.var(Self::NAMESPACE),
                        beside_chain(
                            &Self::CREDENTIALS.var(Self::NAMESPACE),
                            &field.spellings_or_field(Self::NAMESPACE),
                        ),
                    )),
                }
            }
        }
    }

    /// The endpoint, when one is set: `None` reaches AWS's own.
    pub(crate) fn endpoint_set(&self) -> Option<&str> {
        self.endpoint
            .as_deref()
            .filter(|endpoint| !endpoint.trim().is_empty())
    }

    /// The address `bucket` is reached at, as object_store is handed it whole —
    /// the endpoint, or AWS's own built from the region — refused naming the
    /// setting whose part it cannot hold. An endpoint carrying userinfo is refused,
    /// since object_store signs a URL over the endpoint whole.
    pub(crate) fn address(&self, bucket: &str) -> nest_rs_config::Result<Address> {
        let endpoint = self.endpoint_set();
        let of_bucket = |why: String| {
            ConfigError::parse(
                Self::URL.var(Self::NAMESPACE),
                format!("names a bucket that builds the store's address, which {why}"),
            )
        };
        let Some(endpoint) = endpoint else {
            let host = aws_host("s3", &self.region);
            Address::on_host("https", &host, "")
                .map_err(|why| refuse_region("s3", &why, &Self::ENDPOINT.var(Self::NAMESPACE)))?;
            return if self.force_path_style {
                Address::on_host("https", &host, &format!("/{bucket}"))
            } else {
                Address::on_host("https", &format!("{bucket}.{host}"), "")
            }
            .map_err(of_bucket);
        };
        let base = Address::parse(endpoint)
            .map_err(|why| ConfigError::parse(Self::ENDPOINT.var(Self::NAMESPACE), why))?;
        if carries_userinfo(base.dialed()) {
            return Err(ConfigError::parse(
                Self::ENDPOINT.var(Self::NAMESPACE),
                "carries userinfo, which every presigned URL would hand the client it is given \
                 to — name the host alone",
            ));
        }
        if !self.force_path_style {
            return Ok(base);
        }
        Address::parse(&format!("{}/{bucket}", endpoint.trim_end_matches('/'))).map_err(of_bucket)
    }
}

/// Refuse a region AWS's `service` address cannot hold, `instead` naming the
/// variable that gives the address whole.
pub(crate) fn refuse_region(service: &str, why: &str, instead: &str) -> ConfigError {
    ConfigError::parse(
        StorageConfig::REGION.var(StorageConfig::NAMESPACE),
        format!(
            "builds https://{service}.<region>.amazonaws.com, which {why} — set the region AWS \
             names, or the address in {instead}"
        ),
    )
}

/// What an `s3://` store's requests are signed with, once
/// [`credentials`](field@StorageConfig::credentials) is read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SignedWith<'a> {
    /// `chain`: what the AWS default chain resolves from the deployment's
    /// variables, no static credential set.
    Chain,
    /// `static`: the pair, and its session token if any.
    Pair {
        key: &'a Secret<String>,
        secret: &'a Secret<String>,
        token: Option<&'a Secret<String>>,
    },
}

/// A URL that names no store, refused naming the variable, never quoting it.
fn refuse_url(env: &ConfigService, why: Unopened) -> ConfigError {
    ConfigError::parse(env.var_name(StorageConfig::URL.key()), why.to_string())
}

/// Refuse the in-process store outside a declared development or test
/// profile: it loses every object at a restart.
fn refuse_memory_deployed(env: &ConfigService) -> nest_rs_config::Result<()> {
    let deployed = Environment::from_env();
    if !deployed.is_deployed() {
        return Ok(());
    }
    Err(ConfigError::parse(
        env.var_name(StorageConfig::URL.key()),
        format!(
            "names memory, a store in this process that loses every object at a restart — \
             refused in a {} profile, and in one {} does not declare: name an s3:// store",
            deployed.as_str(),
            Environment::var_name(),
        ),
    ))
}

/// The settings an `s3://` store reads and the in-process one does not.
const S3_ONLY: [&str; 11] = [
    StorageConfig::ENDPOINT.key(),
    StorageConfig::REGION.key(),
    StorageConfig::FORCE_PATH_STYLE.key(),
    StorageConfig::CREDENTIALS.key(),
    StorageConfig::ACCESS_KEY.key(),
    StorageConfig::SECRET_KEY.key(),
    StorageConfig::SESSION_TOKEN.key(),
    StorageConfig::ALLOW_HTTP.key(),
    "TLS_CA_CERT",
    "TLS_CERT",
    "TLS_KEY",
];

/// Refuse an S3 setting the deployment set beside `memory:///`, which would
/// read none of it, naming the first one set.
fn refuse_s3_settings(env: &ConfigService) -> nest_rs_config::Result<()> {
    for key in S3_ONLY {
        if let Some(set) = env.setting(key)? {
            return Err(set.refuse(format!(
                "is set beside {}, which names memory, a store that reads no S3 setting — \
                 unset it, or name an s3:// store",
                env.var_name(StorageConfig::URL.key()),
            )));
        }
    }
    Ok(())
}

/// Refuse a plain-`http://` endpoint when plain HTTP is disallowed:
/// `object_store`'s `with_allow_http` gates transfers only, never presigning.
/// A blank endpoint is AWS's own.
fn resolve_endpoint(
    env: &ConfigService,
    setting: Option<Setting>,
    base: Option<String>,
    allow_http: bool,
) -> nest_rs_config::Result<Option<String>> {
    let allow_http_var = env.var_name(StorageConfig::ALLOW_HTTP.key());
    let reason = |endpoint: &str| {
        format!(
            "the plain-http endpoint {} is refused because {allow_http_var} is false, or unset \
             outside a declared development or test profile — credentials and presigned URLs \
             would travel unencrypted; use an https:// endpoint, or set {allow_http_var}=true to \
             opt in",
            endpoint_shown(endpoint)
        )
    };
    match setting {
        Some(setting) if setting.value.trim().is_empty() => Ok(None),
        Some(setting) if is_plaintext(&setting.value) && !allow_http => {
            Err(setting.refuse(reason(&setting.value)))
        }
        Some(setting) => Ok(Some(setting.value)),
        None => match base {
            Some(base) if is_plaintext(&base) && !allow_http => Err(ConfigError::parse(
                env.var_name(StorageConfig::ENDPOINT.key()),
                reason(&base),
            )),
            base => Ok(base.filter(|endpoint| !endpoint.trim().is_empty())),
        },
    }
}

/// Refuse a static credential the environment set beside
/// `CREDENTIALS=chain`, naming the first one set, blank or not: the chain signs
/// with no static credential, so the value would be ignored.
fn refuse_beside_chain(env: &ConfigService) -> nest_rs_config::Result<()> {
    for field in STATIC_CREDENTIALS {
        if let Some(set) = env.setting(field.key())? {
            return Err(set.refuse(beside_chain(
                &env.var_name(StorageConfig::CREDENTIALS.key()),
                "it",
            )));
        }
    }
    Ok(())
}

/// The static credentials, in the order a refusal beside the chain names them.
const STATIC_CREDENTIALS: [Field; 3] = [
    StorageConfig::ACCESS_KEY,
    StorageConfig::SECRET_KEY,
    StorageConfig::SESSION_TOKEN,
];

/// Why a static credential set beside the chain is refused, `unset` naming it.
fn beside_chain(credentials_var: &str, unset: &str) -> String {
    format!(
        "is set beside {credentials_var}={}, which signs with what the AWS default chain resolves \
         and with no static credential — unset {unset}, or set {credentials_var}={}",
        StorageCredentials::Chain.as_str(),
        StorageCredentials::Static.as_str(),
    )
}

/// Refuse a credential pair the environment set only half of, whatever supplies
/// the other half, and a session token it set without the pair: the
/// environment replaces the credentials whole or not at all.
fn refuse_half_a_credential(
    env: &ConfigService,
    base: &StorageConfig,
    access_key: Option<&Setting>,
    secret_key: Option<&Setting>,
    session_token: Option<&Setting>,
) -> nest_rs_config::Result<()> {
    let (set, other, other_value) = match (access_key, secret_key) {
        (Some(set), None) => (set, StorageConfig::SECRET_KEY.key(), &base.secret_key),
        (None, Some(set)) => (set, StorageConfig::ACCESS_KEY.key(), &base.access_key),
        (None, None) => return refuse_a_lone_token(env, base, session_token),
        (Some(_), Some(_)) => return Ok(()),
    };
    let (set_var, other_file_var) = (set.var(), env.var_name(&format!("{other}_FILE")));
    let message = if !held(other_value) {
        format!("is not set, nor is {other_file_var}, beside {set_var} — set both")
    } else {
        format!(
            "is not set, nor is {other_file_var}, beside {set_var}, so the other half of the pair \
             would be the value pinned in code — set {} too, so the pair is replaced whole rather \
             than mixed",
            env.spellings(other),
        )
    };
    Err(ConfigError::parse(env.var_name(other), message))
}

/// Refuse a session token the environment set without the pair, naming the
/// access key: it signs beside its pair, never beside one pinned in code.
fn refuse_a_lone_token(
    env: &ConfigService,
    base: &StorageConfig,
    session_token: Option<&Setting>,
) -> nest_rs_config::Result<()> {
    let Some(token) = session_token else {
        return Ok(());
    };
    let token_var = token.var();
    let why = if held(&base.access_key) && held(&base.secret_key) {
        format!(
            "{token_var} is set, so the token would sign beside the pair pinned in code — set {} \
             and {} too, so the credentials are replaced whole rather than mixed",
            env.spellings(StorageConfig::ACCESS_KEY.key()),
            env.spellings(StorageConfig::SECRET_KEY.key()),
        )
    } else {
        format!("{token_var} is set and a session token signs beside its pair: set all three")
    };
    Err(ConfigError::unset(
        StorageConfig::NAMESPACE,
        StorageConfig::ACCESS_KEY.key(),
        why,
    ))
}

/// The library the client reaches S3 through, as a refusal names it.
pub(crate) const OBJECT_STORE: &str = "object_store, the library storage reaches S3 through,";

/// Refuse TLS material the client cannot use: any beside a plain-http
/// endpoint, a client certificate object_store cannot present, and material no
/// handshake could use — at the read, and for a config built in code when the
/// client is opened.
fn refuse_tls(
    env: &ConfigService,
    endpoint: Option<&str>,
    tls: &ClientTls,
) -> nest_rs_config::Result<()> {
    if endpoint.is_some_and(is_plaintext) {
        tls.refuse_beside_plaintext(env, &env.var_name(StorageConfig::ENDPOINT.key()))?;
    }
    tls.refuse_identity(env, OBJECT_STORE)?;
    tls.check(env)
}

/// Whether `endpoint` addresses the store over unencrypted HTTP.
pub(crate) fn is_plaintext(endpoint: &str) -> bool {
    endpoint
        .trim_start()
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"))
}

/// Whether `credential` holds one: blank is unset.
fn held(credential: &Secret<String>) -> bool {
    !credential.expose_secret().trim().is_empty()
}

/// Why a blank half of the static pair is refused rather than completed.
fn pair_why() -> String {
    format!(
        "the pair is deployment data, which no default holds in any profile, and a config pinned \
         in code reads it from the deployment, not `.env` — a workload signing as its AWS role \
         sets {}={} instead",
        StorageConfig::CREDENTIALS.var(StorageConfig::NAMESPACE),
        StorageCredentials::Chain.as_str(),
    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::SecretFile;

    #[test]
    fn the_struct_default_names_nothing_and_leaves_plain_http_to_the_profile() {
        let d = StorageConfig::default();
        assert_eq!(d.allow_http, Surface::ByProfile);
        assert!(
            d.access_key.expose_secret().is_empty() && d.secret_key.expose_secret().is_empty(),
            "a pair anyone can read is no credential"
        );
        assert!(
            d.url.is_empty() && d.endpoint.is_none(),
            "a store and its pair are the profile file's, never the framework's"
        );
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn plain_http_by_profile_opens_under_development_and_test_alone() {
        figment::Jail::expect_with(|jail| {
            for (profile, open) in [
                ("development", true),
                ("test", true),
                ("staging", false),
                ("production", false),
                ("", false),
            ] {
                jail.set_env(Environment::var_name(), profile);
                assert_eq!(
                    StorageConfig::default().allow_http.is_open(),
                    open,
                    "{profile:?}"
                );
            }
            Ok(())
        });
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_pin_over_the_struct_default_takes_its_pair_from_the_deployment_in_every_profile() {
        let access_key = nest_rs_config::var_name("storage", "ACCESS_KEY");
        let chain = format!(
            "{}=chain",
            nest_rs_config::var_name("storage", "CREDENTIALS")
        );
        figment::Jail::expect_with(|jail| {
            for profile in ["development", "test", "production"] {
                jail.set_env(Environment::var_name(), profile);
                let read = StorageConfig::from_env(&unset(), s3())
                    .expect_err("no pair is no credential, never the chain")
                    .to_string();
                let built = s3()
                    .backend()
                    .expect_err("a config built in code alike")
                    .to_string();
                for refused in [read, built] {
                    assert!(
                        refused
                            .starts_with(&format!("invalid value for {access_key}: must be set"))
                            && refused.contains(&chain),
                        "{profile}: {refused}"
                    );
                }
            }
            Ok(())
        });
    }

    #[test]
    fn the_chain_signs_only_where_the_config_says_chain() {
        let said = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("CREDENTIALS", "chain")]),
            s3(),
        )
        .expect("chain with no static credential");
        assert_eq!(said.credentials, StorageCredentials::Chain);
        assert_eq!(said.signed_with().expect("chain"), SignedWith::Chain);
        let unsaid = StorageConfig::from_env(&unset(), s3())
            .expect_err("no pair and no chain")
            .to_string();
        assert!(
            unsaid.contains(&nest_rs_config::var_name("storage", "ACCESS_KEY")),
            "{unsaid}"
        );
        let pinned = StorageConfig {
            credentials: StorageCredentials::Chain,
            ..s3()
        };
        assert_eq!(pinned.signed_with().expect("chain"), SignedWith::Chain);
        assert!(pinned.backend().is_ok());
        assert_eq!(
            StorageConfig::from_env(&unset(), pinned)
                .expect("chain pinned in code")
                .credentials,
            StorageCredentials::Chain
        );
    }

    #[test]
    fn a_static_credential_beside_chain_is_refused_naming_what_is_set() {
        let credentials = nest_rs_config::var_name("storage", "CREDENTIALS");
        for key in ["ACCESS_KEY", "SECRET_KEY", "SESSION_TOKEN"] {
            let from_env = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [("CREDENTIALS", "chain"), (key, "s3cr3t")]),
                s3(),
            )
            .expect_err("a static credential beside the chain")
            .to_string();
            let mut pinned = StorageConfig {
                credentials: StorageCredentials::Chain,
                ..s3()
            };
            match key {
                "ACCESS_KEY" => pinned.access_key = "s3cr3t".into(),
                "SECRET_KEY" => pinned.secret_key = "s3cr3t".into(),
                _ => pinned.session_token = "s3cr3t".into(),
            }
            let read = StorageConfig::from_env(&unset(), pinned.clone())
                .expect_err("pinned beside the chain")
                .to_string();
            let built = pinned
                .backend()
                .expect_err("pinned beside the chain, in code")
                .to_string();
            for refused in [from_env, read, built] {
                assert!(
                    refused.starts_with(&format!(
                        "invalid value for {}",
                        nest_rs_config::var_name("storage", key)
                    )) && refused.contains(&format!("{credentials}=chain")),
                    "{key}: {refused}"
                );
                assert!(!refused.contains("s3cr3t"), "{refused}");
            }
        }
    }

    #[test]
    fn a_credentials_word_that_is_neither_is_refused_naming_its_variable() {
        for word in ["Chain", "aws", " "] {
            let refused = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [("CREDENTIALS", word)]),
                paired(),
            )
            .expect_err("neither static nor chain")
            .to_string();
            assert_eq!(
                refused,
                format!(
                    "invalid value for {}: is neither `static` nor `chain`",
                    nest_rs_config::var_name("storage", "CREDENTIALS")
                ),
                "{word:?}"
            );
        }
    }

    #[test]
    fn a_whole_pair_signs_as_set_with_its_session_token_if_any() {
        let read = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [("ACCESS_KEY", "AKIAREAL"), ("SECRET_KEY", "real-secret")],
            ),
            s3(),
        )
        .expect("a whole pair");
        assert_eq!(
            read.signed_with().expect("a whole pair"),
            SignedWith::Pair {
                key: &"AKIAREAL".into(),
                secret: &"real-secret".into(),
                token: None
            }
        );
        let temporary = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("ACCESS_KEY", "ASIAREAL"),
                    ("SECRET_KEY", "real-secret"),
                    ("SESSION_TOKEN", "session"),
                ],
            ),
            paired(),
        )
        .expect("a token beside a whole pair");
        assert_eq!(
            temporary.signed_with().expect("a whole pair"),
            SignedWith::Pair {
                key: &"ASIAREAL".into(),
                secret: &"real-secret".into(),
                token: Some(&"session".into())
            }
        );
    }

    #[test]
    fn a_pair_from_the_deployment_drops_a_token_pinned_in_code() {
        let read = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [("ACCESS_KEY", "AKIAREAL"), ("SECRET_KEY", "real-secret")],
            ),
            StorageConfig {
                session_token: "pinned-token".into(),
                ..paired()
            },
        )
        .expect("a whole pair over a whole pin");
        assert_eq!(
            read.signed_with().expect("a whole pair"),
            SignedWith::Pair {
                key: &"AKIAREAL".into(),
                secret: &"real-secret".into(),
                token: None
            }
        );
    }

    #[test]
    fn a_blank_session_token_is_none_in_code_and_refused_from_the_deployment() {
        let pinned = StorageConfig {
            session_token: " ".into(),
            ..paired()
        };
        assert_eq!(
            pinned.signed_with().expect("a blank token is unset"),
            SignedWith::Pair {
                key: &"AKIAPINNED".into(),
                secret: &"pinned-secret".into(),
                token: None
            }
        );
        let blank = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("ACCESS_KEY", "AKIAREAL"),
                    ("SECRET_KEY", "real-secret"),
                    ("SESSION_TOKEN", " "),
                ],
            ),
            s3(),
        )
        .expect_err("a token set blank holds no credential")
        .to_string();
        assert!(
            blank.starts_with(&format!(
                "invalid value for {}: is blank",
                nest_rs_config::var_name("storage", "SESSION_TOKEN")
            )),
            "{blank}"
        );
    }

    #[test]
    fn a_session_token_beside_no_pair_is_refused_naming_the_pair() {
        let read = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("SESSION_TOKEN", "s3cr3t-token")]),
            s3(),
        )
        .expect_err("a token signs nothing alone")
        .to_string();
        let built = StorageConfig {
            session_token: "s3cr3t-token".into(),
            ..s3()
        }
        .backend()
        .expect_err("and so in code")
        .to_string();
        for refused in [read, built] {
            assert!(
                refused.starts_with(&format!(
                    "invalid value for {}",
                    nest_rs_config::var_name("storage", "ACCESS_KEY")
                )) && refused.contains("must be set"),
                "{refused}"
            );
            assert!(!refused.contains("s3cr3t-token"), "{refused}");
        }
    }

    #[test]
    fn a_session_token_from_the_deployment_over_a_pinned_pair_is_refused_naming_the_pair() {
        let refused = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("SESSION_TOKEN", "s3cr3t-token")]),
            paired(),
        )
        .expect_err("a deployment's token never signs beside a pair pinned in code")
        .to_string();
        assert!(
            refused.starts_with(&format!(
                "invalid value for {}: must be set",
                nest_rs_config::var_name("storage", "ACCESS_KEY")
            )) && refused.contains("pinned in code"),
            "{refused}"
        );
        assert!(!refused.contains("s3cr3t-token"), "{refused}");
    }

    #[test]
    fn no_credential_prints() {
        let config = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("ACCESS_KEY", "MARKED-KEY"),
                    ("SECRET_KEY", "MARKED-SECRET"),
                    ("SESSION_TOKEN", "MARKED-TOKEN"),
                ],
            ),
            s3(),
        )
        .expect("three credentials");
        for printed in [format!("{:?}", config.signed_with()), format!("{config:?}")] {
            for marked in ["MARKED-KEY", "MARKED-SECRET", "MARKED-TOKEN"] {
                assert!(!printed.contains(marked), "{printed}");
            }
            assert!(printed.contains("<redacted>"), "{printed}");
        }
    }

    #[test]
    fn half_a_pair_pinned_in_code_is_refused_naming_the_missing_half() {
        for (pinned, missing) in [
            (
                StorageConfig {
                    access_key: "AKIAPINNED".into(),
                    ..s3()
                },
                "SECRET_KEY",
            ),
            (
                StorageConfig {
                    secret_key: "pinned-s3cr3t".into(),
                    ..s3()
                },
                "ACCESS_KEY",
            ),
        ] {
            let read = StorageConfig::from_env(&unset(), pinned.clone())
                .expect_err("half a pair is not the chain")
                .to_string();
            let built = pinned.backend().expect_err("in code alike").to_string();
            for refused in [read, built] {
                assert!(
                    refused.starts_with(&format!(
                        "invalid value for {}",
                        nest_rs_config::var_name("storage", missing)
                    )) && refused.contains("must be set"),
                    "{refused}"
                );
                assert!(!refused.contains("s3cr3t"), "{refused}");
            }
        }
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_plain_http_endpoint_over_the_struct_default_in_a_deployment_is_refused_naming_the_opt_in()
    {
        figment::Jail::expect_with(|jail| {
            jail.set_env(Environment::var_name(), "production");
            let refused = StorageConfig::from_env(
                &unset(),
                StorageConfig {
                    endpoint: Some("http://minio:9000".into()),
                    ..s3()
                },
            )
            .expect_err("a deployment does not open plain HTTP unless it says so")
            .to_string();
            assert!(
                refused.contains(&nest_rs_config::var_name("storage", "ALLOW_HTTP")),
                "{refused}"
            );
            assert!(
                refused
                    .contains("is false, or unset outside a declared development or test profile"),
                "the sentence says where the refusal comes from, whatever the profile: {refused}"
            );
            Ok(())
        });
    }

    /// A pin of the store leaves plain HTTP to the profile: open where a
    /// development or test profile is declared, refused everywhere else.
    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_plain_http_endpoint_over_the_struct_default_follows_the_profile() {
        figment::Jail::expect_with(|jail| {
            let pin = || StorageConfig {
                endpoint: Some("http://minio:9000".into()),
                access_key: "key".into(),
                secret_key: "secret".into(),
                ..s3()
            };
            for (profile, opens) in [
                ("development", true),
                ("test", true),
                ("staging", false),
                ("production", false),
                ("", false),
            ] {
                jail.set_env(Environment::var_name(), profile);
                assert_eq!(
                    StorageConfig::from_env(&unset(), pin()).is_ok(),
                    opens,
                    "{profile:?}"
                );
            }
            Ok(())
        });
    }

    fn unset() -> ConfigService {
        ConfigService::with_vars("storage", [])
    }

    /// The struct default naming an S3 bucket, for the reads about what
    /// stands beside it.
    fn s3() -> StorageConfig {
        StorageConfig {
            url: "s3://media".into(),
            ..StorageConfig::default()
        }
    }

    #[test]
    fn an_authority_is_read_for_an_encrypted_endpoint() {
        let authority = nest_rs_testing::TestAuthority::new();
        let tls = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("TLS_CA_CERT", authority.pem())]),
            paired(),
        )
        .expect("an authority resolves")
        .tls;
        assert_eq!(tls.authorities_pem(), authority.pem().as_bytes());
        assert!(
            StorageConfig::from_env(&unset(), paired())
                .expect("nothing set resolves")
                .tls
                .is_empty(),
            "and nothing set trusts the system's authorities"
        );
    }

    #[test]
    fn an_authority_that_cannot_be_used_is_refused_naming_its_variable() {
        let authority = nest_rs_testing::TestAuthority::new();
        let var = nest_rs_config::var_name("storage", "TLS_CA_CERT");
        let beside_plaintext = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("TLS_CA_CERT", authority.pem()),
                    ("ENDPOINT", "http://rustfs:9000"),
                    ("ALLOW_HTTP", "true"),
                ],
            ),
            paired(),
        )
        .expect_err("an authority for a plaintext endpoint")
        .to_string();
        assert!(
            beside_plaintext.contains(&var)
                && beside_plaintext.contains(&nest_rs_config::var_name("storage", "ENDPOINT"))
                && beside_plaintext.contains("plaintext"),
            "{beside_plaintext}"
        );
        let empty = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("TLS_CA_CERT", "not a certificate s3cret")]),
            paired(),
        )
        .expect_err("an authority holding no certificate")
        .to_string();
        assert!(
            empty.contains(&var)
                && empty.contains("no CERTIFICATE block")
                && !empty.contains("s3cret"),
            "{empty}"
        );
    }

    /// object_store has no client-certificate setting, so a certificate the
    /// deployment sets would go unused while the store refuses the client.
    #[test]
    fn a_client_certificate_is_refused_naming_object_store_and_its_variable() {
        let issued = nest_rs_testing::TestAuthority::new().client("nestrs-test-client");
        let refused = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("TLS_CERT", issued.cert.as_str()),
                    ("TLS_KEY", issued.key.as_str()),
                ],
            ),
            paired(),
        )
        .expect_err("a certificate object_store cannot present")
        .to_string();
        assert!(
            refused.contains(&nest_rs_config::var_name("storage", "TLS_CERT"))
                && refused.contains("object_store"),
            "{refused}"
        );
    }

    /// A base holding a pair of its own, for the reads that are about
    /// something else.
    fn paired() -> StorageConfig {
        StorageConfig {
            access_key: "AKIAPINNED".into(),
            secret_key: "pinned-secret".into(),
            ..s3()
        }
    }

    #[test]
    fn a_credential_set_blank_is_refused_naming_its_variable() {
        let env = ConfigService::with_vars("storage", [("SECRET_KEY", "   ")]);
        let err = resolve_credential(env.setting("SECRET_KEY").expect("reads"), "pinned".into())
            .expect_err("whitespace-only is blank, never the chain")
            .to_string();
        assert!(
            err.contains(&nest_rs_config::var_name("storage", "SECRET_KEY")),
            "the error names the variable: {err}",
        );
        assert!(
            resolve_credential(None, Secret::default())
                .expect("unset over no pin")
                .expose_secret()
                .is_empty(),
            "unset over no pin leaves the half blank, for the pair's check to read",
        );
    }

    #[test]
    fn credential_set_is_taken_verbatim() {
        let env = ConfigService::with_vars("storage", [("ACCESS_KEY", "AKIAREAL")]);
        let setting = env.setting("ACCESS_KEY").expect("reads");
        assert_eq!(
            resolve_credential(setting, Secret::default())
                .expect("set ⇒ ok")
                .expose_secret(),
            "AKIAREAL",
        );
    }

    #[test]
    fn a_plain_http_endpoint_is_refused_when_allow_http_is_false() {
        let err = resolve_endpoint(
            &unset(),
            None,
            Some("http://minio.internal:9000".into()),
            false,
        )
        .expect_err("plaintext + allow_http=false must abort boot");
        let rendered = err.to_string();
        assert!(
            rendered.contains("ENDPOINT"),
            "the error names the offending variable: {rendered}",
        );
        assert!(
            rendered.contains("ALLOW_HTTP"),
            "and the opt-in that would allow it: {rendered}",
        );
        assert!(
            resolve_endpoint(&unset(), None, Some("  HTTP://x:9000".into()), false).is_err(),
            "the scheme check must not be defeated by case or leading space",
        );
    }

    /// The endpoint may carry a credential in its userinfo: the refusal shows
    /// it through `endpoint_shown`, as `Debug` does.
    #[test]
    fn a_refused_endpoint_is_shown_without_its_userinfo() {
        for (setting, base) in [
            (
                ConfigService::with_vars("storage", [("ENDPOINT", "http://k:s3cr3t@minio:9000")])
                    .setting("ENDPOINT")
                    .expect("reads"),
                None,
            ),
            (None, Some("http://k:s3cr3t@minio:9000".to_owned())),
        ] {
            let refused = resolve_endpoint(&unset(), setting, base, false)
                .expect_err("plaintext + allow_http=false")
                .to_string();
            assert!(refused.contains("http://minio:9000/"), "{refused}");
            assert!(!refused.contains("s3cr3t"), "{refused}");
        }
        let pinned = StorageConfig {
            url: "s3://bucket/a?token=s3cr3t".into(),
            endpoint: Some("https://k:s3cr3t@minio:9000".into()),
            ..StorageConfig::default()
        };
        assert!(!format!("{pinned:?}").contains("s3cr3t"), "{pinned:?}");
    }

    #[test]
    fn debug_never_prints_the_credentials() {
        let pinned = StorageConfig {
            access_key: "AKIAPINNED".into(),
            secret_key: "pinned-secret".into(),
            ..StorageConfig::default()
        };
        let printed = format!("{pinned:?}");
        assert!(!printed.contains("AKIAPINNED"), "{printed}");
        assert!(!printed.contains("pinned-secret"), "{printed}");
        assert!(printed.contains("secret_key: <redacted>"), "{printed}");
    }

    #[test]
    fn https_and_the_unset_aws_endpoint_are_always_accepted() {
        for endpoint in [Some("https://s3.example"), None, Some("https://minio:9000")] {
            assert_eq!(
                resolve_endpoint(&unset(), None, endpoint.map(str::to_owned), false)
                    .expect("encrypted ⇒ ok")
                    .as_deref(),
                endpoint,
            );
        }
        let blank = ConfigService::with_vars("storage", [("ENDPOINT", " ")]);
        assert_eq!(
            resolve_endpoint(
                &blank,
                blank.setting("ENDPOINT").expect("reads"),
                None,
                false
            )
            .expect("a blank endpoint is AWS's own"),
            None
        );
    }

    /// A deployment opting into plain HTTP is honoured, and says so where its
    /// endpoint is plaintext; `https` needs no opening, and a development
    /// profile's is no incident.
    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_deployment_reaching_its_store_over_plain_http_says_so() {
        let config = |endpoint: &str, allow_http| StorageConfig {
            endpoint: Some(endpoint.to_owned()),
            allow_http,
            ..StorageConfig::default()
        };
        figment::Jail::expect_with(|jail| {
            for (profile, endpoint, allow_http, said) in [
                ("production", "http://store:9000", Surface::Open, true),
                ("staging", "http://store:9000", Surface::Open, true),
                ("", "http://store:9000", Surface::Open, true),
                ("development", "http://store:9000", Surface::Open, false),
                ("test", "http://store:9000", Surface::Open, false),
                ("production", "https://store:9000", Surface::Open, false),
                ("production", "http://store:9000", Surface::Closed, false),
                ("production", "http://store:9000", Surface::ByProfile, false),
            ] {
                jail.set_env(nest_rs_config::Environment::var_name(), profile);
                let logs = nest_rs_testing::LogCapture::install();
                config(endpoint, allow_http).warn_when_open();
                let line = logs.find(crate::TARGET, PLAINTEXT_OPEN);
                assert_eq!(
                    line.len(),
                    usize::from(said),
                    "{profile:?} {endpoint} {allow_http:?}"
                );
                if said {
                    assert_eq!(line[0].level, "warn");
                    assert_eq!(
                        line[0].field("environment").as_deref(),
                        Some(if profile.is_empty() {
                            "production"
                        } else {
                            profile
                        })
                    );
                    assert_eq!(
                        line[0].field("endpoint").as_deref(),
                        Some("http://store:9000/")
                    );
                }
            }
            Ok(())
        });
    }

    #[test]
    fn a_plain_http_endpoint_is_accepted_when_allow_http_is_opted_in() {
        assert_eq!(
            resolve_endpoint(&unset(), None, Some("http://rustfs:9000".into()), true)
                .expect("opted in ⇒ ok")
                .as_deref(),
            Some("http://rustfs:9000"),
        );
    }

    #[test]
    fn from_env_refuses_the_production_pairing_end_to_end() {
        let err = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [("ENDPOINT", "http://minio:9000"), ("ALLOW_HTTP", "false")],
            ),
            s3(),
        )
        .expect_err("the resolved config must not carry a plaintext endpoint");
        assert!(err.to_string().contains("ENDPOINT"));
    }

    #[test]
    fn env_overrides_each_field_of_a_pinned_config_independently() {
        let pinned = StorageConfig {
            url: "s3://pinned-bucket".into(),
            access_key: "AKIAPINNED".into(),
            secret_key: "pinned-secret".into(),
            ..Default::default()
        };
        let cfg = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [
                    ("ENDPOINT", "https://s3.example"),
                    ("ACCESS_KEY", "AKIAREAL"),
                    ("SECRET_KEY", "real-secret"),
                ],
            ),
            pinned,
        )
        .expect("a whole pair over a whole pin resolves");
        assert_eq!(cfg.endpoint.as_deref(), Some("https://s3.example"));
        assert_eq!(cfg.access_key.expose_secret(), "AKIAREAL");
        assert_eq!(
            cfg.secret_key.expose_secret(),
            "real-secret",
            "the pair is replaced whole"
        );
        assert_eq!(
            cfg.url, "s3://pinned-bucket",
            "the pin survives where the env is silent"
        );
    }

    #[test]
    fn half_a_credential_over_a_pinned_pair_is_refused_saying_the_other_is_pinned() {
        let pinned = paired();
        for (set, missing) in [("ACCESS_KEY", "SECRET_KEY"), ("SECRET_KEY", "ACCESS_KEY")] {
            let err = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [(set, "FROM-DEPLOY")]),
                pinned.clone(),
            )
            .expect_err("a deployment half beside a pinned half is refused");
            let rendered = err.to_string();
            assert!(
                rendered.starts_with(&format!(
                    "invalid value for {}",
                    nest_rs_config::var_name("storage", missing)
                )),
                "names {missing}: {rendered}"
            );
            assert!(rendered.contains("pinned in code"), "{rendered}");
        }
    }

    #[test]
    fn half_a_credential_beside_the_struct_default_is_refused_asking_for_both() {
        for (set, missing) in [("ACCESS_KEY", "SECRET_KEY"), ("SECRET_KEY", "ACCESS_KEY")] {
            let err = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [(set, "from-the-deployment")]),
                s3(),
            )
            .expect_err("half a credential beside no pair is refused")
            .to_string();
            assert!(
                err.starts_with(&format!(
                    "invalid value for {}",
                    nest_rs_config::var_name("storage", missing)
                )) && err.contains("set both"),
                "names {missing}: {err}"
            );
        }
    }

    #[test]
    fn the_default_operation_budget_sits_below_every_net_a_call_runs_under() {
        let budget = StorageConfig::default().operation_timeout;
        assert!(budget < nest_rs_authn::AUTHENTICATE_TIMEOUT, "{budget:?}");
        let request = nest_rs_http::HttpConfig::default()
            .request_timeout
            .expect("the edge bounds a request by default");
        assert!(budget < request, "{budget:?}");
    }

    #[test]
    fn the_timeouts_read_whole_seconds_over_a_pinned_base() {
        let cfg = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [("OPERATION_TIMEOUT_SECS", "5"), ("READ_TIMEOUT_SECS", "7")],
            ),
            paired(),
        )
        .expect("both in range");
        assert_eq!(
            (cfg.operation_timeout, cfg.read_timeout),
            (Duration::from_secs(5), Duration::from_secs(7))
        );
    }

    #[test]
    fn a_zero_timeout_is_refused_naming_its_variable_or_its_field() {
        let zero_operation = StorageConfig {
            operation_timeout: Duration::ZERO,
            ..paired()
        };
        let zero_read = StorageConfig {
            read_timeout: Duration::ZERO,
            ..paired()
        };
        for (key, field, pinned) in [
            (
                "OPERATION_TIMEOUT_SECS",
                "StorageConfig::operation_timeout",
                zero_operation,
            ),
            (
                "READ_TIMEOUT_SECS",
                "StorageConfig::read_timeout",
                zero_read,
            ),
        ] {
            let read = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [(key, "0")]),
                paired(),
            )
            .expect_err("zero is refused")
            .to_string();
            assert!(
                read.contains(&nest_rs_config::var_name("storage", key)),
                "{read}"
            );

            let pinned = StorageConfig::from_env(&unset(), pinned)
                .expect_err("a zero pin is refused")
                .to_string();
            assert!(pinned.contains(field), "{pinned}");
        }
    }

    #[test]
    fn half_a_credential_given_as_a_file_names_both_spellings() {
        let access = SecretFile::new("access", "AKIA-FROM-FILE\n");
        let err = StorageConfig::from_env(
            &ConfigService::with_vars("storage", [("ACCESS_KEY_FILE", access.path())]),
            s3(),
        )
        .expect_err("half a credential is refused")
        .to_string();
        assert!(
            err.contains(&nest_rs_config::var_name("storage", "ACCESS_KEY_FILE")),
            "names the spelling that was set: {err}"
        );
        assert!(
            err.contains(&nest_rs_config::var_name("storage", "SECRET_KEY_FILE")),
            "and the other half's file spelling: {err}"
        );
        assert!(!err.contains("AKIA-FROM-FILE"), "{err}");
    }

    #[test]
    fn a_plain_http_endpoint_from_a_file_is_refused_without_quoting_it() {
        let endpoint = SecretFile::new("endpoint", "http://user:hunter2@minio:9000\n");
        let err = StorageConfig::from_env(
            &ConfigService::with_vars(
                "storage",
                [("ENDPOINT_FILE", endpoint.path()), ("ALLOW_HTTP", "false")],
            ),
            s3(),
        )
        .expect_err("plaintext is refused")
        .to_string();
        assert!(
            err.contains(&nest_rs_config::var_name("storage", "ENDPOINT_FILE")),
            "{err}"
        );
        assert!(!err.contains("hunter2"), "{err}");
    }

    #[test]
    fn a_url_naming_no_store_is_refused_naming_its_variable_and_never_quoting_it() {
        let var = nest_rs_config::var_name("storage", "URL");
        for (url, says) in [
            (
                "file:///var/s3cr3t",
                "names `file`, which this release does not open",
            ),
            ("gs://s3cr3t", "names `gs`"),
            ("s3://key:s3cr3t@bucket", "a credential"),
        ] {
            let read = StorageConfig::from_env(
                &ConfigService::with_vars("storage", [("URL", url)]),
                paired(),
            )
            .expect_err("no store this release opens")
            .to_string();
            let pinned = StorageConfig::from_env(
                &unset(),
                StorageConfig {
                    url: url.into(),
                    ..paired()
                },
            )
            .expect_err("no store this release opens, pinned")
            .to_string();
            for refused in [read, pinned] {
                assert!(
                    refused.contains(&var) && refused.contains(says),
                    "{url}: {refused}"
                );
                assert!(!refused.contains("s3cr3t"), "{refused}");
            }
        }
    }

    #[test]
    fn the_struct_default_names_no_store_and_the_boot_says_which_variable() {
        let refused = StorageConfig::from_env(&unset(), StorageConfig::default())
            .expect_err("no store is named")
            .to_string();
        assert!(
            refused.contains(&nest_rs_config::var_name("storage", "URL"))
                && refused.contains("is not set"),
            "{refused}"
        );
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn memory_opens_in_a_development_or_test_profile_and_is_refused_elsewhere() {
        figment::Jail::expect_with(|jail| {
            let memory = ConfigService::with_vars("storage", [("URL", "memory:///")]);
            for profile in ["development", "test"] {
                jail.set_env(Environment::var_name(), profile);
                let resolved = StorageConfig::from_env(&memory, StorageConfig::default())
                    .expect("memory needs no S3 setting");
                assert_eq!(resolved.url, "memory:///", "{profile}");
                assert!(
                    StorageConfig {
                        url: "memory:///".into(),
                        ..StorageConfig::default()
                    }
                    .backend()
                    .is_ok(),
                    "{profile}"
                );
            }
            for profile in ["staging", "production", ""] {
                jail.set_env(Environment::var_name(), profile);
                let read = StorageConfig::from_env(&memory, StorageConfig::default())
                    .expect_err("memory loses everything at a restart")
                    .to_string();
                let built = StorageConfig {
                    url: "memory:///".into(),
                    ..StorageConfig::default()
                }
                .backend()
                .expect_err("and so does one built in code")
                .to_string();
                for refused in [read, built] {
                    assert!(
                        refused.contains(&nest_rs_config::var_name("storage", "URL"))
                            && refused.contains("loses every object at a restart"),
                        "{profile:?}: {refused}"
                    );
                }
            }
            Ok(())
        });
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn an_s3_setting_beside_memory_is_refused_naming_what_is_set() {
        figment::Jail::expect_with(|jail| {
            jail.set_env(Environment::var_name(), "test");
            let authority = nest_rs_testing::TestAuthority::new();
            for (key, value) in [
                ("ENDPOINT", "https://rustfs:9000"),
                ("REGION", "eu-west-3"),
                ("FORCE_PATH_STYLE", "false"),
                ("CREDENTIALS", "chain"),
                ("ACCESS_KEY", "AKIA"),
                ("SECRET_KEY", "s3cr3t"),
                ("SESSION_TOKEN", "s3cr3t"),
                ("ALLOW_HTTP", "true"),
                ("TLS_CA_CERT", authority.pem()),
            ] {
                let refused = StorageConfig::from_env(
                    &ConfigService::with_vars("storage", [("URL", "memory:///"), (key, value)]),
                    StorageConfig::default(),
                )
                .expect_err("memory reads no S3 setting")
                .to_string();
                assert!(
                    refused.starts_with(&format!(
                        "invalid value for {}",
                        nest_rs_config::var_name("storage", key)
                    )) && refused.contains(&nest_rs_config::var_name("storage", "URL")),
                    "{key}: {refused}"
                );
                assert!(!refused.contains("s3cr3t"), "{refused}");
            }
            Ok(())
        });
    }

    #[test]
    fn a_config_built_in_code_is_refused_what_the_read_refuses_naming_the_variables() {
        let blank_pair = StorageConfig {
            access_key: Secret::default(),
            ..paired()
        }
        .backend()
        .expect_err("a blank half of the pair")
        .to_string();
        assert!(
            blank_pair.contains(&nest_rs_config::var_name("storage", "ACCESS_KEY")),
            "{blank_pair}"
        );
        let unopened = StorageConfig {
            url: "file:///media".into(),
            ..paired()
        }
        .backend()
        .expect_err("a scheme this release does not open")
        .to_string();
        assert!(
            unopened.contains(&nest_rs_config::var_name("storage", "URL"))
                && unopened.contains("`file`"),
            "{unopened}"
        );
        assert_eq!(
            paired().backend().expect("a whole s3 config"),
            Backend::S3 {
                bucket: "media".into(),
                prefix: object_store::path::Path::default(),
            }
        );
    }

    #[test]
    fn an_address_the_http_client_cannot_dial_is_refused_naming_the_variable_that_builds_it() {
        for (key, value, refused) in [
            ("ENDPOINT", "https://minio:9000x", "ENDPOINT"),
            ("ENDPOINT", "https://user:s3cr3t@minio:99999", "ENDPOINT"),
            ("ENDPOINT", "minio:9000", "ENDPOINT"),
            ("REGION", "us-east-1:x", "REGION"),
            ("REGION", "eu-west-1:", "REGION"),
            ("REGION", "other.example/s3cr3t", "REGION"),
        ] {
            let read = StorageConfig::from_env(
                &ConfigService::with_vars(
                    "storage",
                    [
                        ("URL", "s3://media"),
                        ("ACCESS_KEY", "AKIA"),
                        ("SECRET_KEY", "secret"),
                        (key, value),
                    ],
                ),
                StorageConfig::default(),
            )
            .map(drop);
            let pinned = match key {
                "ENDPOINT" => StorageConfig {
                    endpoint: Some(value.into()),
                    ..paired()
                },
                _ => StorageConfig {
                    region: value.into(),
                    ..paired()
                },
            }
            .backend()
            .map(drop);
            for said in [read, pinned] {
                let said = said
                    .expect_err("an address the client cannot dial")
                    .to_string();
                assert!(
                    said.contains(&format!(
                        "invalid value for {}:",
                        nest_rs_config::var_name("storage", refused)
                    )),
                    "{key}={value}: {said}"
                );
                assert!(!said.contains("s3cr3t"), "{said}");
            }
        }
        StorageConfig {
            endpoint: Some("https://minio:9000".into()),
            region: "eu-west-1:".into(),
            ..paired()
        }
        .backend()
        .expect("a region that builds no address is the signing scope alone");
        let bucket = paired()
            .address("me dia")
            .expect_err("a bucket no address holds")
            .to_string();
        assert!(
            bucket.contains(&format!(
                "invalid value for {}:",
                nest_rs_config::var_name("storage", "URL")
            )),
            "{bucket}"
        );
        let blank = StorageConfig {
            endpoint: Some("  ".into()),
            ..paired()
        }
        .address("media")
        .expect("a blank endpoint is AWS's own");
        assert_eq!(
            blank.dialed().host_str(),
            Some("s3.us-east-1.amazonaws.com")
        );
        assert!(matches!(
            crate::store::Store::built(&StorageConfig {
                endpoint: Some("https://minio:9000x".into()),
                ..paired()
            }),
            Err(crate::StorageError::Init(_))
        ));
    }

    /// object_store signs a URL over the endpoint whole, so its userinfo would leave
    /// in every presigned URL.
    #[test]
    fn an_endpoint_carrying_a_credential_is_refused_however_the_bucket_is_addressed() {
        let addressing = |path_style: bool| StorageConfig {
            force_path_style: path_style,
            ..paired()
        };
        let read = |endpoint: &str, path_style: bool| {
            let env = ConfigService::with_vars("storage", [("ENDPOINT", endpoint)]);
            StorageConfig::from_env(&env, addressing(path_style)).map(drop)
        };
        let pinned = |endpoint: &str, path_style: bool| {
            StorageConfig {
                endpoint: Some(endpoint.into()),
                ..addressing(path_style)
            }
            .backend()
            .map(drop)
        };
        for path_style in [true, false] {
            for endpoint in [
                "https://user:s3cr3t@minio:9000",
                "https://s3cr3t@minio:9000",
            ] {
                for refused in [read(endpoint, path_style), pinned(endpoint, path_style)] {
                    let said = refused.expect_err(endpoint).to_string();
                    assert!(
                        said.contains(&format!(
                            "invalid value for {}:",
                            nest_rs_config::var_name("storage", "ENDPOINT")
                        )) && said.contains("presigned"),
                        "path_style={path_style}: {said}"
                    );
                    assert!(!said.contains("s3cr3t"), "{said}");
                }
            }
            for taken in [
                read("https://minio:9000", path_style),
                pinned("https://minio:9000", path_style),
            ] {
                taken.expect("the host alone");
            }
        }
    }
}
