//! OAuth2 Authorization Code client (PKCE). Provider endpoints come from [`OAuthClientConfig`];
//! profile mapping stays in the app's [`Strategy`](nest_rs_authn::Strategy). Every call it
//! sends carries the unit's trace and is recorded as the client operation the HTTP conventions
//! name (`HttpClientRequest`).

use std::fmt;
use std::sync::PoisonError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nest_rs_config::{ClientTls, ConfigError, ConfigService, Environment, Namespaced};
use nest_rs_core::Secret;
use nest_rs_encryption::{Encrypter, Purpose, purpose};
use oauth2::basic::{BasicClient, BasicErrorResponse, BasicErrorResponseType};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, HttpClientError,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RequestTokenError, Scope, TokenResponse,
    TokenUrl,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use validator::{Validate, ValidationErrors};

use crate::config::OAuthClientConfig;
use crate::redirect::AuthorizationRedirect;
use nest_rs_authn::{AuthError, SignError};

/// Outcome of the Authorization-Code exchange: three bearer credentials, so
/// each is a [`Secret`].
///
/// [`OAuthClient::exchange`] builds it; a provider whose exchange deviates
/// builds its own:
///
/// ```
/// use nest_rs_oauth_client::TokenSet;
///
/// let tokens = TokenSet::new("access").with_id_token("eyJhbGciOi").with_refresh_token("refresh");
/// assert_eq!(tokens.access_token.expose_secret(), "access");
/// assert!(!format!("{tokens:?}").contains("eyJhbGciOi"));
/// ```
#[derive(Debug)]
#[non_exhaustive]
pub struct TokenSet {
    /// The bearer access token used to call the provider's APIs (e.g. userinfo).
    pub access_token: Secret<String>,
    /// The OIDC id_token; `None` unless an OIDC provider fills it by overriding
    /// `SocialProvider::exchange`.
    pub id_token: Option<Secret<String>>,
    /// The refresh token, when the provider issued one; `None` otherwise.
    pub refresh_token: Option<Secret<String>>,
}

impl TokenSet {
    /// The provider's access token alone, with no id_token and no refresh
    /// token; chain the `with_*` setters to add them.
    pub fn new(access_token: impl Into<String>) -> Self {
        Self {
            access_token: Secret::new(access_token.into()),
            id_token: None,
            refresh_token: None,
        }
    }

    /// The OIDC id_token the provider issued beside the access token.
    pub fn with_id_token(mut self, id_token: impl Into<String>) -> Self {
        self.id_token = Some(Secret::new(id_token.into()));
        self
    }

    /// The refresh token the provider issued beside the access token.
    pub fn with_refresh_token(mut self, refresh_token: impl Into<String>) -> Self {
        self.refresh_token = Some(Secret::new(refresh_token.into()));
        self
    }
}

/// RFC 6749 §4.1.2's authorization response — the `code` and `state` a
/// provider sends the redirect URI — matched to the transaction cookie that
/// began the flow, by [`OAuthClient::callback`]: bound to its provider, its
/// `state` the one the transaction holds. What [`OAuthClient::exchange`]
/// trades for a [`TokenSet`], so no exchange runs on a response nobody
/// matched.
#[derive(Debug)]
pub struct AuthorizationResponse {
    code: Secret<String>,
    pkce_verifier: Secret<String>,
    resource: Option<String>,
}

impl AuthorizationResponse {
    /// The authorization code the provider issued (§4.1.2), single-use.
    pub fn code(&self) -> &Secret<String> {
        &self.code
    }

    /// The PKCE verifier (RFC 7636 §4.1) the transaction kept, which the
    /// token request presents beside the code.
    pub fn pkce_verifier(&self) -> &Secret<String> {
        &self.pkce_verifier
    }

    /// The resource (RFC 8707) the flow's own access token was asked for
    /// when it began ([`OAuthClient::authorize`]), carried across the
    /// provider in the encrypted transaction; `None` when it named none.
    pub fn resource(&self) -> Option<&str> {
        self.resource.as_deref()
    }
}

const TRANSACTION: Purpose = purpose!("nestrs:oauth:transaction");

/// What the transaction cookie holds, encrypted under the deployment's keys.
/// `provider` binds it to the flow that minted it: one cookie name serves
/// every provider, and PKCE alone would not stop a cross-provider replay.
/// `redirect_url` binds it to the app that began it (RFC 9700 §4.4.2.2), which
/// the keys do not tell from another holding them.
/// `resource` is the one the flow's own access token is asked for, so the
/// callback mints for what the authorize leg asked.
#[derive(Serialize, Deserialize)]
struct Transaction {
    provider: String,
    redirect_url: String,
    csrf: Secret<String>,
    pkce: Secret<String>,
    resource: Option<String>,
    exp: u64,
}

/// Seconds since the Unix epoch, as `exp` counts them; `None` where the host's
/// clock reads before it.
fn now() -> Option<u64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    Some(since.as_secs())
}

/// The redirect URI's query as §4.1.2 and §4.1.2.1 name its parameters; any
/// other is ignored.
#[derive(Default)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

impl CallbackQuery {
    /// `query` read once per parameter, since §3.1 forbids sending one twice:
    /// a repeat is refused naming the parameter, never a value.
    fn parse(query: &str) -> Result<Self, AuthError> {
        let mut parameters = Self::default();
        for (name, value) in oauth2::url::form_urlencoded::parse(query.as_bytes()) {
            let slot = match name.as_ref() {
                "code" => &mut parameters.code,
                "state" => &mut parameters.state,
                "error" => &mut parameters.error,
                _ => continue,
            };
            if slot.replace(value.into_owned()).is_some() {
                return Err(AuthError::failed(format!(
                    "OAuth callback query repeats `{name}`"
                )));
            }
        }
        Ok(parameters)
    }
}

/// The refusal a matched §4.1.2.1 `error` code is answered with, its detail
/// naming the code when the registry holds it.
fn refused_by_provider(code: &str) -> AuthError {
    match code {
        "server_error" => {
            AuthError::unavailable("OAuth provider could not authorize: server_error", None)
        }
        "temporarily_unavailable" => AuthError::unavailable(
            "OAuth provider could not authorize: temporarily_unavailable",
            None,
        ),
        _ => AuthError::failed(match code {
            "access_denied" => "OAuth provider refused the authorization: access_denied",
            "invalid_request" => "OAuth provider refused the authorization: invalid_request",
            "unauthorized_client" => {
                "OAuth provider refused the authorization: unauthorized_client"
            }
            "unsupported_response_type" => {
                "OAuth provider refused the authorization: unsupported_response_type"
            }
            "invalid_scope" => "OAuth provider refused the authorization: invalid_scope",
            _ => "OAuth provider refused the authorization with an unregistered error code",
        }),
    }
}

/// Low-cardinality `reason` codes for the four ways a transaction does not
/// match its callback.
const REASON_INVALID_TRANSACTION: &str = "invalid_transaction";
const REASON_EXPIRED: &str = "expired";
const REASON_PROVIDER_MISMATCH: &str = "provider_mismatch";
const REASON_CSRF_STATE_MISMATCH: &str = "csrf_state_mismatch";

/// The one message every callback refusal is filed under; `reason` tells them apart.
const CALLBACK_REJECTED: &str = "OAuth callback rejected";

/// RFC 6749 §3.2's name for where the code is traded for a token.
pub(crate) const TOKEN_ENDPOINT: &str = "token endpoint";
/// OpenID Connect Core §5.3's name for where the caller's profile is read.
const USERINFO_ENDPOINT: &str = "userinfo endpoint";
/// Any other endpoint a provider reads through [`OAuthClient::fetch`] — GitHub's
/// verified emails, say — which no standard names.
const PROVIDER_ENDPOINT: &str = "endpoint";

/// A provider endpoint as a failed call's sentence names it, through
/// [`endpoint_shown`](nest_rs_config::endpoint_shown): a query or userinfo part
/// may carry an API key, and the sentence is logged.
pub(crate) struct Endpoint<'a> {
    pub(crate) role: &'static str,
    pub(crate) url: &'a str,
    /// The variable naming `url`, which a refused handshake's remedy names;
    /// `None` for a URL a provider's code built, or a client no variable sets.
    pub(crate) setting: Option<Setting<'a>>,
}

/// A variable among those an [`OAuthClient`]'s config was read under.
pub(crate) struct Setting<'a> {
    variables: &'a ConfigService,
    key: &'static str,
}

impl fmt::Display for Endpoint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the OAuth provider's {} ({})",
            self.role,
            nest_rs_config::endpoint_shown(self.url)
        )
    }
}

/// A call to `endpoint` that got no answer, as [`AuthError::Unavailable`] (RFC 9110
/// §15.6.4): a timeout says the bound it hit, and any other failure keeps
/// reqwest's error, which a line says as `nest-rs-reqwest` reads it — its kind
/// and, of a handshake, rustls's reason, never the URL it quotes whole.
fn call_failed(endpoint: &Endpoint<'_>, error: reqwest::Error) -> AuthError {
    if error.is_timeout() {
        let detail = if error.is_connect() {
            format!(
                "{endpoint} could not be connected to within {:?}",
                OAuthClient::CONNECT_TIMEOUT
            )
        } else {
            format!(
                "{endpoint} did not answer within {:?}",
                OAuthClient::CALL_TIMEOUT
            )
        };
        return AuthError::unavailable(detail, None);
    }
    let detail = match endpoint
        .setting
        .as_ref()
        .filter(|_| ClientTls::negotiation_failed(&error))
    {
        Some(setting) => format!(
            "{endpoint} could not be called: {}",
            ClientTls::remedy(setting.variables, "the OAuth provider", setting.key, &error),
        ),
        None => format!("{endpoint} could not be called"),
    };
    AuthError::unavailable_because(detail, None, error.without_url())
}

/// A 5xx or `429` (RFC 6585 §4) answer as [`AuthError::Unavailable`], carrying
/// its `Retry-After`, an HTTP-date one counted from the answer's own `Date`.
fn provider_unavailable(
    endpoint: &Endpoint<'_>,
    status: u16,
    retry_after: Option<&[u8]>,
    date: Option<&[u8]>,
) -> Option<AuthError> {
    (status == 429 || (500..600).contains(&status)).then(|| {
        AuthError::unavailable(
            format!("{endpoint} answered {status}"),
            retry_after.and_then(|asked| nest_rs_reqwest::__private::retry_after(asked, date)),
        )
    })
}

/// An answer past [`OAuthClient::ANSWER_MAX_BYTES`], said without a byte of it.
fn oversized(endpoint: &Endpoint<'_>) -> AuthError {
    AuthError::unavailable(
        format!(
            "{endpoint} answered more than {} bytes, the most an OAuth answer is read to",
            OAuthClient::ANSWER_MAX_BYTES
        ),
        None,
    )
}

fn exchange_failed(
    endpoint: &Endpoint<'_>,
    answered: Option<Answered>,
    error: RequestTokenError<HttpClientError<reqwest::Error>, BasicErrorResponse>,
) -> AuthError {
    if let Some(answered) = answered {
        if answered.oversized {
            return oversized(endpoint);
        }
        if let Some(unavailable) = provider_unavailable(
            endpoint,
            answered.status,
            answered.retry_after.as_deref(),
            answered.date.as_deref(),
        ) {
            return unavailable;
        }
    }
    match error {
        RequestTokenError::Request(HttpClientError::Reqwest(error)) => {
            call_failed(endpoint, *error)
        }
        // `Parse` holds the whole answer, tokens included, which its `Debug`
        // prints: only the decode failure's report is kept.
        RequestTokenError::Parse(error, _) => undecodable(endpoint, error.inner()),
        // Its description is the server's own words, which may repeat a credential.
        RequestTokenError::ServerResponse(refused) => match refused.error() {
            BasicErrorResponseType::Extension(_) => AuthError::failed(format!(
                "{endpoint} refused the request with an unregistered error code"
            )),
            code => AuthError::failed(format!("{endpoint} refused the request: {code}")),
        },
        other => AuthError::failed_because(endpoint.to_string(), other),
    }
}

/// An answer from `endpoint` that does not decode, said by where and what kind
/// and never by the value serde would quote: a provider's body carries a
/// profile or a token.
fn undecodable(endpoint: &Endpoint<'_>, error: &serde_json::Error) -> AuthError {
    AuthError::failed_because(
        format!("{endpoint} answered a body that does not parse"),
        nest_rs_core::DecodeError::new(error),
    )
}

/// The status, the `Retry-After` and the `Date` of the token endpoint's answer,
/// read off the response before `oauth2` turns it into an error that keeps
/// none, and whether its body ran past [`OAuthClient::ANSWER_MAX_BYTES`].
struct Answered {
    status: u16,
    retry_after: Option<Vec<u8>>,
    date: Option<Vec<u8>>,
    oversized: bool,
}

/// What [`HttpClientError::Other`] carries when the body ran past the cap;
/// [`Answered::oversized`] is what the exchange reads.
const OVERSIZED: &str = "the answer ran past OAuthClient::ANSWER_MAX_BYTES";

/// Why [`read_capped`] returned no body.
enum Capped {
    /// The answer runs past [`OAuthClient::ANSWER_MAX_BYTES`].
    Oversized,
    /// The body could not be read.
    Call(reqwest::Error),
}

/// The body of `response`, refused past [`OAuthClient::ANSWER_MAX_BYTES`] on its
/// `Content-Length` and while streaming — never read past the cap: reqwest
/// bounds no body.
async fn read_capped(mut response: reqwest::Response) -> Result<Vec<u8>, Capped> {
    let cap = OAuthClient::ANSWER_MAX_BYTES;
    let declared = response.content_length();
    if declared.is_some_and(|declared| declared > cap as u64) {
        return Err(Capped::Oversized);
    }
    let mut body = Vec::with_capacity(declared.map_or(0, |declared| declared as usize));
    while let Some(chunk) = response.chunk().await.map_err(Capped::Call)? {
        if body.len() + chunk.len() > cap {
            return Err(Capped::Oversized);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// `request`, sent through `http` carrying the unit's trace, and recorded as
/// the client operation the HTTP conventions name.
async fn sent(
    http: &reqwest::Client,
    request: reqwest::Request,
) -> Result<reqwest::Response, reqwest::Error> {
    nest_rs_reqwest::__private::traced(
        request,
        nest_rs_reqwest::__private::Resent::default(),
        |request| http.execute(request),
        reqwest::Error::is_timeout,
    )
    .await
}

/// The client's HTTP backend, keeping the last answer's [`Answered`] — what the
/// exchange hands `oauth2` in place of the backend itself.
pub(crate) struct Observed<'a> {
    http: &'a reqwest::Client,
    answered: std::sync::Mutex<Option<Answered>>,
}

impl<'a> Observed<'a> {
    pub(crate) const fn over(http: &'a reqwest::Client) -> Self {
        Self {
            http,
            answered: std::sync::Mutex::new(None),
        }
    }

    /// Why the exchange with `endpoint` failed, the answer it kept read first:
    /// `oauth2` drops its status, without which a provider's `503` would read as the
    /// caller's failure.
    pub(crate) fn failure(
        &self,
        endpoint: &Endpoint<'_>,
        error: RequestTokenError<HttpClientError<reqwest::Error>, BasicErrorResponse>,
    ) -> AuthError {
        let answered = self
            .answered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        exchange_failed(endpoint, answered, error)
    }
}

impl<'c> oauth2::AsyncHttpClient<'c> for Observed<'_> {
    type Error = HttpClientError<reqwest::Error>;
    type Future = std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<oauth2::HttpResponse, Self::Error>> + Send + 'c,
        >,
    >;

    fn call(&'c self, request: oauth2::HttpRequest) -> Self::Future {
        Box::pin(async move {
            let request = reqwest::Request::try_from(request).map_err(Box::new)?;
            let response = sent(self.http, request).await.map_err(Box::new)?;
            let status = response.status().as_u16();
            let kept = |name| {
                response
                    .headers()
                    .get(name)
                    .map(|value: &reqwest::header::HeaderValue| value.as_bytes().to_vec())
            };
            let retry_after = kept(reqwest::header::RETRY_AFTER);
            let date = kept(reqwest::header::DATE);
            let mut answer = oauth2::http::Response::builder()
                .status(response.status())
                .version(response.version());
            for (name, value) in response.headers() {
                answer = answer.header(name, value);
            }
            let body = read_capped(response).await;
            *self.answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(Answered {
                status,
                retry_after,
                date,
                oversized: matches!(body, Err(Capped::Oversized)),
            });
            match body {
                Ok(body) => answer.body(body).map_err(HttpClientError::Http),
                Err(Capped::Oversized) => Err(HttpClientError::Other(OVERSIZED.to_owned())),
                Err(Capped::Call(error)) => Err(HttpClientError::Reqwest(Box::new(error))),
            }
        })
    }
}

/// `validator`'s own `Display` lists each rule's parameters, the rejected value
/// among them; [`ConfigError::validation`] says the field and the rule alone,
/// under the namespace the config was read under, or under its type when its
/// caller composed it.
fn invalid(errors: ValidationErrors, variables: Option<&ConfigService>) -> AuthError {
    let namespace = variables
        .map_or(COMPOSED, ConfigService::namespace)
        .to_owned();
    AuthError::failed_because(
        "the OAuth client's configuration is invalid",
        ConfigError::validation(namespace, errors),
    )
}

/// How a refusal names a config its caller composed, read under no variable.
const COMPOSED: &str = "OAuthClientConfig";

/// Each key [`ClientTls`] is read under, and the part of a composed config's
/// `tls` it sets.
const TLS_PARTS: [(&str, &str); 3] = [
    ("TLS_CA_CERT", "authorities"),
    ("TLS_CERT", "certificate"),
    ("TLS_KEY", "key"),
];

/// `refused`, judged under the `unread` variables, naming instead the part of
/// a composed config's `tls` each would have set: the refusal may name a
/// second variable beside the refused one (a certificate that is not its
/// key's), and every name in it is built by `unread`, so each is found whole.
fn composed_tls(refused: ConfigError, unread: &ConfigService) -> ConfigError {
    let ConfigError::Parse { var, message, .. } = refused else {
        return refused;
    };
    let fields = |sentence: &str| {
        TLS_PARTS
            .iter()
            .fold(sentence.to_owned(), |sentence, (key, part)| {
                let field = format!("`{COMPOSED}::tls`'s {part}");
                sentence
                    .replace(&unread.spellings(key), &field)
                    .replace(&unread.var_name(&format!("{key}_FILE")), &field)
                    .replace(&unread.var_name(key), &field)
            })
    };
    ConfigError::parse(fields(&var), fields(&message))
}

/// Every call carries a code, a client secret or a bearer token (RFC 6749 §3.1,
/// §3.2; RFC 6750 §5.3), so the backend dials `https` alone, whatever URL a
/// provider builds at run time.
fn backend() -> reqwest::ClientBuilder {
    reqwest::ClientBuilder::new()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        // Some provider APIs (GitHub) reject a request without a user-agent.
        .user_agent("nestrs")
        .connect_timeout(OAuthClient::CONNECT_TIMEOUT)
        .timeout(OAuthClient::CALL_TIMEOUT)
}

/// The backend trusting what `tls` names — the system's authorities unless it
/// names others — and presenting its certificate when it holds one. A refusal
/// names the `variables` the config was read under, or the fields alone for a
/// config its caller composed.
pub(crate) fn verified(
    tls: &ClientTls,
    variables: Option<&ConfigService>,
) -> Result<reqwest::Client, AuthError> {
    let material = match variables {
        Some(variables) => nest_rs_config::__private::reqwest_tls(tls, variables),
        None => {
            let unread = ConfigService::for_namespace(OAuthClientConfig::NAMESPACE);
            nest_rs_config::__private::reqwest_tls(tls, &unread)
                .map_err(|refused| composed_tls(refused, &unread))
        }
    }
    .map_err(|refused| {
        AuthError::failed_because("the OAuth client's TLS material is unusable", refused)
    })?;
    let mut builder = backend().tls_certs_only(material.roots);
    if let Some(identity) = material.identity {
        builder = builder.identity(identity);
    }
    builder
        .build()
        .map_err(|error| AuthError::failed_because("the OAuth client could not be built", error))
}

nest_rs_core::inventory::submit! {
    nest_rs_core::DependencyRemedy::new(
        std::any::TypeId::of::<OAuthClient>,
        "Import `nest_rs::oauth::client::OAuthClientModule`, which builds the configured \
         `OAuthClient`.",
    )
}

/// A transient Authorization-Code (PKCE) client built per flow from an
/// [`OAuthClientConfig`]; its backend refuses redirects (anti-SSRF) and bounds every call.
pub struct OAuthClient {
    config: OAuthClientConfig,
    http: reqwest::Client,
    encrypter: Encrypter,
    /// The variables `config` was read under, which a refused handshake's
    /// remedy names: `<PREFIX>_OAUTH__CLIENT__*` when
    /// [`OAuthClientModule`](crate::OAuthClientModule) built the client, `None`
    /// for a config its caller composed — a social provider's, whose URLs are
    /// constants and whose TLS no variable sets.
    variables: Option<ConfigService>,
}

impl nest_rs_core::ProviderResidency for OAuthClient {
    const SINGLETON: bool = true;
}

impl OAuthClient {
    /// How long reaching a provider (DNS, TCP and TLS handshakes) may take before a
    /// call gives up, naming the endpoint.
    pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

    /// How long one call to a provider may take in all before it fails, naming the
    /// endpoint and this bound.
    ///
    /// A login makes up to three calls (GitHub), 15 s, which must stay under
    /// [`AUTHENTICATE_TIMEOUT`](nest_rs_authn::AUTHENTICATE_TIMEOUT) (18 s) and the
    /// HTTP edge's request timeout, or a silent provider is reported by neither name.
    pub const CALL_TIMEOUT: Duration = Duration::from_secs(5);

    /// The most a provider's answer is read to: RFC 6749 §5.1 token responses
    /// and OpenID Connect userinfo documents are a few KiB, an id_token
    /// included. A longer answer fails the call, naming the endpoint and this
    /// bound.
    pub const ANSWER_MAX_BYTES: usize = 64 * 1024;

    /// Builds a client from a validated `config`; its backend follows no redirect
    /// (an SSRF risk in a token exchange, per `oauth2`), bounds every call and
    /// trusts what `config.tls` names. A provider endpoint that is not `https`,
    /// userinfo in `auth_url` or `redirect_url`, which a browser is sent to, a
    /// redirect that is not `https` — plain `http` on loopback is accepted in
    /// a declared development or test profile alone, as the process's
    /// `<PREFIX>_ENV` says — and TLS material no handshake could use are
    /// refused, naming the field: `config` may be a sign-in provider's, read
    /// under none of this crate's variables, so a refusal names none of them.
    /// For the same reason a handshake a provider later refuses is said with
    /// rustls's reason alone — the alert the provider sent by its name, a
    /// certificate it presented without the names and the dates it holds.
    ///
    /// `encrypter` keeps each flow's transaction, so one with no key is refused
    /// last, naming the variable.
    pub fn new(config: OAuthClientConfig, encrypter: Encrypter) -> Result<Self, AuthError> {
        Self::built(config, encrypter, None)
    }

    /// [`new`](Self::new) over a config read under `<PREFIX>_OAUTH__CLIENT__*`,
    /// whose variables a refusal and a refused handshake's remedy then name.
    pub(crate) fn from_variables(
        config: OAuthClientConfig,
        encrypter: Encrypter,
    ) -> Result<Self, AuthError> {
        Self::built(
            config,
            encrypter,
            Some(ConfigService::for_namespace(OAuthClientConfig::NAMESPACE)),
        )
    }

    /// The client over `config`, its refusals naming `variables` when the
    /// config was read under them and its fields alone otherwise.
    fn built(
        config: OAuthClientConfig,
        encrypter: Encrypter,
        variables: Option<ConfigService>,
    ) -> Result<Self, AuthError> {
        config
            .validate()
            .map_err(|errors| invalid(errors, variables.as_ref()))?;
        config.refuse_plaintext(variables.as_ref(), Environment::from_env())?;
        let http = verified(&config.tls, variables.as_ref())?;
        encrypter.require_key().map_err(|error| {
            AuthError::failed_because(
                "the OAuth client keeps a flow's state and PKCE verifier in an encrypted cookie",
                error,
            )
        })?;
        Ok(Self {
            config,
            http,
            encrypter,
            variables,
        })
    }

    /// The variable `key` among this client's, when its config was read under any.
    fn setting(&self, key: &'static str) -> Option<Setting<'_>> {
        self.variables
            .as_ref()
            .map(|variables| Setting { variables, key })
    }

    /// Builds the `oauth2` client; URL syntax is checked here, not by `validate()`.
    pub(crate) fn basic_client(
        config: &OAuthClientConfig,
    ) -> Result<
        BasicClient<
            oauth2::EndpointSet,
            oauth2::EndpointNotSet,
            oauth2::EndpointNotSet,
            oauth2::EndpointNotSet,
            oauth2::EndpointSet,
        >,
        AuthError,
    > {
        // `url::ParseError` says why in a fixed sentence; the URL itself may
        // carry userinfo, and the sentence is logged.
        let parse = |field: &'static str| {
            move |error: oauth2::url::ParseError| {
                AuthError::failed_because(
                    format!("OAuthClientConfig::{field} does not parse as a URL"),
                    error,
                )
            }
        };
        Ok(BasicClient::new(ClientId::new(config.client_id.clone()))
            .set_client_secret(ClientSecret::new(
                config.client_secret.expose_secret().clone(),
            ))
            .set_auth_uri(AuthUrl::new(config.auth_url.clone()).map_err(parse("auth_url"))?)
            .set_token_uri(TokenUrl::new(config.token_url.clone()).map_err(parse("token_url"))?)
            .set_redirect_uri(
                RedirectUrl::new(config.redirect_url.clone()).map_err(parse("redirect_url"))?,
            ))
    }

    /// Lifetime of a flow's transaction and of its cookie's `Max-Age`.
    pub const TRANSACTION_TTL_SECS: u64 = 600;

    /// The transaction cookie's name. The `__Host-` prefix (RFC 6265bis
    /// §4.1.3.2) makes a browser refuse it unless it is `Secure`, `Path=/` and
    /// has no `Domain`, so a sibling subdomain cannot plant or overwrite it.
    pub const TRANSACTION_COOKIE: &'static str = "__Host-oauth_tx";

    /// The transaction a callback carries, read from its `Cookie` field values —
    /// HTTP/2 may split one cookie-string over several fields (RFC 9113
    /// §8.2.3). `None` when absent or empty.
    ///
    /// ```
    /// use nest_rs_oauth_client::OAuthClient;
    ///
    /// let fields = ["theme=dark", "__Host-oauth_tx=v1.4bb06f8e; lang=en"];
    /// assert_eq!(OAuthClient::transaction_from(fields), Some("v1.4bb06f8e"));
    /// ```
    pub fn transaction_from<'a>(
        cookie_fields: impl IntoIterator<Item = &'a str>,
    ) -> Option<&'a str> {
        cookie_fields
            .into_iter()
            .flat_map(|field| field.split(';'))
            .find_map(|pair| {
                let (name, value) = pair.trim().split_once('=')?;
                (name == Self::TRANSACTION_COOKIE).then_some(value)
            })
            .filter(|value| !value.is_empty())
    }

    /// Begin the flow: the [`AuthorizationRedirect`] a handler returns, its
    /// encrypted transaction bound to `provider` and carrying `resource`, the one
    /// (RFC 8707) the flow's own access token is asked for —
    /// [`AuthorizationResponse::resource`] reads it back at the callback. The
    /// request carries the configured
    /// [`authorization_parameters`](OAuthClientConfig::authorization_parameters)
    /// after the client's own. A flow that could not begin is the server's
    /// failure, which a caller is never answered as its own.
    pub fn authorize(
        &self,
        provider: &str,
        resource: Option<&str>,
    ) -> Result<AuthorizationRedirect, SignError> {
        let client = Self::basic_client(&self.config)
            .map_err(|error| SignError::because("the provider's URLs do not build", error))?;
        let now = now().ok_or_else(|| SignError::new("the host's clock reads before 1970"))?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = client.authorize_url(CsrfToken::new_random);
        for scope in &self.config.scopes {
            request = request.add_scope(Scope::new(scope.clone()));
        }
        for (name, value) in self.config.authorization_parameters.iter() {
            request = request.add_extra_param(name, value);
        }
        let (url, csrf) = request.set_pkce_challenge(challenge).url();
        let transaction = Transaction {
            provider: provider.to_owned(),
            redirect_url: self.config.redirect_url.clone(),
            csrf: Secret::new(csrf.into_secret()),
            pkce: Secret::new(verifier.into_secret()),
            resource: resource.map(str::to_owned),
            exp: now + Self::TRANSACTION_TTL_SECS,
        };
        let transaction = self
            .encrypter
            .encrypt(TRANSACTION, &[], &transaction)
            .map_err(|error| {
                SignError::because("the flow's transaction could not be encrypted", error)
            })?;
        AuthorizationRedirect::new(&url, &transaction)
    }

    /// Read the redirect URI's `query` — RFC 6749 §4.1.2's response, or
    /// §4.1.2.1's error response — against the transaction that began the
    /// flow, before anything else in it is read: `transaction` must decrypt,
    /// not be past its [`TRANSACTION_TTL_SECS`](Self::TRANSACTION_TTL_SECS),
    /// belong to `provider`, have begun under this client's `redirect_url`, so no
    /// app ends a flow another on the same keys began, and carry the response's
    /// `state`, compared in constant time. A response no transaction matches is
    /// refused as the transaction's failure whatever it says — never as the
    /// outage it may claim — and files one `warn` naming its reason, never a
    /// value.
    ///
    /// A matched error response is the provider's refusal: `server_error` and
    /// `temporarily_unavailable` are [`AuthError::Unavailable`], every other
    /// code [`AuthError::Failed`], its detail naming the code when §4.1.2.1
    /// registers it and never what the provider sent otherwise. A parameter
    /// sent twice (§3.1), no `state` or no `code` is refused naming the
    /// parameter, never its value.
    pub fn callback(
        &self,
        provider: &str,
        transaction: &str,
        query: &str,
    ) -> Result<AuthorizationResponse, AuthError> {
        let parameters = CallbackQuery::parse(query)?;
        let state = parameters
            .state
            .ok_or_else(|| AuthError::failed("OAuth callback missing state"))?;
        let rejected = |reason, error| {
            tracing::warn!(
                target: crate::TARGET,
                reason,
                provider,
                error = nest_rs_core::error_message(&error),
                "{CALLBACK_REJECTED}",
            );
            error
        };
        let tx: Transaction = self
            .encrypter
            .decrypt(TRANSACTION, &[], transaction)
            .map_err(|error| {
                let error =
                    AuthError::failed_because("the OAuth transaction cookie cannot be read", error);
                rejected(REASON_INVALID_TRANSACTION, error)
            })?;
        if now().is_none_or(|now| tx.exp <= now) {
            return Err(rejected(REASON_EXPIRED, AuthError::Expired));
        }
        // Provider binding first: a transaction replayed on another provider's
        // callback, or another app's, is rejected before its CSRF value is ever
        // compared.
        if tx.provider != provider || tx.redirect_url != self.config.redirect_url {
            let error = AuthError::failed("OAuth provider mismatch");
            return Err(rejected(REASON_PROVIDER_MISMATCH, error));
        }
        if tx.csrf != Secret::new(state) {
            let error = AuthError::failed("OAuth state mismatch");
            return Err(rejected(REASON_CSRF_STATE_MISMATCH, error));
        }
        if let Some(error) = parameters.error {
            return Err(refused_by_provider(&error));
        }
        let code = parameters
            .code
            .filter(|code| !code.is_empty())
            .ok_or_else(|| AuthError::failed("OAuth callback missing code"))?;
        Ok(AuthorizationResponse {
            code: Secret::new(code),
            pkce_verifier: tx.pkce,
            resource: tx.resource,
        })
    }

    /// Complete the flow: trade the matched `response`'s code, with its PKCE
    /// verifier, for a [`TokenSet`] at the provider's token endpoint.
    pub async fn exchange(&self, response: AuthorizationResponse) -> Result<TokenSet, AuthError> {
        let endpoint = Endpoint {
            role: TOKEN_ENDPOINT,
            url: &self.config.token_url,
            setting: self.setting(OAuthClientConfig::TOKEN_URL.key()),
        };
        let observed = Observed::over(&self.http);
        let exchanged = Self::basic_client(&self.config)?
            .exchange_code(AuthorizationCode::new(
                response.code.expose_secret().clone(),
            ))
            .set_pkce_verifier(PkceCodeVerifier::new(
                response.pkce_verifier.expose_secret().clone(),
            ))
            .request_async(&observed)
            .await;
        let token = exchanged.map_err(|error| observed.failure(&endpoint, error))?;
        Ok(TokenSet {
            access_token: Secret::new(token.access_token().secret().clone()),
            id_token: None,
            refresh_token: token
                .refresh_token()
                .map(|t| Secret::new(t.secret().clone())),
        })
    }

    /// Authenticated `GET` against any provider endpoint (GitHub's verified emails,
    /// say), deserialized into `T`, through this client's redirect-refusing backend.
    /// A `url` that is not `https` is refused before anything is sent: the call
    /// carries the bearer token. A handshake the endpoint refuses is said with
    /// rustls's reason alone, whoever built the client: `url` is the provider's
    /// code's, set by no variable a remedy could name.
    pub async fn fetch<T: DeserializeOwned>(
        &self,
        url: &str,
        access_token: &str,
    ) -> Result<T, AuthError> {
        let endpoint = Endpoint {
            role: PROVIDER_ENDPOINT,
            url,
            setting: None,
        };
        if !reqwest::Url::parse(url.trim()).is_ok_and(|url| url.scheme() == "https") {
            return Err(AuthError::failed(format!(
                "{endpoint} is not an https URL, and RFC 6750 §5.3 sends a bearer token over TLS \
                 alone"
            )));
        }
        self.read(&endpoint, access_token).await
    }

    /// Fetch the caller's profile from the configured `userinfo_url`, deserialized into `T`.
    pub async fn userinfo<T: DeserializeOwned>(&self, access_token: &str) -> Result<T, AuthError> {
        let endpoint = Endpoint {
            role: USERINFO_ENDPOINT,
            url: &self.config.userinfo_url,
            setting: self.setting(OAuthClientConfig::USERINFO_URL.key()),
        };
        self.read(&endpoint, access_token).await
    }

    /// Anything but a `2xx` fails, a `3xx` included: no redirect is followed.
    async fn read<T: DeserializeOwned>(
        &self,
        endpoint: &Endpoint<'_>,
        access_token: &str,
    ) -> Result<T, AuthError> {
        let request = self
            .http
            .get(endpoint.url)
            .bearer_auth(access_token)
            .build()
            .map_err(|error| call_failed(endpoint, error))?;
        let response = sent(&self.http, request)
            .await
            .map_err(|error| call_failed(endpoint, error))?;
        let status = response.status();
        if !status.is_success() {
            return Err(provider_unavailable(
                endpoint,
                status.as_u16(),
                response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .map(|value| value.as_bytes()),
                response
                    .headers()
                    .get(reqwest::header::DATE)
                    .map(|value| value.as_bytes()),
            )
            .unwrap_or_else(|| AuthError::failed(format!("{endpoint} answered {status}"))));
        }
        let body = read_capped(response)
            .await
            .map_err(|refused| match refused {
                Capped::Oversized => oversized(endpoint),
                Capped::Call(error) => call_failed(endpoint, error),
            })?;
        serde_json::from_slice(&body).map_err(|error| undecodable(endpoint, &error))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use nest_rs_encryption::{EncryptionConfig, EncryptionKey};
    use nest_rs_http::{IntoResponse, header};

    fn valid_config() -> OAuthClientConfig {
        OAuthClientConfig {
            client_id: "client".into(),
            client_secret: "secret".into(),
            auth_url: "https://provider.example/authorize".into(),
            token_url: "https://provider.example/token".into(),
            redirect_url: "https://app.example/callback".into(),
            userinfo_url: "https://provider.example/userinfo".into(),
            scopes: vec!["read".into()],
            authorization_parameters: Default::default(),
            tls: ClientTls::default(),
        }
    }

    /// A client over `config` whatever it holds, built past `new`'s refusals to
    /// reach what runs after them.
    fn unchecked(config: OAuthClientConfig) -> OAuthClient {
        OAuthClient {
            config,
            http: backend().build().expect("the backend builds"),
            encrypter: ring(),
            variables: None,
        }
    }

    /// What the operator's line says below `error`'s constant.
    fn beneath(error: &AuthError) -> String {
        std::error::Error::source(error).map_or_default(nest_rs_core::error_message)
    }

    fn ring() -> Encrypter {
        Encrypter::new(&EncryptionConfig {
            key: Some(EncryptionKey::new([7; 32])),
            ..EncryptionConfig::default()
        })
    }

    fn client() -> OAuthClient {
        OAuthClient::new(valid_config(), ring()).expect("new accepts a valid config")
    }

    fn clock() -> u64 {
        now().expect("the host's clock reads past 1970")
    }

    /// The cookie of a flow begun at `provider` under `csrf`, expiring at `exp`.
    fn transaction_until(exp: u64, provider: &str, csrf: &str) -> String {
        let transaction = Transaction {
            provider: provider.into(),
            redirect_url: valid_config().redirect_url,
            csrf: csrf.into(),
            pkce: "verifier".into(),
            resource: None,
            exp,
        };
        ring()
            .encrypt(TRANSACTION, &[], &transaction)
            .expect("encrypts")
    }

    fn transaction(provider: &str, csrf: &str) -> String {
        transaction_until(clock() + 60, provider, csrf)
    }

    /// A config its caller composed — a social provider's — was read under
    /// none of this crate's variables: an invalid field and TLS material no
    /// handshake can use are refused by the field alone, even where the
    /// refusal names a second piece of the material, where a module-built
    /// client's refusal names its namespace and its variables.
    #[test]
    fn a_composed_client_is_refused_naming_no_variable_it_never_reads() {
        let material = |pem: &str| nest_rs_config::Material::inline(pem);
        let var = |key| nest_rs_config::var_name(OAuthClientConfig::NAMESPACE, key);
        let invalid = OAuthClientConfig {
            client_secret: Secret::default(),
            ..valid_config()
        };
        let unusable = OAuthClientConfig {
            tls: ClientTls::new(Some(material("not a certificate")), None),
            ..valid_config()
        };
        let authority = nest_rs_testing::TestAuthority::new();
        let (one, other) = (authority.client("one"), authority.client("other"));
        let mismatched = OAuthClientConfig {
            tls: ClientTls::new(
                None,
                Some(nest_rs_config::TlsIdentity::new(
                    material(&one.cert),
                    material(&other.key),
                )),
            ),
            ..valid_config()
        };
        for (config, composed, read) in [
            (
                invalid,
                "configuration validation failed for `OAuthClientConfig`".to_owned(),
                format!("configuration validation failed for `{}`", var("*")),
            ),
            (
                unusable,
                "invalid value for `OAuthClientConfig::tls`'s authorities: ".to_owned(),
                format!("invalid value for {}: ", var("TLS_CA_CERT")),
            ),
            (
                mismatched,
                "invalid value for `OAuthClientConfig::tls`'s certificate: is not the \
                 certificate of the key in `OAuthClientConfig::tls`'s key"
                    .to_owned(),
                format!(
                    "invalid value for {}: is not the certificate of the key in {}",
                    var("TLS_CERT"),
                    var("TLS_KEY")
                ),
            ),
        ] {
            let Err(refused) = OAuthClient::new(config.clone(), ring()) else {
                panic!("a composed config is refused");
            };
            let said = nest_rs_core::error_message(&refused);
            assert!(
                said.contains(&composed)
                    && !said.contains(OAuthClientConfig::NAMESPACE)
                    && !said.contains(&var("")),
                "{said}"
            );
            let Err(refused) = OAuthClient::from_variables(config, ring()) else {
                panic!("a config read under the variables is refused");
            };
            let said = nest_rs_core::error_message(&refused);
            assert!(said.contains(&read), "{said}");
        }
    }

    #[test]
    fn new_rejects_invalid_config_at_validate_stage() {
        // `OAuthClient` is not `Debug`, hence `is_err`.
        assert!(OAuthClient::new(OAuthClientConfig::default(), ring()).is_err());
    }

    #[test]
    fn new_accepts_a_valid_config() {
        assert!(OAuthClient::new(valid_config(), ring()).is_ok());
        OAuthClient::basic_client(&valid_config()).expect("basic_client builds");
    }

    /// The URL may carry userinfo, and the sentence is logged: it names the
    /// field and the parser's fixed reason, never the value.
    #[test]
    fn basic_client_refuses_a_malformed_url_naming_its_field_and_not_its_value() {
        let mut config = valid_config();
        config.auth_url = "https://u:s3cr3t@idp:99999/x".into();
        let Err(msg @ AuthError::Failed { .. }) = OAuthClient::basic_client(&config) else {
            panic!("expected Failed");
        };
        let msg = beneath(&msg);
        assert_eq!(
            msg, "OAuthClientConfig::auth_url does not parse as a URL: invalid port number",
            "{msg}"
        );

        config.auth_url = "not a url".into();
        let Err(msg @ AuthError::Failed { .. }) = OAuthClient::basic_client(&config) else {
            panic!("expected Failed");
        };
        let msg = nest_rs_core::error_message(&msg);
        assert!(
            msg.contains("relative URL without a base") && !msg.contains("not a url"),
            "{msg}"
        );
    }

    #[test]
    fn debug_never_prints_a_token() {
        let tokens = TokenSet {
            access_token: "gho_access".into(),
            id_token: Some("eyJ.id.token".into()),
            refresh_token: Some("ghr_refresh".into()),
        };
        let printed = format!("{tokens:?}");
        for token in ["gho_access", "eyJ.id.token", "ghr_refresh"] {
            assert!(!printed.contains(token), "{printed}");
        }
        assert!(printed.contains("access_token: <redacted>"), "{printed}");
    }

    /// A rule failing on a value `validator` would list among its parameters.
    fn always_refused(_: &str) -> Result<(), validator::ValidationError> {
        Err(validator::ValidationError::new("refused"))
    }

    #[derive(Validate)]
    struct Probe {
        #[validate(custom(function = "always_refused"))]
        client_secret: String,
    }

    /// `validator`'s `Display` prints a failed rule's parameters, the rejected
    /// value among them; the refusal says the field and the rule alone.
    #[test]
    fn a_validation_failure_says_the_field_and_the_rule_and_never_the_value() {
        let errors = Probe {
            client_secret: "s3cr3t".into(),
        }
        .validate()
        .expect_err("the rule refuses every value");
        assert!(
            errors.to_string().contains("s3cr3t"),
            "the probe quotes: {errors}"
        );

        let variables = ConfigService::for_namespace(OAuthClientConfig::NAMESPACE);
        let sentence @ AuthError::Failed { .. } = invalid(errors, Some(&variables)) else {
            panic!("a refused config is a failed authentication setup");
        };
        let sentence = nest_rs_core::error_message(&sentence);
        assert!(
            sentence.contains(&format!(
                "client_secret ({}): refused",
                nest_rs_config::var_name(OAuthClientConfig::NAMESPACE, "CLIENT_SECRET")
            )),
            "{sentence}"
        );
        assert!(!sentence.contains("s3cr3t"), "{sentence}");
        assert!(!sentence.contains("value"), "{sentence}");
    }

    #[test]
    fn basic_client_rejects_malformed_token_url() {
        let mut config = valid_config();
        config.token_url = "::::".into();
        assert!(matches!(
            OAuthClient::basic_client(&config),
            Err(AuthError::Failed { .. })
        ));
    }

    #[test]
    fn basic_client_rejects_malformed_redirect_url() {
        let mut config = valid_config();
        config.redirect_url = "/relative/path".into();
        assert!(matches!(
            OAuthClient::basic_client(&config),
            Err(AuthError::Failed { .. })
        ));
    }

    #[test]
    fn authorize_surfaces_basic_client_error() {
        let mut config = valid_config();
        config.auth_url = "not a url".into();
        assert!(
            matches!(
                OAuthClient::new(config.clone(), ring()),
                Err(AuthError::Failed { .. })
            ),
            "new refuses it first"
        );
        let Err(refused) = unchecked(config).authorize("acme", None) else {
            panic!("an authorize URL that does not parse began a flow");
        };
        let said = nest_rs_core::error_message(&refused);
        assert!(said.contains("the provider's URLs do not build"), "{said}");
    }

    #[test]
    fn a_callback_refuses_a_transaction_minted_for_another_provider() {
        let transaction = transaction("provider-a", "agreed-state");
        let logs = nest_rs_testing::LogCapture::install();

        let Err(err) = client().callback(
            "provider-b",
            &transaction,
            "code=the-code&state=agreed-state",
        ) else {
            panic!("a transaction from another provider is rejected");
        };
        let said = nest_rs_core::error_message(&err);
        assert!(said.contains("provider mismatch"), "{said}");
        let line = logs.expect_one(crate::TARGET, CALLBACK_REJECTED);
        assert_eq!(line.field("reason").as_deref(), Some("provider_mismatch"));
        assert_eq!(line.field("provider").as_deref(), Some("provider-b"));
    }

    /// Ten minutes and no more, whatever the browser kept: the deployment that
    /// wrote the time reads it, so no clock is allowed for.
    #[test]
    fn a_transaction_past_its_ten_minutes_is_expired_with_no_leeway() {
        let query = "code=the-code&state=agreed-state";
        let logs = nest_rs_testing::LogCapture::install();
        let past = transaction_until(clock(), "acme", "agreed-state");

        let refused = client()
            .callback("acme", &past, query)
            .expect_err("a transaction whose time is up");

        assert!(matches!(refused, AuthError::Expired), "{refused}");
        let line = logs.expect_one(crate::TARGET, CALLBACK_REJECTED);
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("reason").as_deref(), Some("expired"));
        let live = transaction_until(clock() + 60, "acme", "agreed-state");
        assert!(client().callback("acme", &live, query).is_ok());
    }

    #[test]
    fn the_state_matches_only_byte_for_byte_whatever_its_length() {
        let transaction = transaction("acme", "the-agreed-state");

        for (presented, matches) in [
            ("the-agreed-state", true),
            ("the-agreed-statE", false),
            ("the-agreed-stat", false),
            ("the-agreed-states", false),
            ("", false),
        ] {
            let answered = client().callback(
                "acme",
                &transaction,
                &format!("code=the-code&state={presented}"),
            );
            assert_eq!(answered.is_ok(), matches, "{presented:?}");
            if let Err(err) = answered {
                assert!(
                    matches!(err, AuthError::Failed { .. }),
                    "{presented:?}: {err}"
                );
                let said = nest_rs_core::error_message(&err);
                assert!(said.contains("state mismatch"), "{presented:?}: {said}");
            }
        }
    }

    /// RFC 8707: the resource the authorize leg asked for is the one the
    /// callback reads back, carried by the transaction.
    #[test]
    fn the_resource_asked_at_authorize_is_read_back_at_the_callback() {
        let client = client();
        for resource in [Some("https://mcp.example.com/mcp"), None] {
            let redirect = client.authorize("acme", resource).expect("authorize");
            let query = format!(
                "{}&code=the-code",
                redirect.url().split_once('?').expect("a query").1
            );
            let answered = redirect.into_response();
            let cookie = answered.headers()[header::SET_COOKIE]
                .to_str()
                .expect("ASCII");
            let transaction =
                OAuthClient::transaction_from([cookie]).expect("the redirect set its transaction");

            let response = client
                .callback("acme", transaction, &query)
                .expect("the callback matches");

            assert_eq!(response.resource(), resource);
            let kept: Transaction = ring()
                .decrypt(TRANSACTION, &[], transaction)
                .expect("decrypts");
            assert!(kept.exp <= clock() + OAuthClient::TRANSACTION_TTL_SECS);
            assert_eq!(response.code().expose_secret(), "the-code");
            assert!(!format!("{response:?}").contains("the-code"));
        }
    }

    /// §4.1.2.1's `error` is read only once the response matches its
    /// transaction: an outage nobody's flow met is no outage.
    #[test]
    fn an_error_response_no_transaction_matches_is_refused_as_unmatched() {
        let transaction = transaction("acme", "agreed-state");

        for (provider, query, said) in [
            (
                "acme",
                "error=temporarily_unavailable&state=another-state",
                "state mismatch",
            ),
            ("acme", "error=temporarily_unavailable", "missing state"),
            (
                "other",
                "error=server_error&state=agreed-state",
                "provider mismatch",
            ),
        ] {
            let Err(refused) = client().callback(provider, &transaction, query) else {
                panic!("{query}: an unmatched response is refused");
            };
            assert!(matches!(refused, AuthError::Failed { .. }), "{query}");
            let message = nest_rs_core::error_message(&refused);
            assert!(message.contains(said), "{query}: {message}");
        }
    }

    #[test]
    fn a_matched_error_response_is_the_providers_refusal_as_it_says() {
        let transaction = transaction("acme", "agreed-state");

        for (code, unavailable) in [
            ("server_error", true),
            ("temporarily_unavailable", true),
            ("access_denied", false),
        ] {
            let refused = client()
                .callback(
                    "acme",
                    &transaction,
                    &format!("error={code}&state=agreed-state&code=ignored"),
                )
                .expect_err("a matched error response is refused");
            assert_eq!(
                matches!(refused, AuthError::Unavailable { .. }),
                unavailable,
                "{code}"
            );
            assert!(
                nest_rs_core::error_message(&refused).ends_with(code),
                "{code}"
            );
        }
    }

    #[test]
    fn a_provider_that_cannot_answer_now_is_unavailable_and_any_other_refusal_failed() {
        for code in ["server_error", "temporarily_unavailable"] {
            assert!(
                matches!(refused_by_provider(code), AuthError::Unavailable { .. }),
                "{code}"
            );
        }
        for code in [
            "access_denied",
            "invalid_request",
            "unauthorized_client",
            "unsupported_response_type",
            "invalid_scope",
        ] {
            let refusal = refused_by_provider(code);
            assert!(matches!(refusal, AuthError::Failed { .. }), "{code}");
            let said = nest_rs_core::error_message(&refusal);
            assert!(said.ends_with(code), "{said}");
        }
    }

    #[test]
    fn an_unregistered_code_is_refused_without_quoting_it() {
        let refusal = refused_by_provider("<script>hunter2</script>");
        assert!(matches!(refusal, AuthError::Failed { .. }));
        let said = nest_rs_core::error_message(&refusal);
        assert!(!said.contains("hunter2"), "{said}");
        assert!(said.contains("unregistered error code"), "{said}");
    }

    /// §3.1: a parameter is sent once; a repeat is refused before any
    /// transaction is read, naming the parameter and never a value.
    #[test]
    fn a_parameter_sent_twice_is_refused_naming_it_never_its_value() {
        for (query, name) in [
            (
                "code=first-never-quoted&code=second-never-quoted&state=s",
                "code",
            ),
            ("state=s&code=c&state=second-never-quoted", "state"),
            (
                "error=access_denied&error=second-never-quoted&state=s",
                "error",
            ),
        ] {
            let Err(refused) = CallbackQuery::parse(query) else {
                panic!("{query}: a repeat is refused");
            };
            let said = nest_rs_core::error_message(&refused);
            assert!(said.ends_with(&format!("repeats `{name}`")), "{said}");
            assert!(!said.contains("never-quoted"), "{said}");
        }
    }

    #[test]
    fn the_query_is_read_decoded_and_any_other_parameter_ignored() {
        let parameters = CallbackQuery::parse(
            "iss=https%3A%2F%2Fprovider.example&code=a%2Fb+c&state=s%3D&error_description=x",
        )
        .expect("parses");
        assert_eq!(parameters.code.as_deref(), Some("a/b c"));
        assert_eq!(parameters.state.as_deref(), Some("s="));
        assert_eq!(parameters.error, None);
    }

    #[test]
    fn a_matched_response_with_no_code_is_refused() {
        let transaction = transaction("acme", "agreed-state");

        for query in ["state=agreed-state", "code=&state=agreed-state"] {
            let refused = client()
                .callback("acme", &transaction, query)
                .expect_err("no code to exchange");
            assert!(
                nest_rs_core::error_message(&refused).contains("missing code"),
                "{query}"
            );
        }
    }

    /// `fetch` refuses a plaintext URL before `read`; the backend refuses it
    /// too, for every path that reaches `read` past the validators.
    #[tokio::test]
    async fn the_backend_dials_no_plaintext_url_whatever_path_reaches_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let addr = listener.local_addr().expect("its address");
        let accepted = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok(_dropped) = listener.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        let url = format!("http://{addr}/user/emails");

        let Err(detail @ AuthError::Unavailable { .. }) = client()
            .read::<serde_json::Value>(
                &Endpoint {
                    role: PROVIDER_ENDPOINT,
                    url: &url,
                    setting: None,
                },
                "never-sent",
            )
            .await
        else {
            panic!("a plaintext URL is no call the backend makes");
        };
        let detail = beneath(&detail);

        tokio::task::yield_now().await;
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            0,
            "nothing was dialled: {detail}"
        );
        assert!(
            detail.starts_with(&format!(
                "the OAuth provider's endpoint (http://{addr}/user/emails) could not be called: "
            )),
            "{detail}"
        );
    }

    #[test]
    fn the_transaction_is_read_from_any_cookie_field_by_its_exact_name() {
        assert_eq!(
            OAuthClient::transaction_from(["a=1; __Host-oauth_tx=tok; b=2"]),
            Some("tok")
        );
        assert_eq!(
            OAuthClient::transaction_from(["a=1", "__Host-oauth_tx=tok"]),
            Some("tok"),
            "HTTP/2 splits one cookie-string over several fields"
        );
        assert_eq!(
            OAuthClient::transaction_from(["__Host-oauth_tx=first", "__Host-oauth_tx=second"]),
            Some("first")
        );
        for refused in [
            ["__Host-oauth_tx_evil=x"],
            ["oauth_tx=tok"],
            ["__Host-oauth_tx="],
            ["x__Host-oauth_tx=tok"],
            [""],
        ] {
            assert_eq!(OAuthClient::transaction_from(refused), None, "{refused:?}");
        }
        assert_eq!(OAuthClient::transaction_from([]), None);
    }

    /// A name lookup that never answers.
    struct NeverResolves;

    impl reqwest::dns::Resolve for NeverResolves {
        fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
            Box::pin(std::future::pending())
        }
    }

    /// A provider nobody can reach fails at `CONNECT_TIMEOUT`, naming that bound. A
    /// resolver stalls it: no local listener can leave a handshake hanging.
    #[tokio::test(start_paused = true)]
    async fn a_provider_that_cannot_be_reached_fails_at_the_connect_timeout() {
        let client = OAuthClient {
            config: OAuthClientConfig {
                userinfo_url: "https://provider.example/userinfo?key=never-quoted".into(),
                ..valid_config()
            },
            http: backend()
                .dns_resolver(std::sync::Arc::new(NeverResolves))
                .build()
                .expect("the backend builds"),
            encrypter: ring(),
            variables: None,
        };

        // Twice the bound and no longer: a backend that stopped bounding its
        // connections would otherwise wait on this resolver for good.
        let sent = tokio::time::Instant::now();
        let Err(
            refused @ AuthError::Unavailable {
                retry_after: None, ..
            },
        ) = tokio::time::timeout(
            OAuthClient::CONNECT_TIMEOUT * 2,
            client.userinfo::<serde_json::Value>("never-quoted"),
        )
        .await
        .expect("no answer within twice CONNECT_TIMEOUT")
        else {
            panic!("a provider nobody can reach is unavailable, and returns no profile");
        };
        let sentence = beneath(&refused);

        assert_eq!(sent.elapsed(), OAuthClient::CONNECT_TIMEOUT);
        assert_eq!(
            sentence,
            format!(
                "the OAuth provider's userinfo endpoint (https://provider.example/userinfo) \
                 could not be connected to within {:?}",
                OAuthClient::CONNECT_TIMEOUT
            ),
        );
    }
}
