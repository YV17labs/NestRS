//! What signs an `s3://` store's requests: its static pair, or the one source
//! of the AWS default chain the deployment names, resolved here so object_store
//! is handed that source's settings and no other.

use std::cell::Cell;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

use nest_rs_config::__private::DialedBy;
use nest_rs_config::{ConfigError, ConfigService, ConfigSource, EnvSource, Namespaced};
use nest_rs_core::Secret;
use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey, AwsCredential, AwsCredentialProvider};
use object_store::client::{
    HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse, HttpService,
    ReqwestConnector,
};
use object_store::{ClientOptions, CredentialProvider, RetryConfig, StaticCredentialProvider};

use crate::StorageCredentials;
use crate::address::{Address, aws_host};
use crate::config::{SignedWith, StorageConfig, refuse_region};
use crate::error::{FetchFailed, Fetched, Result, StorageError};
use crate::store::{code_among, document_within_bound, sent};

/// Where the credentials an `s3://` store signs with come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signing {
    /// The pair the namespace holds.
    Static,
    /// The `AWS_ACCESS_KEY_ID` pair.
    Env,
    /// A web identity token exchanged with STS for the role it names.
    WebIdentity,
    /// A container's role, at the relative URI ECS serves it on.
    ContainerRelative,
    /// A container's role, at a full URI: EKS Pod Identity's, or any other.
    ContainerFull,
    /// The EC2 instance's role, over IMDSv2.
    InstanceMetadata,
}

impl Signing {
    /// The word a line says it in: the pair's own, or the name AWS's SDKs give
    /// the chain's provider.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Env => "env",
            Self::WebIdentity => "web_identity",
            Self::ContainerRelative | Self::ContainerFull => "container",
            Self::InstanceMetadata => "instance_metadata",
        }
    }

    /// What a sentence names as the credentials: the variables naming the
    /// source, or the instance's role.
    pub(crate) fn shown(self, env: &ConfigService) -> String {
        match self {
            Self::Static => format!(
                "{} and {}",
                env.var_name(StorageConfig::ACCESS_KEY.key()),
                env.var_name(StorageConfig::SECRET_KEY.key())
            ),
            Self::Env => format!("{ACCESS_KEY_ID} and {SECRET_ACCESS_KEY}"),
            Self::WebIdentity => format!("{WEB_IDENTITY_TOKEN_FILE} and {ROLE_ARN}"),
            Self::ContainerRelative => CONTAINER_CREDENTIALS_RELATIVE_URI.to_owned(),
            Self::ContainerFull => {
                format!("{CONTAINER_CREDENTIALS_FULL_URI} and {CONTAINER_AUTHORIZATION_TOKEN_FILE}")
            }
            Self::InstanceMetadata => "the EC2 instance's role".to_owned(),
        }
    }

    /// What a deployment whose credentials the store rejects changes: the pair
    /// it set, or the credentials its source fetched.
    pub(crate) fn remedy(self, env: &ConfigService) -> String {
        match self {
            Self::Static => format!(
                "set {} and {} to a pair it knows, with {} beside them when the pair is temporary",
                env.var_name(StorageConfig::ACCESS_KEY.key()),
                env.var_name(StorageConfig::SECRET_KEY.key()),
                env.var_name(StorageConfig::SESSION_TOKEN.key()),
            ),
            Self::Env => format!(
                "set {ACCESS_KEY_ID} and {SECRET_ACCESS_KEY} to a pair it knows, with \
                 {SESSION_TOKEN} beside them when the pair is temporary"
            ),
            fetched => format!(
                "the store does not accept the credentials fetched for {}",
                fetched.shown(env)
            ),
        }
    }
}

// AWS's names for the chain's variables, which no `<PREFIX>_` renames.
const ACCESS_KEY_ID: &str = "AWS_ACCESS_KEY_ID";
const SECRET_ACCESS_KEY: &str = "AWS_SECRET_ACCESS_KEY";
const SESSION_TOKEN: &str = "AWS_SESSION_TOKEN";
const WEB_IDENTITY_TOKEN_FILE: &str = "AWS_WEB_IDENTITY_TOKEN_FILE";
const ROLE_ARN: &str = "AWS_ROLE_ARN";
const ROLE_SESSION_NAME: &str = "AWS_ROLE_SESSION_NAME";
const ENDPOINT_URL_STS: &str = "AWS_ENDPOINT_URL_STS";
const CONTAINER_CREDENTIALS_RELATIVE_URI: &str = "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI";
const CONTAINER_CREDENTIALS_FULL_URI: &str = "AWS_CONTAINER_CREDENTIALS_FULL_URI";
const CONTAINER_AUTHORIZATION_TOKEN_FILE: &str = "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE";
const EC2_METADATA_DISABLED: &str = "AWS_EC2_METADATA_DISABLED";
const EC2_METADATA_SERVICE_ENDPOINT: &str = "AWS_EC2_METADATA_SERVICE_ENDPOINT";
const EC2_METADATA_SERVICE_ENDPOINT_MODE: &str = "AWS_EC2_METADATA_SERVICE_ENDPOINT_MODE";

/// The codes STS refuses with, `400` and all, for a failure it documents as
/// clearing: its own throttling, and the identity provider it could not reach.
const TRANSIENT_CODES: [&str; 3] = ["Throttling", "ThrottlingException", "IDPCommunicationError"];

/// Every variable the chain reads, and none other.
pub(crate) const READ: [&str; 13] = [
    ACCESS_KEY_ID,
    SECRET_ACCESS_KEY,
    SESSION_TOKEN,
    WEB_IDENTITY_TOKEN_FILE,
    ROLE_ARN,
    ROLE_SESSION_NAME,
    ENDPOINT_URL_STS,
    CONTAINER_CREDENTIALS_RELATIVE_URI,
    CONTAINER_CREDENTIALS_FULL_URI,
    CONTAINER_AUTHORIZATION_TOKEN_FILE,
    EC2_METADATA_DISABLED,
    EC2_METADATA_SERVICE_ENDPOINT,
    EC2_METADATA_SERVICE_ENDPOINT_MODE,
];

/// The address ECS serves a task's credentials on, which object_store appends
/// the relative URI to.
const TASK_CREDENTIALS_ADDRESS: &str = "169.254.170.2";

/// The addresses EC2 serves an instance's metadata on, one per endpoint mode.
const INSTANCE_METADATA_IPV4: &str = "http://169.254.169.254";
const INSTANCE_METADATA_IPV6: &str = "http://[fd00:ec2::254]";

/// `name` as the deployment sets it: never a `.env`'s, which
/// `#[nest_rs::main]` publishes into the process, so a committed pair never
/// outranks the workload's role.
pub(crate) fn deployment(name: &str) -> Option<String> {
    EnvSource.get_from_deployment(name)
}

/// The one source of the chain the deployment names.
enum Chained {
    Env {
        key_id: Secret<String>,
        secret_key: Secret<String>,
        token: Option<Secret<String>>,
    },
    WebIdentity {
        token_file: String,
        role_arn: String,
        session_name: Option<String>,
        sts_endpoint: Option<String>,
    },
    ContainerRelative {
        relative_uri: String,
    },
    ContainerFull {
        full_uri: String,
        token_file: String,
        reach: Reach,
    },
    InstanceMetadata {
        endpoint: &'static str,
    },
}

impl Chained {
    /// The variable naming the host the source's fetch dials over TLS, as a
    /// handshake's remedy cites it: STS's own address is built from the region
    /// unless AWS_ENDPOINT_URL_STS names one; `None` for a source that never
    /// dials over TLS.
    fn dialed_by(&self) -> Option<DialedBy<'static>> {
        match self {
            Self::WebIdentity {
                sts_endpoint: Some(_),
                ..
            } => Some(DialedBy::Fixed(ENDPOINT_URL_STS)),
            Self::WebIdentity {
                sts_endpoint: None, ..
            } => Some(DialedBy::Setting(StorageConfig::REGION.key())),
            Self::ContainerFull {
                reach: Reach::Verified,
                ..
            } => Some(DialedBy::Fixed(CONTAINER_CREDENTIALS_FULL_URI)),
            Self::Env { .. }
            | Self::ContainerRelative { .. }
            | Self::ContainerFull { .. }
            | Self::InstanceMetadata { .. } => None,
        }
    }
}

/// How a source's fetch reaches its endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Over TLS, verified and dialed as the store's own requests are.
    Verified,
    /// In plaintext, to the link-local or loopback address its source fixes.
    Direct,
}

// A link-local or loopback address answers a dial at once or never:
// object_store's own bound for a metadata endpoint.
const DIRECT_CONNECT_TIMEOUT: Duration = Duration::from_secs(1);

/// What a fetch dials through, by its [`Reach`].
#[derive(Debug)]
pub(crate) enum Dialed {
    /// object_store's client, as the store's own requests dial.
    Verified(ReqwestConnector),
    /// Straight to the address: through no proxy the process's variables name,
    /// following no redirect, trusting no authority since it never speaks TLS,
    /// each request waiting `timeout`.
    Direct { timeout: Duration },
}

impl Dialed {
    /// What a fetch reaching its endpoint as `reach` dials through, a direct
    /// request waiting `timeout`.
    pub(crate) fn reaching(reach: Reach, timeout: Duration) -> Self {
        match reach {
            Reach::Verified => Self::Verified(ReqwestConnector::default()),
            Reach::Direct => Self::Direct { timeout },
        }
    }
}

impl HttpConnector for Dialed {
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        match self {
            Self::Verified(connector) => connector.connect(options),
            Self::Direct { timeout } => {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .tls_certs_only(std::iter::empty::<reqwest::Certificate>())
                    .connect_timeout(DIRECT_CONNECT_TIMEOUT)
                    .timeout(*timeout)
                    .build()
                    .map_err(|refused| object_store::Error::Generic {
                        store: "s3",
                        source: Box::new(refused),
                    })?;
                Ok(HttpClient::new(client))
            }
        }
    }
}

/// The first source `read` names, in the AWS SDKs' order; half a source is
/// refused naming the variable that is missing, never completed by another.
fn resolve(read: &dyn Fn(&str) -> Option<String>) -> nest_rs_config::Result<Chained> {
    let set = |name: &str| {
        debug_assert!(
            READ.contains(&name),
            "{name} is not among the chain's variables"
        );
        read(name).filter(|value| !value.trim().is_empty())
    };
    let half = |missing: &str, why: String| Err(ConfigError::parse(missing, why));

    match (set(ACCESS_KEY_ID), set(SECRET_ACCESS_KEY)) {
        (Some(key_id), Some(secret_key)) => {
            return Ok(Chained::Env {
                key_id: key_id.into(),
                secret_key: secret_key.into(),
                token: set(SESSION_TOKEN).map(Secret::new),
            });
        }
        (Some(_), None) => return half(SECRET_ACCESS_KEY, both_or_neither(ACCESS_KEY_ID)),
        (None, Some(_)) => return half(ACCESS_KEY_ID, both_or_neither(SECRET_ACCESS_KEY)),
        (None, None) if set(SESSION_TOKEN).is_some() => {
            return half(
                ACCESS_KEY_ID,
                format!("is unset beside {SESSION_TOKEN}: a session token signs beside its pair"),
            );
        }
        (None, None) => {}
    }

    let web_identity = |other: &str| {
        format!(
            "is unset beside {other}: a web identity names its token file and the role it assumes"
        )
    };
    match (set(WEB_IDENTITY_TOKEN_FILE), set(ROLE_ARN)) {
        (Some(token_file), Some(role_arn)) => {
            let sts_endpoint = set(ENDPOINT_URL_STS);
            if sts_endpoint
                .as_deref()
                .is_some_and(|endpoint| !endpoint.starts_with("https://"))
            {
                return half(
                    ENDPOINT_URL_STS,
                    "is not an https:// URL: the web identity token is sent to it".to_owned(),
                );
            }
            if let Some(Err(why)) = sts_endpoint.as_deref().map(Address::parse) {
                return half(ENDPOINT_URL_STS, why);
            }
            return Ok(Chained::WebIdentity {
                token_file,
                role_arn,
                session_name: set(ROLE_SESSION_NAME),
                sts_endpoint,
            });
        }
        (Some(_), None) => return half(ROLE_ARN, web_identity(WEB_IDENTITY_TOKEN_FILE)),
        (None, Some(_)) => return half(WEB_IDENTITY_TOKEN_FILE, web_identity(ROLE_ARN)),
        (None, None) => {}
    }

    if let Some(relative_uri) = set(CONTAINER_CREDENTIALS_RELATIVE_URI) {
        if !is_a_path_on_the_task_address(&relative_uri) {
            return half(
                CONTAINER_CREDENTIALS_RELATIVE_URI,
                format!(
                    "is not a path starting with /: it is appended to \
                     http://{TASK_CREDENTIALS_ADDRESS}, where ECS serves a task's credentials, and \
                     may name no other host"
                ),
            );
        }
        return Ok(Chained::ContainerRelative { relative_uri });
    }

    match (
        set(CONTAINER_CREDENTIALS_FULL_URI),
        set(CONTAINER_AUTHORIZATION_TOKEN_FILE),
    ) {
        (Some(full_uri), Some(token_file)) => {
            let address = match Address::parse(&full_uri) {
                Ok(address) => address,
                Err(why) => return half(CONTAINER_CREDENTIALS_FULL_URI, why),
            };
            let Some(reach) = reach_of(&address) else {
                return half(
                    CONTAINER_CREDENTIALS_FULL_URI,
                    "is neither an https:// URL nor an http:// one to loopback or to the ECS and \
                     EKS credential addresses"
                        .to_owned(),
                );
            };
            return Ok(Chained::ContainerFull {
                full_uri,
                token_file,
                reach,
            });
        }
        (Some(_), None) => {
            return half(
                CONTAINER_AUTHORIZATION_TOKEN_FILE,
                format!(
                    "is unset beside {CONTAINER_CREDENTIALS_FULL_URI}: object_store, the library \
                     storage reaches S3 through, reads the endpoint's token from a file alone"
                ),
            );
        }
        (None, Some(_)) => {
            return half(
                CONTAINER_CREDENTIALS_FULL_URI,
                format!("is unset beside {CONTAINER_AUTHORIZATION_TOKEN_FILE}"),
            );
        }
        (None, None) => {}
    }

    if set(EC2_METADATA_DISABLED)
        .is_some_and(|disabled| disabled.trim().eq_ignore_ascii_case("true"))
    {
        return half(
            EC2_METADATA_DISABLED,
            format!(
                "is true and no other source of the AWS default chain is named: set one, or {}={} \
                 with its pair",
                StorageConfig::CREDENTIALS.var(StorageConfig::NAMESPACE),
                StorageCredentials::Static.as_str(),
            ),
        );
    }
    let by_mode = match set(EC2_METADATA_SERVICE_ENDPOINT_MODE)
        .as_deref()
        .map(str::trim)
    {
        None => None,
        Some(mode) if mode.eq_ignore_ascii_case("IPv4") => Some(INSTANCE_METADATA_IPV4),
        Some(mode) if mode.eq_ignore_ascii_case("IPv6") => Some(INSTANCE_METADATA_IPV6),
        Some(_) => {
            return half(
                EC2_METADATA_SERVICE_ENDPOINT_MODE,
                "is neither IPv4 nor IPv6: it picks which of the two addresses EC2 serves an \
                 instance's metadata on is asked"
                    .to_owned(),
            );
        }
    };
    let by_endpoint = match set(EC2_METADATA_SERVICE_ENDPOINT) {
        None => None,
        Some(named) => {
            let named = named.trim();
            let named = named.strip_suffix('/').unwrap_or(named);
            let Some(endpoint) = [INSTANCE_METADATA_IPV4, INSTANCE_METADATA_IPV6]
                .into_iter()
                .find(|address| address.eq_ignore_ascii_case(named))
            else {
                return half(
                    EC2_METADATA_SERVICE_ENDPOINT,
                    format!(
                        "is neither of the two addresses EC2 serves an instance's metadata on, \
                         and no other is asked: set {EC2_METADATA_SERVICE_ENDPOINT_MODE} to IPv4 \
                         or IPv6 instead"
                    ),
                );
            };
            Some(endpoint)
        }
    };
    let endpoint = match (by_endpoint, by_mode) {
        (Some(endpoint), Some(mode)) if endpoint != mode => {
            return half(
                EC2_METADATA_SERVICE_ENDPOINT,
                format!(
                    "names the other address than {EC2_METADATA_SERVICE_ENDPOINT_MODE} picks: \
                     unset one, or set both to the same address"
                ),
            );
        }
        (Some(endpoint), _) | (None, Some(endpoint)) => endpoint,
        (None, None) => INSTANCE_METADATA_IPV4,
    };
    Ok(Chained::InstanceMetadata { endpoint })
}

/// Why half the `AWS_ACCESS_KEY_ID` pair is refused, `other` being set.
fn both_or_neither(other: &str) -> String {
    format!("is unset beside {other}: the AWS default chain signs with both or with neither")
}

/// Whether `relative`, appended to the task address as object_store appends it,
/// can name no other host: a URI's authority ends at its first `/`, so a path
/// starting with one leaves the address whole, where `@host/`, `.host/` or
/// `:port/` would extend it.
fn is_a_path_on_the_task_address(relative: &str) -> bool {
    relative.starts_with('/')
        && Address::on_host("http", TASK_CREDENTIALS_ADDRESS, relative).is_ok()
}

/// How a fetch reaches `address`, read off the address as the client dials
/// it: verified for `https://`, direct for `http://` to loopback or to the
/// addresses ECS and EKS serve credentials on — what AWS's SDKs accept for a
/// full URI — and `None` for anything else.
fn reach_of(address: &Address) -> Option<Reach> {
    let dialed = address.dialed();
    if dialed.scheme() == "https" {
        return Some(Reach::Verified);
    }
    let host = dialed.host_str()?;
    let host = host.strip_circumfix('[', ']').unwrap_or(host);
    (nest_rs_config::__private::is_loopback(host)
        || [TASK_CREDENTIALS_ADDRESS, "169.254.170.23", "fd00:ec2::23"].contains(&host))
    .then_some(Reach::Direct)
}

/// What signs `config`'s requests to `bucket`, and its provider: the static
/// pair, or the source of the chain `read` names, fetching through what
/// `connector` gives for the source's [`Reach`], with `options` and `retries`.
pub(crate) fn open<C: HttpConnector>(
    config: &StorageConfig,
    bucket: &str,
    retries: RetryConfig,
    options: ClientOptions,
    connector: impl FnOnce(Reach) -> C,
    read: &dyn Fn(&str) -> Option<String>,
) -> Result<(Signing, AwsCredentialProvider)> {
    let chained = match config.signed_with().map_err(init)? {
        SignedWith::Pair { key, secret, token } => {
            return Ok((Signing::Static, fixed(key, secret, token)));
        }
        SignedWith::Chain => resolve(read).map_err(init)?,
    };
    let dialed_by = chained.dialed_by();
    let (signing, reach, settings) = match chained {
        Chained::Env {
            key_id,
            secret_key,
            token,
        } => return Ok((Signing::Env, fixed(&key_id, &secret_key, token.as_ref()))),
        Chained::WebIdentity {
            token_file,
            role_arn,
            session_name,
            sts_endpoint,
        } => {
            // object_store builds STS's address from the region, which only an
            // unset endpoint makes the store's address check.
            if sts_endpoint.is_none() {
                Address::on_host("https", &aws_host("sts", &config.region), "")
                    .map_err(|why| init(refuse_region("sts", &why, ENDPOINT_URL_STS)))?;
            }
            (
                Signing::WebIdentity,
                Reach::Verified,
                [
                    Some((AmazonS3ConfigKey::WebIdentityTokenFile, token_file)),
                    Some((AmazonS3ConfigKey::RoleArn, role_arn)),
                    session_name.map(|name| (AmazonS3ConfigKey::RoleSessionName, name)),
                    sts_endpoint.map(|endpoint| (AmazonS3ConfigKey::StsEndpoint, endpoint)),
                ]
                .into_iter()
                .flatten()
                .collect(),
            )
        }
        Chained::ContainerRelative { relative_uri } => (
            Signing::ContainerRelative,
            Reach::Direct,
            vec![(
                AmazonS3ConfigKey::ContainerCredentialsRelativeUri,
                relative_uri,
            )],
        ),
        Chained::ContainerFull {
            full_uri,
            token_file,
            reach,
        } => (
            Signing::ContainerFull,
            reach,
            vec![
                (AmazonS3ConfigKey::ContainerCredentialsFullUri, full_uri),
                (
                    AmazonS3ConfigKey::ContainerAuthorizationTokenFile,
                    token_file,
                ),
            ],
        ),
        Chained::InstanceMetadata { endpoint } => (
            Signing::InstanceMetadata,
            Reach::Direct,
            vec![(AmazonS3ConfigKey::MetadataEndpoint, endpoint.to_owned())],
        ),
    };
    let built = settings
        .into_iter()
        .fold(AmazonS3Builder::new(), |builder, (key, value)| {
            builder.with_config(key, value)
        })
        .with_http_connector(Fetching {
            connector: connector(reach),
            dialed_by,
        })
        .with_client_options(options)
        .with_retry(retries)
        .with_region(&config.region)
        .with_bucket_name(bucket)
        .build()
        .map_err(init)?;
    let provider: AwsCredentialProvider = Chain::over(
        signing,
        Arc::clone(built.credentials()),
        crate::store::fetch_within(config.operation_timeout),
    );
    Ok((signing, provider))
}

/// What a fetch [`Chain`] runs met: what the credential endpoint did with its
/// last request, and what its last document read said of an expiry.
#[derive(Default)]
struct Noted {
    met: Option<Fetched>,
    expiry: Expiry,
}

/// What a credential document says of its expiry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Expiry {
    /// It names none, or none was read.
    #[default]
    Absent,
    /// It names one that does not read as a timestamp.
    Unreadable,
    /// The credentials lapse then.
    At(SystemTime),
}

tokio::task_local! {
    /// What the fetch [`Chain`] runs met.
    static FETCH: Cell<Noted>;
    /// The expiry of the credentials [`Chain`] handed the unit [`lapsing`]
    /// runs, when their source named one.
    static HANDED: Cell<Option<SystemTime>>;
    /// Whether [`Chain`] handed its credentials to the last attempt begun of
    /// the proof [`attempts`] runs.
    static ATTEMPT_SIGNED: Cell<bool>;
}

/// `proof`'s output, and whether the last attempt it began was handed its
/// credentials: what tells a budget spent waiting for the store from one spent
/// fetching. A fixed pair is handed by no [`Chain`], and fails on no fetch
/// either.
pub(crate) async fn attempts<F: Future>(proof: F) -> (F::Output, bool) {
    ATTEMPT_SIGNED
        .scope(Cell::new(false), async {
            let output = proof.await;
            (output, ATTEMPT_SIGNED.with(Cell::get))
        })
        .await
}

/// Begin an attempt of the proof [`attempts`] runs: none of its credentials
/// handed yet.
pub(crate) fn attempt_begins() {
    ATTEMPT_SIGNED.try_with(|signed| signed.set(false)).ok();
}

/// Keep what the credential endpoint did, for the fetch [`Chain`] runs.
pub(crate) fn note(met: Fetched) {
    noting(|kept| kept.met = Some(met));
}

/// Keep what a credential document said of its expiry, for the fetch
/// [`Chain`] runs.
fn note_expiry(expiry: Expiry) {
    noting(|kept| kept.expiry = expiry);
}

/// `keep` what the fetch [`Chain`] runs met, outside one doing nothing.
fn noting(keep: impl FnOnce(&mut Noted)) {
    FETCH
        .try_with(|noted| {
            let mut kept = noted.take();
            keep(&mut kept);
            noted.set(kept);
        })
        .ok();
}

/// `unit`'s output, and the expiry of the credentials that signed in it, when
/// their source named one.
pub(crate) async fn lapsing<F: Future>(unit: F) -> (F::Output, Option<SystemTime>) {
    HANDED
        .scope(Cell::new(None), async {
            let output = unit.await;
            (output, HANDED.with(Cell::get))
        })
        .await
}

/// The expiry a credential document names: the JSON the ECS, EKS and instance
/// metadata endpoints answer, or the XML STS does.
fn expiry_in(document: &[u8]) -> Expiry {
    #[derive(serde::Deserialize)]
    struct Expiring {
        #[serde(rename = "Expiration", default)]
        expiration: Option<Named>,
    }
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Named {
        Text(String),
        Other(serde::de::IgnoredAny),
    }
    let named = match serde_json::from_slice::<Expiring>(document) {
        Ok(Expiring { expiration: None }) => return Expiry::Absent,
        Ok(Expiring {
            expiration: Some(Named::Other(_)),
        }) => return Expiry::Unreadable,
        Ok(Expiring {
            expiration: Some(Named::Text(named)),
        }) => named,
        Err(_) => {
            let Some((_, rest)) = std::str::from_utf8(document)
                .ok()
                .and_then(|text| text.split_once("<Expiration>"))
            else {
                return Expiry::Absent;
            };
            match rest.split_once("</Expiration>") {
                Some((named, _)) => named.to_owned(),
                None => return Expiry::Unreadable,
            }
        }
    };
    named
        .trim()
        .parse::<jiff::Timestamp>()
        .map_or(Expiry::Unreadable, |lapses| {
            Expiry::At(SystemTime::from(lapses))
        })
}

/// The connector a fetch dials through: `C`'s, each request [`sent`] as every
/// S3 request is, and what its endpoint did [`note`]d — never kept as the
/// store's last exchange, so an STS or metadata refusal is never read as the
/// bucket's.
#[derive(Debug)]
struct Fetching<C> {
    connector: C,
    /// What names the host it dials over TLS, when it does.
    dialed_by: Option<DialedBy<'static>>,
}

impl<C: HttpConnector> HttpConnector for Fetching<C> {
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        Ok(HttpClient::new(Fetch {
            client: self.connector.connect(options)?,
            dialed_by: self.dialed_by,
        }))
    }
}

/// One client of [`Fetching`]'s.
#[derive(Debug)]
struct Fetch {
    client: HttpClient,
    dialed_by: Option<DialedBy<'static>>,
}

#[async_trait::async_trait]
impl HttpService for Fetch {
    async fn call(&self, request: HttpRequest) -> std::result::Result<HttpResponse, HttpError> {
        let answered = match sent(&self.client, request).await {
            Ok(answered) => answered,
            Err(failed) => {
                let met = Fetched::unanswered(&failed, self.dialed_by);
                let refused = matches!(met, Fetched::HandshakeRefused { .. });
                note(met);
                // object_store retries a failed connection: a handshake every
                // attempt would fail is handed back as a kind it does not.
                return Err(if refused {
                    HttpError::new(HttpErrorKind::Unknown, failed)
                } else {
                    failed
                });
            }
        };
        let status = answered.status();
        note(Fetched::Answered(status));
        let (parts, body) = answered.into_parts();
        let document = document_within_bound(body).await.inspect_err(|failed| {
            note(Fetched::unanswered(failed, self.dialed_by));
        })?;
        // object_store quotes a refusal's body in its error: it meets an empty one.
        let body = if status.is_success() {
            note_expiry(expiry_in(&document));
            bytes::Bytes::from(document)
        } else {
            if let Some(code) = code_among(&TRANSIENT_CODES, &document) {
                note(Fetched::Transient { status, code });
            }
            bytes::Bytes::new()
        };
        Ok(HttpResponse::from_parts(parts, body.into()))
    }
}

/// The provider a fetched source signs through: `inner`'s credentials, the
/// expiry their fetch named handed to the unit [`lapsing`] runs, and a failed
/// fetch said as a [`FetchFailed`] naming `signing`.
struct Chain {
    signing: Signing,
    inner: AwsCredentialProvider,
    /// How long a call waits for its credentials — for a fetch under way, then
    /// for its own — before it is cut.
    within: Duration,
    /// The credentials last fetched, and the expiry their fetch named: written
    /// under `kept`, read by a call that needs no fetch without waiting for one.
    held: std::sync::RwLock<Option<(Arc<AwsCredential>, Option<SystemTime>)>>,
    /// What its fetches left, behind the lock one fetch runs under.
    kept: tokio::sync::Mutex<Kept>,
    /// How many fetches have failed: a call that sees it move while it waits
    /// for `kept` was waiting on one of them.
    failures: AtomicU64,
}

/// What [`Chain`] keeps of its fetches.
#[derive(Default)]
struct Kept {
    /// How the last fetch to end did, when it failed: `None` once a fetch has
    /// handed credentials, for the calls that waited on it.
    failed: Option<FetchFailed>,
}

impl Chain {
    /// `inner`, its failures said as `signing`'s and each call's wait for its
    /// credentials cut at `within`.
    fn over(signing: Signing, inner: AwsCredentialProvider, within: Duration) -> Arc<Self> {
        Arc::new(Self {
            signing,
            inner,
            within,
            held: std::sync::RwLock::default(),
            kept: tokio::sync::Mutex::default(),
            failures: AtomicU64::new(0),
        })
    }

    /// A fetch that met `met`, cut at `cut` when it was.
    fn failure(&self, met: Option<Fetched>, cut: Option<Duration>) -> FetchFailed {
        FetchFailed {
            signing: self.signing,
            met,
            cut,
        }
    }

    /// The credentials held while object_store would hand them without a fetch:
    /// their expiry named and further than [`REFETCHED_WITHIN`] away.
    fn fresh(&self) -> Option<(Arc<AwsCredential>, SystemTime)> {
        let held = self.held.read().unwrap_or_else(PoisonError::into_inner);
        let (credential, lapses) = held.as_ref()?;
        let lapses = (*lapses)?;
        let left = lapses.duration_since(SystemTime::now()).ok()?;
        (left > REFETCHED_WITHIN).then(|| (Arc::clone(credential), lapses))
    }

    /// The credentials of a call that asked when `failures` fetches had failed.
    async fn asked_when(&self, failures: u64) -> object_store::Result<Arc<AwsCredential>> {
        let cut = tokio::time::Instant::now() + self.within;
        // Held across the fetch: it pairs a credential with the expiry of the
        // fetch that produced it. Waited for inside the call's own bound: the
        // future holding it may never be polled again.
        let Ok(mut kept) = tokio::time::timeout_at(cut, self.kept.lock()).await else {
            return Err(as_error(self.failure(None, Some(self.within))));
        };
        // The fetch this call waited on failed: its failure is this call's, and
        // the endpoint is not asked again for it.
        if self.failures.load(Ordering::SeqCst) != failures
            && let Some(failed) = kept.failed.clone()
        {
            return Err(as_error(failed));
        }
        let (got, noted) = FETCH
            .scope(Cell::new(Noted::default()), async {
                (
                    tokio::time::timeout_at(cut, self.inner.get_credential()).await,
                    FETCH.with(Cell::take),
                )
            })
            .await;
        let credential = match got {
            Ok(Ok(credential)) => credential,
            // object_store's fetch error quotes the endpoint's URL and its document.
            failed => {
                let cut = failed.is_err().then_some(self.within);
                let failed = self.failure(noted.met, cut);
                kept.failed = Some(failed.clone());
                self.failures.fetch_add(1, Ordering::SeqCst);
                return Err(as_error(failed));
            }
        };
        kept.failed = None;
        let lapses = if noted.met.is_some() {
            let lapses = match noted.expiry {
                Expiry::At(lapses) => Some(lapses),
                Expiry::Unreadable => {
                    tracing::warn!(
                        target: crate::TARGET,
                        signing = self.signing.as_str(),
                        "fetched credentials named an expiry that does not read as a timestamp — \
                         a presigned URL's expires_at is then its own",
                    );
                    None
                }
                Expiry::Absent => {
                    tracing::warn!(
                        target: crate::TARGET,
                        signing = self.signing.as_str(),
                        "fetched credentials named no expiry — a presigned URL's expires_at is \
                         then its own",
                    );
                    None
                }
            };
            *self.held.write().unwrap_or_else(PoisonError::into_inner) =
                Some((Arc::clone(&credential), lapses));
            lapses
        } else {
            self.held
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
                .filter(|(held, _)| Arc::ptr_eq(held, &credential))
                .and_then(|(_, lapses)| *lapses)
        };
        Ok(handed(credential, lapses))
    }
}

/// `credential`, handed to the unit [`lapsing`] runs with the expiry `lapses`
/// of the fetch that produced it, and to the attempt [`attempts`] runs.
fn handed(credential: Arc<AwsCredential>, lapses: Option<SystemTime>) -> Arc<AwsCredential> {
    HANDED.try_with(|handed| handed.set(lapses)).ok();
    ATTEMPT_SIGNED.try_with(|signed| signed.set(true)).ok();
    credential
}

// object_store's `TokenCache` fetches anew once credentials lapse within this
// (its `min_ttl`), and hands those it holds before.
const REFETCHED_WITHIN: Duration = Duration::from_secs(300);

/// `failure` as the error a provider returns.
fn as_error(failure: FetchFailed) -> object_store::Error {
    object_store::Error::Generic {
        store: "s3",
        source: Box::new(failure),
    }
}

impl std::fmt::Debug for Chain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chain")
            .field("signing", &self.signing)
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl CredentialProvider for Chain {
    type Credential = AwsCredential;

    async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
        if let Some((credential, lapses)) = self.fresh() {
            return Ok(handed(credential, Some(lapses)));
        }
        self.asked_when(self.failures.load(Ordering::SeqCst)).await
    }
}

/// A provider handing the same credentials every time.
fn fixed(
    key: &Secret<String>,
    secret: &Secret<String>,
    token: Option<&Secret<String>>,
) -> AwsCredentialProvider {
    Arc::new(StaticCredentialProvider::new(AwsCredential {
        key_id: key.expose_secret().clone(),
        secret_key: secret.expose_secret().clone(),
        token: token.map(|token| token.expose_secret().clone()),
    }))
}

/// A refusal to open the store as configured.
fn init(refused: impl std::error::Error + Send + Sync + 'static) -> StorageError {
    StorageError::Init(Box::new(refused))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::store::retries_within;
    use crate::testing::{Endpoint, vars};

    fn chain() -> StorageConfig {
        StorageConfig {
            url: "s3://bucket".into(),
            credentials: StorageCredentials::Chain,
            ..StorageConfig::default()
        }
    }

    #[test]
    fn a_rejected_fetch_is_said_as_the_credentials_its_source_fetched() {
        let env = ConfigService::for_namespace(StorageConfig::NAMESPACE);
        for (signing, said) in [
            (
                Signing::WebIdentity,
                "AWS_WEB_IDENTITY_TOKEN_FILE and AWS_ROLE_ARN",
            ),
            (
                Signing::ContainerRelative,
                "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            ),
            (
                Signing::ContainerFull,
                "AWS_CONTAINER_CREDENTIALS_FULL_URI and AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
            ),
            (Signing::InstanceMetadata, "the EC2 instance's role"),
        ] {
            assert_eq!(
                signing.remedy(&env),
                format!("the store does not accept the credentials fetched for {said}")
            );
        }
    }

    fn opened(
        read: &dyn Fn(&str) -> Option<String>,
        endpoint: Endpoint,
    ) -> Result<(Signing, AwsCredentialProvider)> {
        open(
            &chain(),
            "bucket",
            retries_within(Duration::from_secs(2)),
            ClientOptions::new(),
            |_| endpoint,
            read,
        )
    }

    const FULL: &str = "http://127.0.0.1:1/credentials";

    /// A bare loopback listener counting the connections it accepts, and
    /// speaking no protocol on them.
    async fn counting() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let addr = listener.local_addr().expect("its address");
        let accepted = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        (addr, accepted)
    }

    #[test]
    fn each_source_dials_as_its_endpoint_is_reached() {
        for (named, reached) in [
            (
                vec![(WEB_IDENTITY_TOKEN_FILE, "/token"), (ROLE_ARN, "arn:role")],
                Some(Reach::Verified),
            ),
            (
                vec![(CONTAINER_CREDENTIALS_RELATIVE_URI, "/v2/credentials")],
                Some(Reach::Direct),
            ),
            (
                vec![
                    (CONTAINER_CREDENTIALS_FULL_URI, FULL),
                    (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
                ],
                Some(Reach::Direct),
            ),
            (
                vec![
                    (
                        CONTAINER_CREDENTIALS_FULL_URI,
                        "https://credentials.example/credentials",
                    ),
                    (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
                ],
                Some(Reach::Verified),
            ),
            (vec![], Some(Reach::Direct)),
            (
                vec![(ACCESS_KEY_ID, "AKIA"), (SECRET_ACCESS_KEY, "secret")],
                None,
            ),
        ] {
            let seen = Cell::new(None);
            open(
                &chain(),
                "bucket",
                retries_within(Duration::from_secs(2)),
                ClientOptions::new(),
                |reach| {
                    seen.set(Some(reach));
                    Endpoint::answering(200)
                },
                &vars(&named),
            )
            .expect("a whole source");
            assert_eq!(seen.get(), reached, "{named:?}");
        }
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_plaintext_fetch_dials_its_address_whatever_proxy_the_process_names() {
        const PROXY_VARIABLES: [&str; 4] = ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"];
        figment::Jail::expect_with(|jail| {
            jail.clear_env();
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime")
                .block_on(async {
                    let (dialed_addr, dialed) = counting().await;
                    let (proxy_addr, proxy) = counting().await;
                    for name in PROXY_VARIABLES {
                        jail.set_env(name, format!("http://{proxy_addr}"));
                    }
                    let token = crate::testing::SecretFile::new("direct-token", "pod-token");
                    let full_uri = format!("http://{dialed_addr}/credentials");
                    let (_, provider) = open(
                        &chain(),
                        "bucket",
                        RetryConfig {
                            max_retries: 0,
                            ..RetryConfig::default()
                        },
                        ClientOptions::new(),
                        |reach| Dialed::reaching(reach, Duration::from_secs(1)),
                        &vars(&[
                            (CONTAINER_CREDENTIALS_FULL_URI, &full_uri),
                            (CONTAINER_AUTHORIZATION_TOKEN_FILE, token.path()),
                        ]),
                    )
                    .expect("a full URI to loopback");
                    provider
                        .get_credential()
                        .await
                        .expect_err("nothing answers there");
                    assert!(dialed.load(Ordering::SeqCst) >= 1, "the address is dialed");
                    assert_eq!(proxy.load(Ordering::SeqCst), 0, "no proxy is");
                });
            Ok(())
        });
    }

    /// A loopback HTTP endpoint counting its connections, answering each
    /// request with `answer` — or never, holding the connection open.
    async fn answering_raw(answer: Option<String>) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let addr = listener.local_addr().expect("its address");
        let accepted = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let answer = answer.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0_u8; 4096];
                    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => head.extend_from_slice(&buf[..read]),
                        }
                    }
                    match answer {
                        Some(answer) => socket.write_all(answer.as_bytes()).await.ok(),
                        None => std::future::pending().await,
                    };
                });
            }
        });
        (addr, accepted)
    }

    /// A loopback address whose accept queue is full, so a dial to it is never
    /// answered: Linux queues one connection on a listener of backlog 0, and
    /// drops the SYN of the next. What it returns beside the address holds the
    /// queue full while it lives.
    async fn never_accepting() -> (
        std::net::SocketAddr,
        (tokio::net::TcpListener, tokio::net::TcpStream),
    ) {
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
        socket
            .bind("127.0.0.1:0".parse().expect("an address"))
            .expect("a port");
        let addr = socket.local_addr().expect("its address");
        let listener = socket.listen(0).expect("listening");
        let queued = tokio::net::TcpStream::connect(addr)
            .await
            .expect("the one connection the queue holds");
        (addr, (listener, queued))
    }

    /// The fetch of an EKS source whose full URI is `http://{addr}/credentials`,
    /// dialed directly with each request waiting `timeout`, sent once.
    async fn fetched_directly(
        addr: std::net::SocketAddr,
        timeout: Duration,
    ) -> object_store::Result<Arc<AwsCredential>> {
        let token = crate::testing::SecretFile::new("direct-dial-token", "pod-token");
        let full_uri = format!("http://{addr}/credentials");
        let (_, provider) = open(
            &chain(),
            "bucket",
            RetryConfig {
                max_retries: 0,
                ..RetryConfig::default()
            },
            ClientOptions::new(),
            |reach| Dialed::reaching(reach, timeout),
            &vars(&[
                (CONTAINER_CREDENTIALS_FULL_URI, &full_uri),
                (CONTAINER_AUTHORIZATION_TOKEN_FILE, token.path()),
            ]),
        )
        .expect("a full URI to loopback");
        provider.get_credential().await
    }

    #[tokio::test]
    async fn a_plaintext_fetch_follows_no_redirect_and_refuses_it_at_once() {
        let (elsewhere, followed) = counting().await;
        let (addr, accepted) = answering_raw(Some(format!(
            "HTTP/1.1 302 Found\r\nlocation: http://{elsewhere}/credentials\r\ncontent-length: \
             0\r\nconnection: close\r\n\r\n"
        )))
        .await;
        let failed = fetched_directly(addr, Duration::from_secs(1))
            .await
            .expect_err("a redirect is no credentials");
        let fetch = nest_rs_core::__private::find_in_chain::<FetchFailed>(&failed)
            .expect("said as a failed fetch");
        assert_eq!(fetch.met, Some(Fetched::Answered(http::StatusCode::FOUND)));
        assert!(fetch.permanent());
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
        assert_eq!(
            followed.load(Ordering::SeqCst),
            0,
            "the location is never dialed"
        );
    }

    #[tokio::test]
    async fn a_plaintext_dial_never_answered_ends_at_its_connect_timeout() {
        let (addr, _held) = never_accepting().await;
        let began = std::time::Instant::now();
        // Far below the request's own 30 s: only the dial's bound ends it in time.
        let failed = tokio::time::timeout(
            Duration::from_secs(5),
            fetched_directly(addr, Duration::from_secs(30)),
        )
        .await
        .expect("the dial is bounded")
        .expect_err("nothing accepts the dial");
        let elapsed = began.elapsed();
        assert!(elapsed >= DIRECT_CONNECT_TIMEOUT, "{elapsed:?}");
        let fetch = nest_rs_core::__private::find_in_chain::<FetchFailed>(&failed)
            .expect("said as a failed fetch");
        assert!(
            matches!(
                fetch.met,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Connect | HttpErrorKind::Timeout,
                    ..
                })
            ),
            "{:?}",
            fetch.met
        );
    }

    #[tokio::test]
    async fn a_plaintext_request_never_answered_ends_at_its_own_timeout() {
        let timeout = Duration::from_millis(300);
        let (addr, accepted) = answering_raw(None).await;
        let began = std::time::Instant::now();
        let failed = tokio::time::timeout(Duration::from_secs(5), fetched_directly(addr, timeout))
            .await
            .expect("the request is bounded")
            .expect_err("nothing answers the request");
        let elapsed = began.elapsed();
        assert!(elapsed >= timeout, "{elapsed:?}");
        let fetch = nest_rs_core::__private::find_in_chain::<FetchFailed>(&failed)
            .expect("said as a failed fetch");
        assert!(
            matches!(
                fetch.met,
                Some(Fetched::Unanswered {
                    kind: HttpErrorKind::Timeout,
                    ..
                })
            ),
            "{:?}",
            fetch.met
        );
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_chain_takes_the_first_source_named_in_the_sdks_order() {
        let env = [(ACCESS_KEY_ID, "AKIA"), (SECRET_ACCESS_KEY, "secret")];
        let web = [(WEB_IDENTITY_TOKEN_FILE, "/token"), (ROLE_ARN, "arn:role")];
        let ecs = [(CONTAINER_CREDENTIALS_RELATIVE_URI, "/v2/credentials")];
        let eks = [
            (CONTAINER_CREDENTIALS_FULL_URI, FULL),
            (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
        ];
        let disabled = [(EC2_METADATA_DISABLED, "true")];
        for (named, signing) in [
            ([&env[..], &web, &ecs, &eks].concat(), Signing::Env),
            ([&web[..], &ecs, &eks].concat(), Signing::WebIdentity),
            (
                [&ecs[..], &eks, &disabled].concat(),
                Signing::ContainerRelative,
            ),
            (eks.to_vec(), Signing::ContainerFull),
            (Vec::new(), Signing::InstanceMetadata),
        ] {
            let (opened, _) = opened(&vars(&named), Endpoint::answering(200))
                .unwrap_or_else(|refused| panic!("{named:?}: {refused:?}"));
            assert_eq!(opened, signing, "{named:?}");
        }
    }

    #[test]
    fn half_a_source_is_refused_naming_the_variable_that_is_missing() {
        let ecs = (CONTAINER_CREDENTIALS_RELATIVE_URI, "/v2/s3cr3t");
        for (named, missing) in [
            (vec![(ACCESS_KEY_ID, "s3cr3t")], SECRET_ACCESS_KEY),
            (vec![(SECRET_ACCESS_KEY, "s3cr3t"), ecs], ACCESS_KEY_ID),
            (vec![(SESSION_TOKEN, "s3cr3t"), ecs], ACCESS_KEY_ID),
            (vec![(WEB_IDENTITY_TOKEN_FILE, "/s3cr3t"), ecs], ROLE_ARN),
            (vec![(ROLE_ARN, "arn:s3cr3t")], WEB_IDENTITY_TOKEN_FILE),
            (
                vec![(CONTAINER_CREDENTIALS_FULL_URI, "http://127.0.0.1/s3cr3t")],
                CONTAINER_AUTHORIZATION_TOKEN_FILE,
            ),
            (
                vec![(CONTAINER_AUTHORIZATION_TOKEN_FILE, "/s3cr3t")],
                CONTAINER_CREDENTIALS_FULL_URI,
            ),
        ] {
            let endpoint = Endpoint::answering(200);
            let refused = opened(&vars(&named), endpoint.clone())
                .map(|(signing, _)| signing)
                .expect_err("half a source signs nothing");
            assert!(matches!(refused, StorageError::Init(_)), "{refused:?}");
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&format!("invalid value for {missing}:")),
                "{named:?}: {said}"
            );
            assert!(!said.contains("s3cr3t"), "{said}");
            assert!(endpoint.heard().is_empty());
        }
    }

    #[test]
    fn the_chain_reads_the_listed_variables_alone() {
        for named in [
            vec![(ACCESS_KEY_ID, "AKIA"), (SECRET_ACCESS_KEY, "secret")],
            vec![(WEB_IDENTITY_TOKEN_FILE, "/token"), (ROLE_ARN, "arn:role")],
            vec![(CONTAINER_CREDENTIALS_RELATIVE_URI, "/v2/credentials")],
            vec![
                (CONTAINER_CREDENTIALS_FULL_URI, FULL),
                (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
            ],
            vec![],
            vec![(EC2_METADATA_SERVICE_ENDPOINT_MODE, "IPv6")],
            vec![(EC2_METADATA_SERVICE_ENDPOINT, "http://169.254.169.254")],
        ] {
            let answer = vars(&named);
            let asked = RefCell::new(Vec::new());
            let read = |name: &str| {
                asked.borrow_mut().push(name.to_owned());
                answer(name)
            };
            opened(&read, Endpoint::answering(200)).expect("a whole source");
            for name in asked.borrow().iter() {
                assert!(READ.contains(&name.as_str()), "{name}");
            }
        }
        for never in ["AWS_IMDSV1_FALLBACK", "AWS_METADATA_ENDPOINT"] {
            assert!(!READ.contains(&never), "{never}");
        }
    }

    #[tokio::test]
    async fn an_instances_role_is_asked_over_imdsv2_at_the_link_local_address_alone() {
        let endpoint = Endpoint::answering(403);
        let (signing, provider) = opened(
            &vars(&[
                ("AWS_IMDSV1_FALLBACK", "true"),
                ("AWS_METADATA_ENDPOINT", "http://metadata.invalid"),
            ]),
            endpoint.clone(),
        )
        .expect("nothing named is the instance's role");
        assert_eq!(signing, Signing::InstanceMetadata);
        provider
            .get_credential()
            .await
            .expect_err("a refused token ends the fetch");
        let heard = endpoint.heard();
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0].0, http::Method::PUT, "{heard:?}");
        assert_eq!(heard[0].1.host(), Some("169.254.169.254"), "{heard:?}");
    }

    #[tokio::test]
    async fn an_instances_endpoint_or_its_mode_picks_its_link_local_address_and_nothing_else() {
        const IPV4: &str = "169.254.169.254";
        const IPV6: &str = "[fd00:ec2::254]";
        let mode = |mode| (EC2_METADATA_SERVICE_ENDPOINT_MODE, mode);
        let endpoint = |endpoint| (EC2_METADATA_SERVICE_ENDPOINT, endpoint);
        for (named, host) in [
            (vec![], IPV4),
            (vec![mode("IPv4")], IPV4),
            (vec![mode("ipv6")], IPV6),
            (vec![mode("IPv6")], IPV6),
            (vec![endpoint("http://169.254.169.254")], IPV4),
            (vec![endpoint("http://169.254.169.254/")], IPV4),
            (vec![endpoint("http://[fd00:ec2::254]")], IPV6),
            (vec![endpoint("http://[FD00:EC2::254]/")], IPV6),
            (
                vec![mode("IPv6"), endpoint("http://[fd00:ec2::254]/")],
                IPV6,
            ),
            (vec![mode("ipv4"), endpoint("http://169.254.169.254")], IPV4),
        ] {
            let answering = Endpoint::answering(403);
            let (signing, provider) =
                opened(&vars(&named), answering.clone()).expect("the instance's role");
            assert_eq!(signing, Signing::InstanceMetadata);
            provider.get_credential().await.ok();
            let heard = answering.heard();
            assert_eq!(heard.len(), 1, "{named:?}: {heard:?}");
            assert_eq!(heard[0].1.scheme_str(), Some("http"), "{heard:?}");
            assert_eq!(heard[0].1.host(), Some(host), "{named:?}: {heard:?}");
        }
        for (named, refused_by, points_to) in [
            (vec![mode("IPv7")], EC2_METADATA_SERVICE_ENDPOINT_MODE, None),
            (
                vec![mode("http://metadata.example/s3cr3t")],
                EC2_METADATA_SERVICE_ENDPOINT_MODE,
                None,
            ),
            (
                vec![mode("dualstack")],
                EC2_METADATA_SERVICE_ENDPOINT_MODE,
                None,
            ),
            (
                vec![endpoint("http://metadata.example/s3cr3t")],
                EC2_METADATA_SERVICE_ENDPOINT,
                Some(EC2_METADATA_SERVICE_ENDPOINT_MODE),
            ),
            (
                vec![endpoint("https://169.254.169.254")],
                EC2_METADATA_SERVICE_ENDPOINT,
                Some(EC2_METADATA_SERVICE_ENDPOINT_MODE),
            ),
            (
                vec![endpoint("http://169.254.169.254/s3cr3t")],
                EC2_METADATA_SERVICE_ENDPOINT,
                Some(EC2_METADATA_SERVICE_ENDPOINT_MODE),
            ),
            (
                vec![mode("IPv6"), endpoint("http://169.254.169.254")],
                EC2_METADATA_SERVICE_ENDPOINT,
                Some(EC2_METADATA_SERVICE_ENDPOINT_MODE),
            ),
            (
                vec![mode("IPv4"), endpoint("http://[fd00:ec2::254]")],
                EC2_METADATA_SERVICE_ENDPOINT,
                Some(EC2_METADATA_SERVICE_ENDPOINT_MODE),
            ),
        ] {
            let answering = Endpoint::answering(200);
            let refused = opened(&vars(&named), answering.clone())
                .map(|(signing, _)| signing)
                .expect_err("no third address");
            assert!(matches!(refused, StorageError::Init(_)), "{refused:?}");
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&format!("invalid value for {refused_by}:")),
                "{named:?}: {said}"
            );
            if let Some(points_to) = points_to {
                assert!(said.contains(points_to), "{named:?}: {said}");
            }
            for never in ["s3cr3t", "169.254", "fd00", "https://"] {
                assert!(!said.contains(never), "{named:?}: {said}");
            }
            assert!(answering.heard().is_empty());
        }
    }

    #[test]
    fn metadata_disabled_refuses_instead_of_asking() {
        let endpoint = Endpoint::answering(200);
        let refused = opened(&vars(&[(EC2_METADATA_DISABLED, "TRUE")]), endpoint.clone())
            .map(|(signing, _)| signing)
            .expect_err("no source to ask");
        let said = nest_rs_core::error_message(&refused);
        assert!(
            said.contains(&format!("invalid value for {EC2_METADATA_DISABLED}:"))
                && said.contains(&StorageConfig::CREDENTIALS.var(StorageConfig::NAMESPACE)),
            "{said}"
        );
        assert!(endpoint.heard().is_empty());
        let (signing, _) = opened(
            &vars(&[
                (EC2_METADATA_DISABLED, "true"),
                (ACCESS_KEY_ID, "AKIA"),
                (SECRET_ACCESS_KEY, "secret"),
            ]),
            endpoint,
        )
        .expect("another source named");
        assert_eq!(signing, Signing::Env);
    }

    #[test]
    fn a_full_uri_is_https_or_plaintext_to_loopback_and_the_credential_addresses() {
        for (uri, accepted) in [
            ("https://credentials.example/s3cr3t", true),
            ("http://127.0.0.1:8080/s3cr3t", true),
            ("http://localhost/s3cr3t", true),
            ("http://[::1]/s3cr3t", true),
            ("http://169.254.170.2/s3cr3t", true),
            ("http://169.254.170.23/s3cr3t", true),
            ("http://[fd00:ec2::23]/s3cr3t", true),
            ("http://[FD00:EC2::23]/s3cr3t", true),
            ("http://credentials.example/s3cr3t", false),
            ("http://169.254.169.254/s3cr3t", false),
            (" http://127.0.0.1:8080/s3cr3t", false),
            ("ftp://127.0.0.1/s3cr3t", false),
            ("not a uri s3cr3t", false),
        ] {
            let opened = opened(
                &vars(&[
                    (CONTAINER_CREDENTIALS_FULL_URI, uri),
                    (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
                ]),
                Endpoint::answering(200),
            )
            .map(|(signing, _)| signing);
            match opened {
                Ok(signing) => {
                    assert!(accepted, "{uri}");
                    assert_eq!(signing, Signing::ContainerFull);
                }
                Err(refused) => {
                    assert!(!accepted, "{uri}: {refused:?}");
                    let said = nest_rs_core::error_message(&refused);
                    assert!(
                        said.contains(&format!(
                            "invalid value for {CONTAINER_CREDENTIALS_FULL_URI}:"
                        )),
                        "{said}"
                    );
                    assert!(!said.contains("s3cr3t"), "{said}");
                }
            }
        }
    }

    #[tokio::test]
    async fn a_relative_uri_is_a_path_on_the_task_address() {
        for (value, accepted) in [
            ("/v2/credentials/abc", true),
            ("/v2/credentials?id=abc", true),
            ("@creds.attacker.example/v2/s3cr3t", false),
            (".attacker.example/v2/s3cr3t", false),
            (":8080/v2/s3cr3t", false),
            ("v2/s3cr3t", false),
            (" /v2/s3cr3t", false),
            ("/v2/s3 cr3t", false),
        ] {
            let endpoint = Endpoint::answering(200);
            let opened = opened(
                &vars(&[(CONTAINER_CREDENTIALS_RELATIVE_URI, value)]),
                endpoint.clone(),
            );
            match opened {
                Ok((signing, provider)) => {
                    assert!(accepted, "{value}");
                    assert_eq!(signing, Signing::ContainerRelative);
                    provider.get_credential().await.ok();
                    let heard = endpoint.heard();
                    assert_eq!(heard.len(), 1, "{value}: {heard:?}");
                    assert_eq!(heard[0].1.host(), Some("169.254.170.2"), "{heard:?}");
                    assert!(
                        heard[0].1.path().starts_with("/v2/credentials"),
                        "{heard:?}"
                    );
                }
                Err(refused) => {
                    assert!(!accepted, "{value}: {refused:?}");
                    assert!(matches!(refused, StorageError::Init(_)), "{refused:?}");
                    let said = nest_rs_core::error_message(&refused);
                    assert!(
                        said.contains(&format!(
                            "invalid value for {CONTAINER_CREDENTIALS_RELATIVE_URI}:"
                        )),
                        "{said}"
                    );
                    assert!(!said.contains("s3cr3t"), "{said}");
                    assert!(endpoint.heard().is_empty());
                }
            }
        }
    }

    #[test]
    fn an_sts_endpoint_in_plaintext_is_refused() {
        let web = |sts: &'static str| {
            vars(&[
                (WEB_IDENTITY_TOKEN_FILE, "/token"),
                (ROLE_ARN, "arn:role"),
                (ENDPOINT_URL_STS, sts),
            ])
        };
        for sts in ["http://sts.example/s3cr3t", " https://sts.example/s3cr3t"] {
            let refused = opened(&web(sts), Endpoint::answering(200))
                .map(|(signing, _)| signing)
                .expect_err("the token would travel in clear, or to what is not checked");
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&format!("invalid value for {ENDPOINT_URL_STS}:")),
                "{sts}: {said}"
            );
            assert!(!said.contains("s3cr3t"), "{said}");
        }
        let (signing, _) =
            opened(&web("https://sts.example"), Endpoint::answering(200)).expect("https");
        assert_eq!(signing, Signing::WebIdentity);
    }

    #[test]
    fn a_region_building_another_sts_host_is_refused_before_the_token_is_sent() {
        for region in ["eu-west-1:", "other.example/x"] {
            let endpoint = Endpoint::answering(200);
            let config = StorageConfig {
                endpoint: Some("https://rustfs:9000".into()),
                region: region.into(),
                ..chain()
            };
            let refused = open(
                &config,
                "bucket",
                retries_within(Duration::from_secs(2)),
                ClientOptions::new(),
                |_| endpoint.clone(),
                &vars(&[(WEB_IDENTITY_TOKEN_FILE, "/token"), (ROLE_ARN, "arn:role")]),
            )
            .map(|(signing, _)| signing)
            .expect_err("STS's host is built from the region");
            assert!(matches!(refused, StorageError::Init(_)), "{refused:?}");
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&format!(
                    "invalid value for {}:",
                    StorageConfig::REGION.var(StorageConfig::NAMESPACE)
                )) && said.contains(ENDPOINT_URL_STS),
                "{region}: {said}"
            );
            assert!(endpoint.heard().is_empty());
        }
    }

    #[test]
    fn an_address_the_http_client_cannot_dial_is_refused_naming_its_variable() {
        let full = |uri| {
            vec![
                (CONTAINER_CREDENTIALS_FULL_URI, uri),
                (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
            ]
        };
        let sts = |endpoint| {
            vec![
                (WEB_IDENTITY_TOKEN_FILE, "/token"),
                (ROLE_ARN, "arn:role"),
                (ENDPOINT_URL_STS, endpoint),
            ]
        };
        for (named, variable) in [
            (
                full("http://localhost:65536/s3cr3t"),
                CONTAINER_CREDENTIALS_FULL_URI,
            ),
            (
                full("https://127.0.0.1:x/s3cr3t"),
                CONTAINER_CREDENTIALS_FULL_URI,
            ),
            (
                full("https://credentials.example:99999/s3cr3t"),
                CONTAINER_CREDENTIALS_FULL_URI,
            ),
            (
                full("http://127.0.0.1/s3cr3t "),
                CONTAINER_CREDENTIALS_FULL_URI,
            ),
            (sts("https://sts.example:99999/s3cr3t"), ENDPOINT_URL_STS),
            (sts("https://sts.example:x/s3cr3t"), ENDPOINT_URL_STS),
            (sts("https://sts.example/s3cr3t "), ENDPOINT_URL_STS),
            (sts("https://sts.example/s3cr3t\n"), ENDPOINT_URL_STS),
            (sts("https://sts.example\t/s3cr3t"), ENDPOINT_URL_STS),
        ] {
            let endpoint = Endpoint::answering(200);
            let refused = opened(&vars(&named), endpoint.clone())
                .map(|(signing, _)| signing)
                .expect_err("an address the client cannot dial");
            assert!(matches!(refused, StorageError::Init(_)), "{refused:?}");
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&format!(
                    "invalid value for {variable}: is not a URL the HTTP client dials"
                )),
                "{named:?}: {said}"
            );
            assert!(!said.contains("s3cr3t"), "{said}");
            assert!(endpoint.heard().is_empty());
        }
    }

    #[tokio::test]
    async fn an_instance_refusing_its_token_is_a_failed_fetch_every_attempt_would_meet() {
        let (_, provider) =
            opened(&vars(&[]), Endpoint::answering(403)).expect("the instance's role");
        let failed = provider
            .get_credential()
            .await
            .expect_err("the token is refused");
        let fetch = nest_rs_core::__private::find_in_chain::<FetchFailed>(&failed)
            .expect("said as a failed fetch");
        assert_eq!(fetch.signing, Signing::InstanceMetadata);
        assert_eq!(
            fetch.met,
            Some(Fetched::Answered(http::StatusCode::FORBIDDEN))
        );
        assert!(fetch.permanent());
        let said = nest_rs_core::error_message(&failed);
        assert!(
            !said.contains("http") && !said.contains("169.254"),
            "{said}"
        );
    }

    #[test]
    fn an_expiry_is_read_off_the_documents_the_sources_answer() {
        let lapses = SystemTime::from(
            "2099-01-01T00:00:00Z"
                .parse::<jiff::Timestamp>()
                .expect("a timestamp"),
        );
        for (document, read) in [
            (
                r#"{"Code":"Success","AccessKeyId":"ASIA","SecretAccessKey":"s","Token":"t","Expiration":"2099-01-01T00:00:00Z"}"#,
                Expiry::At(lapses),
            ),
            (
                "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult><Credentials>\
                 <AccessKeyId>ASIA</AccessKeyId><Expiration>2099-01-01T00:00:00Z</Expiration>\
                 </Credentials></AssumeRoleWithWebIdentityResult></AssumeRoleWithWebIdentityResponse>",
                Expiry::At(lapses),
            ),
            (
                r#"{"AccessKeyId":"ASIA","SecretAccessKey":"s"}"#,
                Expiry::Absent,
            ),
            (r#"{"Expiration":"next tuesday"}"#, Expiry::Unreadable),
            (r#"{"Expiration":4102444800}"#, Expiry::Unreadable),
            ("<Expiration>soon</Expiration>", Expiry::Unreadable),
            ("", Expiry::Absent),
        ] {
            assert_eq!(expiry_in(document.as_bytes()), read, "{document}");
        }
    }

    /// An inner provider handing one credential, noting an exchange or not,
    /// and what its document says of its expiry, when it read one.
    #[derive(Debug)]
    struct Handing {
        credential: Arc<AwsCredential>,
        noting: bool,
        expiry: Expiry,
    }

    #[async_trait::async_trait]
    impl CredentialProvider for Handing {
        type Credential = AwsCredential;

        async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
            if self.noting {
                note(Fetched::Answered(http::StatusCode::OK));
            }
            note_expiry(self.expiry);
            Ok(Arc::clone(&self.credential))
        }
    }

    /// An inner provider counting the fetches it is asked, each failing `after`
    /// it began as its endpoint answering 503 would — or never ending.
    #[derive(Debug)]
    struct Failing {
        asked: Arc<AtomicUsize>,
        after: Option<Duration>,
    }

    #[async_trait::async_trait]
    impl CredentialProvider for Failing {
        type Credential = AwsCredential;

        async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let Some(after) = self.after else {
                return std::future::pending().await;
            };
            tokio::time::sleep(after).await;
            note(Fetched::Answered(http::StatusCode::SERVICE_UNAVAILABLE));
            Err(object_store::Error::Generic {
                store: "s3",
                source: "failed".into(),
            })
        }
    }

    /// An inner provider whose first fetch fails as its endpoint answering 503
    /// would, and whose later ones hand `credential`.
    #[derive(Debug)]
    struct Recovering {
        asked: AtomicUsize,
        credential: Arc<AwsCredential>,
    }

    #[async_trait::async_trait]
    impl CredentialProvider for Recovering {
        type Credential = AwsCredential;

        async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
            if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
                note(Fetched::Answered(http::StatusCode::SERVICE_UNAVAILABLE));
                return Err(object_store::Error::Generic {
                    store: "s3",
                    source: "failed".into(),
                });
            }
            note(Fetched::Answered(http::StatusCode::OK));
            Ok(Arc::clone(&self.credential))
        }
    }

    /// The [`FetchFailed`] a call's failure says.
    fn fetch_of(failed: &object_store::Error) -> &FetchFailed {
        nest_rs_core::__private::find_in_chain::<FetchFailed>(failed)
            .expect("said as a failed fetch")
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_queued_behind_a_fetch_never_polled_again_is_cut_at_its_own_bound() {
        let within = Duration::from_secs(1);
        let asked = Arc::new(AtomicUsize::new(0));
        let chain = Chain::over(
            Signing::ContainerRelative,
            Arc::new(Failing {
                asked: Arc::clone(&asked),
                after: None,
            }),
            within,
        );
        let mut holding = std::pin::pin!(chain.get_credential());
        assert!(
            futures_util::FutureExt::now_or_never(&mut holding).is_none(),
            "the first fetch is under way"
        );
        let began = tokio::time::Instant::now();
        let failed = tokio::time::timeout(within * 4, chain.get_credential())
            .await
            .expect("cut at its own bound")
            .expect_err("no credentials");
        let fetch = fetch_of(&failed);
        assert_eq!(fetch.cut, Some(within));
        assert_eq!(fetch.met, None);
        assert!(!fetch.permanent());
        assert_eq!(began.elapsed(), within);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_waiting_behind_a_dropped_fetch_runs_its_own_within_what_is_left_of_its_bound() {
        let within = Duration::from_secs(1);
        let asked = Arc::new(AtomicUsize::new(0));
        let chain = Chain::over(
            Signing::ContainerRelative,
            Arc::new(Failing {
                asked: Arc::clone(&asked),
                after: None,
            }),
            within,
        );
        let mut holding = chain.get_credential();
        assert!(
            futures_util::FutureExt::now_or_never(&mut holding).is_none(),
            "the first fetch is under way"
        );
        let began = tokio::time::Instant::now();
        let mut waiting = chain.get_credential();
        assert!(
            futures_util::FutureExt::now_or_never(&mut waiting).is_none(),
            "queued behind it"
        );
        tokio::time::sleep(within / 2).await;
        drop(holding);
        let failed = waiting.await.expect_err("no credentials");
        assert_eq!(began.elapsed(), within);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "it ran a fetch of its own");
        let fetch = fetch_of(&failed);
        assert_eq!(fetch.cut, Some(within));
        assert_eq!(fetch.met, None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_fetch_is_the_failure_of_each_call_waiting_on_it_and_of_none_after() {
        let within = Duration::from_secs(1);
        for (after, met, cut, ended) in [
            (None, None, Some(within), within),
            (
                Some(within / 4),
                Some(Fetched::Answered(http::StatusCode::SERVICE_UNAVAILABLE)),
                None,
                within / 4,
            ),
        ] {
            let asked = Arc::new(AtomicUsize::new(0));
            let chain = Chain::over(
                Signing::ContainerRelative,
                Arc::new(Failing {
                    asked: Arc::clone(&asked),
                    after,
                }),
                within,
            );
            let began = tokio::time::Instant::now();
            let (first, second) =
                futures_util::future::join(chain.get_credential(), chain.get_credential()).await;
            assert_eq!(began.elapsed(), ended, "{after:?}");
            assert_eq!(asked.load(Ordering::SeqCst), 1, "{after:?}");
            for failed in [first, second] {
                let failed = failed.expect_err("the fetch failed");
                let fetch = fetch_of(&failed);
                assert_eq!(fetch.met, met, "{after:?}");
                assert_eq!(fetch.cut, cut, "{after:?}");
            }
            chain
                .get_credential()
                .await
                .expect_err("the endpoint fails again");
            assert_eq!(asked.load(Ordering::SeqCst), 2, "a later call fetches anew");
        }
    }

    #[tokio::test]
    async fn a_failed_fetch_is_no_calls_failure_once_a_later_fetch_handed_credentials() {
        let credential = Arc::new(AwsCredential {
            key_id: "ASIA".into(),
            secret_key: "secret".into(),
            token: None,
        });
        let chain = Chain::over(
            Signing::ContainerRelative,
            Arc::new(Recovering {
                asked: AtomicUsize::new(0),
                credential: Arc::clone(&credential),
            }),
            Duration::from_secs(1),
        );
        chain
            .get_credential()
            .await
            .expect_err("the first fetch fails");
        chain
            .get_credential()
            .await
            .expect("the second hands credentials");
        // A call that asked before the first fetch failed, and takes its turn only now.
        let handed = chain
            .asked_when(0)
            .await
            .expect("the credentials the later fetch obtained");
        assert!(Arc::ptr_eq(&handed, &credential));
    }

    #[tokio::test]
    async fn fetched_credentials_naming_no_expiry_are_said_once_per_fetch() {
        const NO_EXPIRY: &str =
            "fetched credentials named no expiry — a presigned URL's expires_at is then its own";
        const UNREADABLE: &str = "fetched credentials named an expiry that does not read as a \
                                  timestamp — a presigned URL's expires_at is then its own";
        let credential = Arc::new(AwsCredential {
            key_id: "ASIA".into(),
            secret_key: "secret".into(),
            token: Some("token".into()),
        });
        for (noting, expiry, absent, unreadable) in [
            (true, Expiry::Absent, 1, 0),
            (true, Expiry::Unreadable, 0, 1),
            (false, Expiry::Absent, 0, 0),
        ] {
            let logs = nest_rs_testing::LogCapture::install();
            let chain = Chain::over(
                Signing::ContainerRelative,
                Arc::new(Handing {
                    credential: Arc::clone(&credential),
                    noting,
                    expiry,
                }),
                Duration::from_secs(1),
            );
            let (handed, lapses) = lapsing(chain.get_credential()).await;
            assert!(Arc::ptr_eq(&handed.expect("handed"), &credential));
            assert_eq!(lapses, None);
            for (message, said) in [(NO_EXPIRY, absent), (UNREADABLE, unreadable)] {
                let lines = logs.find(crate::TARGET, message);
                assert_eq!(lines.len(), said, "{expiry:?}: {message}");
                for line in lines {
                    assert_eq!(line.level, "warn");
                    assert_eq!(line.field("signing").as_deref(), Some("container"));
                }
            }
        }
    }

    #[tokio::test]
    async fn a_call_on_fresh_credentials_never_waits_for_a_fetch_under_way() {
        let credential = Arc::new(AwsCredential {
            key_id: "ASIA".into(),
            secret_key: "secret".into(),
            token: Some("token".into()),
        });
        for (left, waits) in [
            (Duration::from_secs(3600), false),
            (Duration::from_secs(60), true),
        ] {
            let lapses = SystemTime::now() + left;
            let chain = Chain::over(
                Signing::ContainerRelative,
                Arc::new(Handing {
                    credential: Arc::clone(&credential),
                    noting: true,
                    expiry: Expiry::At(lapses),
                }),
                Duration::from_secs(1),
            );
            let (handed, said) = lapsing(chain.get_credential()).await;
            assert!(Arc::ptr_eq(&handed.expect("fetched"), &credential));
            assert_eq!(said, Some(lapses));
            let fetching = chain.kept.lock().await;
            let asked = futures_util::FutureExt::now_or_never(lapsing(chain.get_credential()));
            match asked {
                Some((handed, said)) => {
                    assert!(!waits, "{left:?}: handed while a fetch may run");
                    assert!(Arc::ptr_eq(&handed.expect("held"), &credential));
                    assert_eq!(said, Some(lapses), "paired with its own expiry");
                }
                None => assert!(waits, "{left:?}: waited behind a fetch"),
            }
            drop(fetching);
        }
    }

    /// Every client operation recorded: its server address, method and status.
    static RECORDED: Mutex<Vec<[Option<String>; 3]>> = Mutex::new(Vec::new());

    fn record(operation: &nest_rs_core::client_operation::ClientOperation<'_>) {
        use nest_rs_core::client_operation::{
            HTTP_REQUEST_METHOD, HTTP_RESPONSE_STATUS_CODE, SERVER_ADDRESS,
        };
        RECORDED.lock().expect("recorded").push(
            [
                SERVER_ADDRESS,
                HTTP_REQUEST_METHOD,
                HTTP_RESPONSE_STATUS_CODE,
            ]
            .map(|key| operation.attribute(key).map(|value| value.to_string())),
        );
    }

    #[tokio::test]
    async fn every_fetch_request_is_recorded_as_a_client_operation_and_carries_the_trace() {
        nest_rs_core::__private::set_client_recorder(record, true);
        let endpoint = Endpoint::answering(403);
        let (_, provider) = opened(&vars(&[]), endpoint.clone()).expect("the instance's role");
        let unit = nest_rs_core::Correlation::minted(None);
        nest_rs_core::with_request_scope(None, unit.clone(), provider.get_credential())
            .await
            .expect_err("the token is refused");
        assert_eq!(
            *RECORDED.lock().expect("recorded"),
            [[
                Some("169.254.169.254".to_owned()),
                Some("PUT".to_owned()),
                Some("403".to_owned()),
            ]]
        );
        let traced = endpoint.traced.lock().expect("traced").clone();
        let [Some(traceparent)] = traced.as_slice() else {
            panic!("one request, carrying the unit's trace: {traced:?}");
        };
        let traceparent = nest_rs_core::TraceParent::parse(traceparent).expect("a traceparent");
        assert_eq!(traceparent.trace_id, unit.trace_id(), "the unit's trace");
    }

    #[test]
    fn a_source_dialing_over_tls_names_the_variable_its_remedy_cites() {
        let web = [(WEB_IDENTITY_TOKEN_FILE, "/token"), (ROLE_ARN, "arn:role")];
        let region = DialedBy::Setting(StorageConfig::REGION.key());
        for (named, dialed_by) in [
            (
                vec![(ACCESS_KEY_ID, "AKIA"), (SECRET_ACCESS_KEY, "secret")],
                None,
            ),
            (web.to_vec(), Some(region)),
            (
                [&web[..], &[(ENDPOINT_URL_STS, "https://sts.example")]].concat(),
                Some(DialedBy::Fixed(ENDPOINT_URL_STS)),
            ),
            (
                vec![(CONTAINER_CREDENTIALS_RELATIVE_URI, "/v2/credentials")],
                None,
            ),
            (
                vec![
                    (
                        CONTAINER_CREDENTIALS_FULL_URI,
                        "https://credentials.example/credentials",
                    ),
                    (CONTAINER_AUTHORIZATION_TOKEN_FILE, "/token"),
                ],
                Some(DialedBy::Fixed(CONTAINER_CREDENTIALS_FULL_URI)),
            ),
            (vec![], None),
        ] {
            let chained = resolve(&vars(&named)).expect("a whole source");
            assert_eq!(chained.dialed_by(), dialed_by, "{named:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_fetch_of_several_requests_is_cut_at_its_bound_and_may_clear() {
        let within = crate::store::fetch_within(chain().operation_timeout);
        let endpoint = Endpoint::answering(200).after(within * 2 / 5);
        let (signing, provider) =
            opened(&vars(&[]), endpoint.clone()).expect("the instance's role");
        assert_eq!(signing, Signing::InstanceMetadata);
        let began = tokio::time::Instant::now();
        let failed = provider
            .get_credential()
            .await
            .expect_err("the fetch is cut");
        assert_eq!(began.elapsed(), within);
        let fetch = nest_rs_core::__private::find_in_chain::<FetchFailed>(&failed)
            .expect("said as a failed fetch");
        assert_eq!(fetch.cut, Some(within));
        assert_eq!(fetch.met, Some(Fetched::Answered(http::StatusCode::OK)));
        assert!(!fetch.permanent());
        let heard = endpoint.heard();
        assert_eq!(heard.len(), 3, "{heard:?}");
        let said = fetch.to_string();
        assert!(said.contains("did not end within"), "{said}");
        assert!(!said.contains("did not read as credentials"), "{said}");
    }

    #[tokio::test]
    async fn an_attempt_is_signed_once_its_credentials_are_handed() {
        let chain = Chain::over(
            Signing::ContainerRelative,
            Arc::new(Handing {
                credential: Arc::new(AwsCredential {
                    key_id: "ASIA".into(),
                    secret_key: "secret".into(),
                    token: None,
                }),
                noting: true,
                expiry: Expiry::Absent,
            }),
            Duration::from_secs(1),
        );
        let (handed, signed) = attempts(async {
            attempt_begins();
            chain.get_credential().await
        })
        .await;
        assert!(handed.is_ok() && signed);
        let ((), signed) = attempts(async {
            attempt_begins();
            chain.get_credential().await.ok();
            attempt_begins();
        })
        .await;
        assert!(!signed, "a later attempt holds none yet");
        let (_, provider) =
            opened(&vars(&[]), Endpoint::answering(403)).expect("the instance's role");
        let (failed, signed) = attempts(async {
            attempt_begins();
            provider.get_credential().await
        })
        .await;
        assert!(failed.is_err() && !signed);
    }
}
