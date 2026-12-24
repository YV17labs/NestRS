//! [`JwtService`] — sign and verify JSON Web Tokens.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jsonwebtoken::{
    DecodingKey, EncodingKey, Header, Validation, decode, decode_header, encode, errors::ErrorKind,
    get_current_timestamp,
};
use nest_rs_config::__private::value_carries_userinfo;
use nest_rs_config::{Namespaced, endpoint_shown};
use nest_rs_core::Secret;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::algorithm::{Family, algorithms_of};
use crate::error::{AuthError, SignError};
use crate::jwks::Jwks;
use crate::registered_claim::held_to_their_types;
use crate::{Algorithm, PrincipalIdentity};
use nest_rs_config::ClientTls;

use crate::AuthnConfig;
use crate::binding::ResourceBinding;

/// Prove an EdDSA private key and public key are one pair: a signature the
/// private key makes has to verify under the public key.
fn prove_one_pair(
    encoding: &EncodingKey,
    decoding: &DecodingKey,
    algorithm: Algorithm,
) -> Result<(), AuthError> {
    const PROBE: &[u8] = b"nest-rs-authn: are these two keys one pair";
    let signature = jsonwebtoken::crypto::sign(PROBE, encoding, algorithm.jwt())
        .map_err(|e| AuthError::failed_because("invalid JWT private key", e))?;
    let paired = jsonwebtoken::crypto::verify(&signature, PROBE, decoding, algorithm.jwt())
        .map_err(|e| AuthError::failed_because("invalid JWT public key", e))?;
    if paired {
        return Ok(());
    }
    Err(AuthError::failed(format!(
        "{}, and {}, are not one pair: tokens this service signed would be refused, and tokens \
         the other pair's private key signed accepted",
        crate::config::spellings(AuthnConfig::PRIVATE_KEY),
        crate::config::spellings(AuthnConfig::PUBLIC_KEY),
    )))
}

/// Minimum HS256 shared-secret length: 256 bits (32 bytes). Enforced in
/// [`JwtService::new`], which every constructor path reaches.
pub(crate) const HS256_MIN_SECRET_BYTES: usize = 32;

/// The shortest shared secret `algorithm` accepts: the size of its hash output,
/// RFC 7518 §3.2's floor — a longer hash signed with a shorter key is no stronger
/// than the key.
fn min_hmac_secret_bytes(algorithm: Algorithm) -> usize {
    match algorithm {
        Algorithm::HS384 => 48,
        Algorithm::HS512 => 64,
        _ => HS256_MIN_SECRET_BYTES,
    }
}

/// The families a JWK Set's keys may verify, and a [`JwtKey::Jwks`]'s default:
/// every asymmetric one, never HMAC — a JWK Set is public, and an HMAC
/// algorithm would verify with a key anyone reads.
pub(crate) const JWKS_FAMILIES: &[Family] = &[Family::Rsa, Family::Ec, Family::Ed];

/// `algorithms` as a sentence names them: `HS256, HS384 or HS512`.
pub(crate) fn one_of(algorithms: impl IntoIterator<Item = Algorithm>) -> String {
    let names: Vec<&str> = algorithms.into_iter().map(Algorithm::as_str).collect();
    match names.split_last() {
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Prefix of every media type this framework mints for a non-access purpose.
///
/// Reserved so [`JwtService::verify`] refuses a handshake token without also
/// refusing the legacy `typ: JWT` that `explicit_typing = false` accepts.
const HANDSHAKE_TYP_PREFIX: &str = "nrs-";

/// Build the media type for a handshake `purpose` — `"oauth-tx"` ⇒
/// `"nrs-oauth-tx+jwt"`.
fn handshake_typ(purpose: &str) -> String {
    format!("{HANDSHAKE_TYP_PREFIX}{purpose}+jwt")
}

/// Whether `typ` names a purpose this framework reserves, i.e. anything but an
/// access token. Case-insensitive per RFC 9110 §8.3.1, like every other media
/// type comparison here.
fn is_reserved_handshake_typ(typ: &str) -> bool {
    typ.len() > HANDSHAKE_TYP_PREFIX.len()
        && typ[..HANDSHAKE_TYP_PREFIX.len()].eq_ignore_ascii_case(HANDSHAKE_TYP_PREFIX)
}

/// What [`JwtService::build`] holds a service to beside its key.
#[derive(Clone, Copy)]
enum Holds {
    /// The issuer and the audience RFC 9068 §2.2 and §4 require.
    Rfc9068,
    /// Nothing more: a suite's forger signs what it is given.
    Nothing,
}

/// Whose lifetime a token's `exp` states.
#[derive(Clone, Copy)]
enum Lifetime {
    /// The signer's `expires_in` after `iat`, unless the claims name their own:
    /// an access token.
    Signer,
    /// The claims' own, which they must carry: a handshake never inherits the
    /// access-token lifetime.
    Claims,
}

/// The media type RFC 9068 §2.1 assigns to a JWT access token. `at+jwt` is the
/// SHOULD-form; §4 also obliges a verifier to accept the long form, so both are
/// spelled here and nowhere else.
const AT_JWT: &str = "at+jwt";
/// The `application/`-prefixed spelling §4 names beside it.
const AT_JWT_LONG: &str = "application/at+jwt";

/// Key material backing a [`JwtService`].
///
/// `Debug` shows a JWK Set's `uri` through [`endpoint_shown`]: its userinfo or
/// query may carry the issuer's credential.
#[derive(Clone)]
#[non_exhaustive]
pub enum JwtKey {
    /// Shared secret: the same key signs and verifies. Every verifier can also mint.
    Hmac(Secret<String>),
    /// Asymmetric PEM keys. `private_pem` is `None` on a verify-only resource server.
    Pem {
        /// EdDSA private key, PEM. `None` on a verify-only resource server —
        /// then [`sign`](JwtService::sign) refuses.
        private_pem: Option<Secret<String>>,
        /// EdDSA public key, PEM. Always present — verification needs it.
        public_pem: String,
    },
    /// The JWK Set (RFC 7517 §5) an external issuer publishes — Keycloak,
    /// Auth0, better-auth — fetched when a token first needs it and kept
    /// fresh. Verify-only: [`sign`](JwtService::sign) and the handshake
    /// methods refuse.
    Jwks {
        /// Where the set is fetched; `https` only.
        uri: String,
        /// What the endpoint's certificate must chain to — the system's
        /// authorities by default — and the certificate presented to it.
        tls: ClientTls,
    },
}

impl std::fmt::Debug for JwtKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Hmac(secret) => f.debug_tuple("Hmac").field(secret).finish(),
            Self::Pem {
                private_pem,
                public_pem,
            } => f
                .debug_struct("Pem")
                .field("private_pem", private_pem)
                .field("public_pem", public_pem)
                .finish(),
            Self::Jwks { uri, tls } => f
                .debug_struct("Jwks")
                .field("uri", &endpoint_shown(uri))
                .field("tls", tls)
                .finish(),
        }
    }
}

/// Runtime JWT settings passed to [`JwtService::new`]; a field added in a minor
/// release is set by assignment after a constructor, never in a literal.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct JwtOptions {
    /// The key material — an HMAC secret, an EdDSA PEM pair, or an issuer's
    /// JWK Set — backing sign/verify.
    pub key: JwtKey,
    /// The algorithms a token may be signed with. A secret or a PEM key signs
    /// and verifies with exactly one, which must fit it; a JWK Set verifies
    /// any it holds, each key only with an algorithm of its own type, and never
    /// an `HS*` one. Narrowing it binds a key that names no `alg` to the one
    /// algorithm its issuer signs with (RFC 8725 §3.1).
    pub algorithms: Vec<Algorithm>,
    /// The lifetime the signer stamps as a minted token's `exp`, after its
    /// `iat`, unless its claims name their own (default 1 hour).
    pub expires_in: Duration,
    /// Clock skew tolerated when validating `exp` / `nbf`.
    pub leeway: Duration,
    /// The `aud` every token this service verifies must carry, and the one a
    /// token it mints for itself carries — one minted for another resource
    /// names that resource instead ([`JwtService::sign_for`]).
    ///
    /// Required: unset or blank, [`JwtService::new`] refuses (RFC 9068 §2.2,
    /// §4), but beside [`allow_any_audience`](Self::allow_any_audience), which
    /// stands in for it on a service that mints nothing for itself.
    pub audience: Option<String>,
    /// The `iss` every token this service verifies must carry, and the one
    /// every token it mints carries. Required: unset or blank,
    /// [`JwtService::new`] refuses (RFC 9068 §2.2, §4).
    pub issuer: Option<String>,
    /// RFC 9068 explicit typing: stamp `typ: at+jwt` when minting, and refuse a
    /// token whose `typ` is anything else when verifying. `true`, because §4
    /// states the verifier's half as a MUST and §2.1 gives the reason — an
    /// OpenID Connect ID Token must not be accepted as an access token.
    ///
    /// Set it `false` only to verify tokens from an issuer that predates the
    /// profile and mints a plain `typ: JWT`, or none.
    pub explicit_typing: bool,
    /// Opt out of RFC 7519 §4.1.3 — accept a token whose `aud` names a
    /// principal this service is not. `false`: without it, every app sharing an
    /// issuer is a deputy for every other.
    ///
    /// Turn it on only for a deliberately audience-agnostic verifier (a
    /// debugging proxy, an introspection endpoint); [`JwtService::new`] refuses
    /// it beside [`audience`](Self::audience). It stands in for the audience
    /// the service requires, so the service mints no token for itself, only
    /// one for a resource ([`JwtService::sign_for`]).
    pub allow_any_audience: bool,
}

impl JwtOptions {
    /// The clock-skew leeway a verifier allows unless told otherwise.
    pub(crate) const DEFAULT_LEEWAY: Duration = Duration::from_secs(30);

    /// The lifetime of a token minted unless told otherwise: an hour.
    pub(crate) const DEFAULT_EXPIRES_IN: Duration = Duration::from_secs(3600);

    /// Options over `key`, accepting its default algorithms — HS256 for a
    /// secret, EdDSA for a PEM key, every asymmetric one for a JWK Set — every
    /// other field at its default.
    pub(crate) fn with_key(key: JwtKey) -> Self {
        let algorithms = match &key {
            JwtKey::Hmac(_) => vec![Algorithm::HS256],
            JwtKey::Pem { .. } => vec![Algorithm::EdDSA],
            JwtKey::Jwks { .. } => algorithms_of(JWKS_FAMILIES).collect(),
        };
        Self {
            key,
            algorithms,
            expires_in: Self::DEFAULT_EXPIRES_IN,
            leeway: Self::DEFAULT_LEEWAY,
            audience: None,
            issuer: None,
            explicit_typing: true,
            allow_any_audience: false,
        }
    }

    /// HS256 options from a shared secret, the TTL an hour. The issuer and the
    /// audience, which [`JwtService::new`] requires, are set by assignment.
    pub fn new(secret: impl Into<String>) -> Self {
        Self::with_key(JwtKey::Hmac(Secret::new(secret.into())))
    }

    /// EdDSA options with both keys — a token *issuer* that can sign and verify.
    pub fn eddsa(private_pem: impl Into<String>, public_pem: impl Into<String>) -> Self {
        Self::with_key(JwtKey::Pem {
            private_pem: Some(Secret::new(private_pem.into())),
            public_pem: public_pem.into(),
        })
    }

    /// EdDSA options with only the public key — a *resource server* that can
    /// verify but never mint (the `apps/api` posture).
    pub fn eddsa_verify(public_pem: impl Into<String>) -> Self {
        Self::with_key(JwtKey::Pem {
            private_pem: None,
            public_pem: public_pem.into(),
        })
    }

    /// Options verifying the tokens of an external issuer against the JWK Set
    /// it publishes at `uri` — a resource server that never mints. Every
    /// asymmetric algorithm is accepted until [`algorithms`](Self::algorithms)
    /// narrows it, and the endpoint's certificate chains to the system's
    /// authorities.
    pub fn jwks(uri: impl Into<String>) -> Self {
        Self::with_key(JwtKey::Jwks {
            uri: uri.into(),
            tls: ClientTls::default(),
        })
    }
}

nest_rs_core::inventory::submit! {
    nest_rs_core::DependencyRemedy::new(
        std::any::TypeId::of::<JwtService>,
        "Import `nest_rs::authn::AuthnModule`, which builds the one `JwtService` every guard and \
         strategy verifies with.",
    )
}

/// Singleton token signer/verifier, built once at boot and injected wherever a
/// token is signed or verified.
pub struct JwtService {
    /// `None` on a verify-only service.
    signer: Option<Signer>,
    verifier: Verifier,
    /// Whether RFC 9068 explicit typing is enforced on the verifying side.
    /// Read by [`verify`](Self::verify); the signing side already carries it in
    /// the signer's header.
    explicit_typing: bool,
    expires_in: Duration,
    /// Stamped onto a token minted for this service itself; a token minted for
    /// another resource names that resource instead. `None` only where
    /// [`JwtOptions::allow_any_audience`] stands in for it.
    audience: Option<String>,
    /// Stamped onto every minted token, beside `iat` and `jti`. `None` only on
    /// a bound service, which reads the issuers it accepts off its resource.
    issuer: Option<String>,
}

struct Signer {
    key: EncodingKey,
    header: Header,
}

#[expect(
    clippy::large_enum_variant,
    reason = "one per process, built at boot: boxing the larger variant saves nothing"
)]
enum Verifier {
    /// One key, one algorithm.
    Static {
        key: DecodingKey,
        validation: Validation,
        /// What a handshake meets: the audience and issuer this service stamps
        /// on its own, which a resource binding never widens.
        handshake: Validation,
    },
    /// An issuer's JWK Set, a validation per accepted algorithm: the token's
    /// `alg` picks among them, and only among them.
    Jwks {
        set: Jwks,
        /// One per algorithm: jsonwebtoken 12 refuses every token under a
        /// `Validation` whose algorithms span two key families.
        validations: Vec<(Algorithm, Validation)>,
    },
}

/// `algorithms` without repeats, once each fits `key`: a static key takes
/// exactly one algorithm of its type, a JWK Set any asymmetric ones.
fn accepted(key: &JwtKey, algorithms: &[Algorithm]) -> Result<Vec<Algorithm>, AuthError> {
    let mut accepted: Vec<Algorithm> = Vec::with_capacity(algorithms.len());
    for algorithm in algorithms {
        if !accepted.contains(algorithm) {
            accepted.push(*algorithm);
        }
    }
    let (families, key_name): (&[Family], &str) = match key {
        JwtKey::Hmac(_) => (&[Family::Hmac], "an HMAC secret"),
        JwtKey::Pem { .. } => (&[Family::Ed], "an EdDSA key"),
        JwtKey::Jwks { .. } => (JWKS_FAMILIES, "a JWK Set, whose keys anyone can read"),
    };
    let fitting = || one_of(algorithms_of(families));
    if accepted.is_empty() {
        return Err(AuthError::failed(format!(
            "{}, names no algorithm: name {}",
            crate::config::algorithms_setting(),
            fitting()
        )));
    }
    if let Some(misfit) = accepted
        .iter()
        .find(|algorithm| !families.contains(&algorithm.family()))
    {
        return Err(AuthError::failed(format!(
            "the {misfit} algorithm cannot be used with {key_name}: use {}",
            fitting()
        )));
    }
    if !matches!(key, JwtKey::Jwks { .. }) && accepted.len() > 1 {
        return Err(AuthError::failed(format!(
            "{}, names {} algorithms, and {key_name} signs and verifies with one",
            crate::config::algorithms_setting(),
            accepted.len()
        )));
    }
    Ok(accepted)
}

impl nest_rs_core::ProviderResidency for JwtService {
    const SINGLETON: bool = true;
}

impl JwtService {
    /// Build the service from [`JwtOptions`], deriving keys and pinning the
    /// validation policy: `exp`/`nbf` always checked, and the `iss` and `aud`
    /// RFC 9068 §4 has a resource server check — each required present and
    /// equal to the configured one, so a token naming another or none fails
    /// closed. Errors on an issuer or an audience unset or blank (RFC 9068 §2.2
    /// has every access token carry both), on one carrying userinfo when the
    /// service signs, since its tokens name both, on unparseable PEM key
    /// material, on an HMAC secret shorter than its hash, on an algorithm that
    /// does not fit the key, on a JWK Set URI that is not `https`, and on the
    /// [`allow_any_audience`](JwtOptions::allow_any_audience) contradiction.
    ///
    /// A JWK Set is not fetched here: the first token that needs it fetches it.
    pub fn new(options: JwtOptions) -> Result<Self, AuthError> {
        Self::build(options, None, Holds::Rfc9068)
    }

    /// [`new`](Self::new) for the resource `binding` describes: its audience
    /// replaces the configured one, and a token's `iss` must be one of its
    /// issuers (RFC 9068 §4), so it boots naming no issuer of its own. A token
    /// this service mints carries the configured issuer, and with none it mints
    /// no access token.
    pub(crate) fn bound(
        mut options: JwtOptions,
        binding: &ResourceBinding,
    ) -> Result<Self, AuthError> {
        if binding.issuers.is_empty() {
            return Err(AuthError::failed(
                "the resource this service verifies tokens for trusts no authorization server, \
                 so no token's issuer could be checked",
            ));
        }
        options.audience = Some(binding.audience.clone());
        Self::build(options, Some(&binding.issuers), Holds::Rfc9068)
    }

    /// The service over `options`, a token's `iss` one of the `bound` issuers,
    /// or the configured one, held to what `holds` says.
    fn build(
        mut options: JwtOptions,
        bound: Option<&[String]>,
        holds: Holds,
    ) -> Result<Self, AuthError> {
        // `<PREFIX>_AUTHN__ISSUER=` in a `.env` reads as `Some("")`: no issuer.
        options.issuer = options.issuer.filter(|issuer| !issuer.trim().is_empty());
        options.audience = options
            .audience
            .filter(|audience| !audience.trim().is_empty());
        let issuers = bound.unwrap_or(options.issuer.as_slice());
        // The ranges the variables are held to, held again here: a `JwtOptions`
        // built in code reaches this constructor without a config read, and an
        // unbounded lifetime or leeway overflows the arithmetic below it.
        for (setting, value) in [
            (
                AuthnConfig::EXPIRES_IN.pinned_through("JwtOptions::expires_in"),
                options.expires_in,
            ),
            (
                AuthnConfig::LEEWAY.pinned_through("JwtOptions::leeway"),
                options.leeway,
            ),
        ] {
            setting
                .check(AuthnConfig::NAMESPACE, value)
                .map_err(|refused| {
                    AuthError::failed_because("the JWT options are refused", refused)
                })?;
        }
        // A key and an algorithm that cannot work together fail here, not at the
        // first request.
        let algorithms = accepted(&options.key, &options.algorithms)?;
        let signing = algorithms[0];

        // A contradiction, refused rather than resolved.
        if options.allow_any_audience {
            if options.audience.is_some() {
                return Err(AuthError::failed(format!(
                    "{} contradicts {}: an audience-agnostic verifier cannot also require an audience",
                    AuthnConfig::ALLOW_ANY_AUDIENCE.var(AuthnConfig::NAMESPACE),
                    AuthnConfig::AUDIENCE.var(AuthnConfig::NAMESPACE),
                )));
            }
            // Not silent: named once per boot, so the opt-out is actionable.
            tracing::warn!(
                target: crate::TARGET,
                var = %AuthnConfig::ALLOW_ANY_AUDIENCE.var(AuthnConfig::NAMESPACE),
                "audience validation is disabled — a token minted for another service verifies here",
            );
        }

        // RFC 9068 §2.1 and §4 (explicit typing, RFC 8725 §3.11): mint `at+jwt`,
        // and `verify` refuses any other `typ`.
        let mut header = Header::new(signing.jwt());
        if options.explicit_typing {
            header.typ = Some(AT_JWT.to_owned());
        }

        let (signer, verifier) = match &options.key {
            JwtKey::Hmac(secret) => {
                let secret = secret.expose_secret();
                // Fail closed at the derivation point every constructor reaches.
                if secret.trim().is_empty() {
                    return Err(AuthError::failed(format!(
                        "{}, must not be empty",
                        crate::config::secret_setting()
                    )));
                }
                // RFC 7518 §3.2: a key of the same size as the hash output, or
                // larger — 256 bits for HS256, 384 for HS384, 512 for HS512.
                let minimum = min_hmac_secret_bytes(signing);
                if secret.len() < minimum {
                    return Err(AuthError::failed(format!(
                        "{}, must be at least {minimum} bytes ({} bits) for {signing}; got {}",
                        crate::config::secret_setting(),
                        minimum * 8,
                        secret.len()
                    )));
                }
                let bytes = secret.as_bytes();
                let unusable = |e: jsonwebtoken::errors::Error| {
                    AuthError::failed_because(
                        format!("{}, is not an HMAC key", crate::config::secret_setting()),
                        e,
                    )
                };
                (
                    Some(Signer {
                        key: EncodingKey::from_secret(bytes).map_err(unusable)?,
                        header,
                    }),
                    Verifier::Static {
                        key: DecodingKey::from_secret(bytes).map_err(unusable)?,
                        validation: validation(&options, signing, issuers),
                        handshake: validation(&options, signing, options.issuer.as_slice()),
                    },
                )
            }
            JwtKey::Pem {
                private_pem,
                public_pem,
            } => {
                let decoding = DecodingKey::from_ed_pem(public_pem.as_bytes()).map_err(|e| {
                    AuthError::failed_because(
                        format!(
                            "{}, is not an EdDSA public key in PEM form",
                            crate::config::spellings(AuthnConfig::PUBLIC_KEY),
                        ),
                        e,
                    )
                })?;
                let signer = match private_pem {
                    Some(pem) => {
                        let encoding = EncodingKey::from_ed_pem(pem.expose_secret().as_bytes())
                            .map_err(|e| {
                                AuthError::failed_because(
                                    format!(
                                        "{}, is not an EdDSA private key in PEM form",
                                        crate::config::spellings(AuthnConfig::PRIVATE_KEY),
                                    ),
                                    e,
                                )
                            })?;
                        prove_one_pair(&encoding, &decoding, signing)?;
                        Some(Signer {
                            key: encoding,
                            header,
                        })
                    }
                    None => None,
                };
                (
                    signer,
                    Verifier::Static {
                        key: decoding,
                        validation: validation(&options, signing, issuers),
                        handshake: validation(&options, signing, options.issuer.as_slice()),
                    },
                )
            }
            JwtKey::Jwks { uri, tls } => (
                None,
                Verifier::Jwks {
                    set: Jwks::new(uri, tls, &algorithms)?,
                    validations: algorithms
                        .iter()
                        .map(|algorithm| (*algorithm, validation(&options, *algorithm, issuers)))
                        .collect(),
                },
            ),
        };

        if matches!(holds, Holds::Rfc9068) {
            names_what_it_checks(&options, issuers)?;
            if signer.is_some() {
                names_no_credential(&options)?;
            }
        }
        Ok(Self {
            signer,
            verifier,
            explicit_typing: options.explicit_typing,
            expires_in: options.expires_in,
            audience: options.audience,
            issuer: options.issuer,
        })
    }

    /// Sign `claims` into a compact JWT this service mints for itself. Errors
    /// on a verify-only service (no encoding key), on a service naming no
    /// issuer or no audience of its own to stamp, on claims naming no subject
    /// or no client or holding a registered claim of another JSON type, or on a
    /// serialization failure.
    ///
    /// The token carries what the signer owns of RFC 9068 §2.2's required set
    /// — `iat`, `exp` this service's lifetime after it, a fresh `jti`, and the
    /// configured `aud` and `iss` — beside `claims`, which name the rest:
    /// `sub`, their [`actor_id`](PrincipalIdentity::actor_id) when they carry no
    /// such claim or a blank one, and `client_id`, the client the token was
    /// issued to, which claims naming none — absent, `null` or blank — do not
    /// mint. A claim `claims` already carry is never overwritten, so one
    /// RFC 7519 §4.1 or RFC 9068 §2.2 registers holding another JSON type than
    /// its specification gives it — a `client_id` or an `iss` that is no
    /// string, an `exp` that is no NumericDate, a `scope` outside RFC 6749
    /// §3.3's grammar — mints nothing, as do claims naming no subject; one they
    /// hold as `null` is left out, and a type that is no principal does not
    /// compile. A token for another resource is [`sign_for`](Self::sign_for)'s.
    ///
    /// ```compile_fail,E0277
    /// use nest_rs_authn::{JwtOptions, JwtService};
    ///
    /// let jwt = JwtService::new(JwtOptions::new("a-secret-padded-to-thirty-two-bytes")).unwrap();
    /// jwt.sign(&serde_json::json!({})).unwrap();
    /// ```
    pub fn sign<C: Serialize + PrincipalIdentity>(&self, claims: &C) -> Result<String, SignError> {
        let signer = self.signer()?;
        self.names_its_issuer()?;
        if self.audience.is_none() {
            return Err(SignError::new(format!(
                "this JwtService allows any audience, so a token it minted for itself would \
                 carry no `aud`, which RFC 9068 §2.2 requires — mint it for the resource it is \
                 meant for with `sign_for`, or set {} in place of {}",
                crate::config::spellings(AuthnConfig::AUDIENCE),
                AuthnConfig::ALLOW_ANY_AUDIENCE.var(AuthnConfig::NAMESPACE),
            )));
        }
        self.encode_access_token(signer, an_access_token_of(claims)?, None)
    }

    /// Sign `claims` into a compact JWT for `resource`, the RFC 8707 §2
    /// resource the token was requested for: its `aud`, whatever audience this
    /// service requires of its own, so only a verifier serving that resource
    /// accepts it.
    ///
    /// The token carries the stamps [`sign`](Self::sign) does but the
    /// audience. Errors on a blank `resource`, on `claims` naming an `aud` of
    /// their own, no subject, no client or a registered claim of another JSON
    /// type, on a verify-only service or one naming no issuer of its own to
    /// stamp, or on a serialization failure. Which resources a caller may be
    /// minted a token for is the issuer's to decide before it calls this.
    pub fn sign_for<C: Serialize + PrincipalIdentity>(
        &self,
        resource: &str,
        claims: &C,
    ) -> Result<String, SignError> {
        if resource.trim().is_empty() {
            return Err(SignError::new(
                "a blank resource names no resource to sign a token for",
            ));
        }
        let signer = self.signer()?;
        self.names_its_issuer()?;
        self.encode_access_token(signer, an_access_token_of(claims)?, Some(resource))
    }

    /// The signing half, or the refusal a verify-only service answers.
    fn signer(&self) -> Result<&Signer, SignError> {
        self.signer.as_ref().ok_or_else(|| {
            SignError::new("this JwtService is verify-only — no signing key configured")
        })
    }

    /// The refusal a bound service naming no issuer of its own answers when
    /// asked for an access token, which would carry no `iss`.
    fn names_its_issuer(&self) -> Result<(), SignError> {
        if self.issuer.is_some() {
            return Ok(());
        }
        Err(SignError::new(format!(
            "this JwtService reads the issuers it accepts off the resource it serves and names \
             none of its own, so a token it minted would carry no `iss`, which RFC 9068 §2.2 \
             requires — set {}",
            crate::config::spellings(AuthnConfig::ISSUER),
        )))
    }

    /// [`encode_with`](Self::encode_with) for an access token: the signer's own
    /// header, and its lifetime unless `claims` name their own.
    fn encode_access_token(
        &self,
        signer: &Signer,
        claims: Map<String, Value>,
        resource: Option<&str>,
    ) -> Result<String, SignError> {
        self.encode_with(signer, &signer.header, claims, resource, Lifetime::Signer)
    }

    /// Sign `claims` under `header` for `resource` — this service itself when
    /// `None` — stamping the signer's claims first, `exp` as `lifetime` says.
    fn encode_with(
        &self,
        signer: &Signer,
        header: &Header,
        claims: Map<String, Value>,
        resource: Option<&str>,
        lifetime: Lifetime,
    ) -> Result<String, SignError> {
        encode(
            header,
            &self.stamped(claims, resource, lifetime)?,
            &signer.key,
        )
        .map_err(|e| SignError::because("the claims could not be signed", e))
    }

    /// `claims` carrying `iat`, `exp` the configured lifetime after it (for a
    /// [`Lifetime::Signer`] token), a fresh `jti`, the configured `iss`, and as
    /// `aud` either `resource` or, for a token this service mints for itself,
    /// the configured audience.
    ///
    /// Verification requires `aud` and `iss`, so a claims struct omitting them
    /// would mint tokens its own verifier rejects. A claim the claims type
    /// carries is never overwritten — but an `aud` beside `resource`, which it
    /// would contradict, is refused, and so are [`Lifetime::Claims`] claims
    /// carrying no `exp`; one serialized as `null` is absent.
    fn stamped(
        &self,
        mut claims: Map<String, Value>,
        resource: Option<&str>,
        lifetime: Lifetime,
    ) -> Result<Map<String, Value>, SignError> {
        let signer_s_lifetime = match lifetime {
            Lifetime::Signer => Some(self.expires_in.as_secs()),
            Lifetime::Claims if claims.get("exp").is_none_or(Value::is_null) => {
                return Err(SignError::new(
                    "a handshake's claims carry no `exp` — name its lifetime with \
                     `JwtService::expiry_in(secs)`: a handshake never inherits the access-token \
                     lifetime",
                ));
            }
            Lifetime::Claims => None,
        };
        let audience = match resource {
            Some(resource) => {
                if claims.get("aud").is_some_and(|aud| !aud.is_null()) {
                    return Err(SignError::new(
                        "the claims carry an `aud` of their own beside the resource they are \
                         signed for — leave `aud` to the signer",
                    ));
                }
                Some(resource.to_owned())
            }
            None => self.audience.clone(),
        };
        let issued = get_current_timestamp();
        let stamps: [(&str, Option<Value>); 5] = [
            ("iat", Some(issued.into())),
            (
                "exp",
                signer_s_lifetime.map(|secs| issued.saturating_add(secs).into()),
            ),
            ("jti", Some(Uuid::new_v4().to_string().into())),
            ("aud", audience.map(Into::into)),
            ("iss", self.issuer.clone().map(Into::into)),
        ];
        for (key, stamp) in stamps {
            if let Some(stamp) = stamp
                && claims.get(key).is_none_or(Value::is_null)
            {
                claims.insert(key.to_owned(), stamp);
            }
        }
        Ok(claims)
    }

    /// Verify `token` and deserialize its claims into `C`, applying the pinned
    /// `exp`/`nbf`/`aud`/`iss` validation. Maps the failure to a typed
    /// [`AuthError`] (expired, bad signature, wrong algorithm, …).
    ///
    /// Against a JWK Set it may wait on one fetch of the set, bounded by
    /// [`JWKS_FETCH_TIMEOUT`](crate::JWKS_FETCH_TIMEOUT); a set that cannot be
    /// had is [`AuthError::Unavailable`], never a verdict on the token. Against
    /// a static key it never waits.
    ///
    /// A token its issuer bound to a key (`cnf`, RFC 7800 §3) is
    /// [`AuthError::SenderConstrained`]: this service reads a bearer token,
    /// which proves no key, so honouring it as one would drop the binding.
    pub async fn verify<C: DeserializeOwned>(&self, token: &str) -> Result<C, AuthError> {
        let data = match &self.verifier {
            Verifier::Static {
                key, validation, ..
            } => decode::<C>(token, key, validation).map_err(map_decode_error)?,
            Verifier::Jwks { set, validations } => {
                // The header is unsigned: it only picks among what the verifier
                // already accepts, and the signature then has to hold.
                let header = decode_header(token).map_err(map_decode_error)?;
                let Some((algorithm, validation)) = Algorithm::from_jwt(header.alg)
                    .and_then(|named| validations.iter().find(|(accepted, _)| *accepted == named))
                else {
                    return Err(AuthError::InvalidAlgorithm);
                };
                let key = set.key_for(header.kid.as_deref(), *algorithm).await?;
                decode::<C>(token, &key, validation).map_err(map_decode_error)?
            }
        };
        // RFC 9068 §4, case-insensitive (RFC 9110 §8.3.1), checked after the
        // signature so an unsigned header never steers it. `explicit_typing` off
        // relaxes the `at+jwt` check, never the reserved handshake namespace.
        let typ = data.header.typ.as_deref();
        if typ.is_some_and(is_reserved_handshake_typ) {
            return Err(AuthError::InvalidToken);
        }
        if self.explicit_typing {
            let typ = typ.unwrap_or_default();
            if !typ.eq_ignore_ascii_case(AT_JWT) && !typ.eq_ignore_ascii_case(AT_JWT_LONG) {
                return Err(AuthError::InvalidToken);
            }
        }
        if confirms_a_key(token) {
            return Err(AuthError::SenderConstrained);
        }
        Ok(data.claims)
    }

    /// Sign a short-lived **handshake** token — a value this deployment mints
    /// for one of its own flows (an OAuth transaction cookie), never a
    /// credential a resource server should accept.
    ///
    /// `typ` names the purpose (RFC 8725 §3.11): [`verify`](Self::verify)
    /// refuses this token whatever `explicit_typing` is, and
    /// [`verify_handshake`](Self::verify_handshake) refuses an access token.
    /// `purpose` names the flow (`"oauth-tx"`); the reserved media type is built
    /// from it.
    ///
    /// The token carries the stamps [`sign`](Self::sign) does but `exp`, which
    /// `claims` name themselves with [`expiry_in`](Self::expiry_in): claims
    /// carrying none are refused rather than given the access-token lifetime,
    /// and their registered claims are held to their JSON types as `sign`'s are.
    pub fn sign_handshake<C: Serialize>(
        &self,
        purpose: &str,
        claims: &C,
    ) -> Result<String, SignError> {
        let signer = self.signer()?;
        let mut header = signer.header.clone();
        header.typ = Some(handshake_typ(purpose));
        self.encode_with(
            signer,
            &header,
            typed_payload_of(claims)?,
            None,
            Lifetime::Claims,
        )
    }

    /// Verify a handshake token minted by [`sign_handshake`](Self::sign_handshake)
    /// for the same `purpose`.
    ///
    /// The type check is unconditional — a flow's separation from access tokens
    /// cannot depend on a configuration flag — and it is exact, so a
    /// transaction minted for one flow does not verify on another's.
    ///
    /// A handshake verifies only under the static key that signs this
    /// deployment's own: a service verifying an issuer's JWK Set mints none, and
    /// refuses as [`sign_handshake`](Self::sign_handshake) does.
    pub fn verify_handshake<C: DeserializeOwned>(
        &self,
        purpose: &str,
        token: &str,
    ) -> Result<C, AuthError> {
        let Verifier::Static { key, handshake, .. } = &self.verifier else {
            return Err(AuthError::failed(
                "this JwtService verifies an issuer's JWK Set — it verifies no handshake of \
                 this deployment's own",
            ));
        };
        let data = decode::<C>(token, key, handshake).map_err(map_decode_error)?;
        let found = data.header.typ.as_deref().unwrap_or_default();
        if !found.eq_ignore_ascii_case(&handshake_typ(purpose)) {
            return Err(AuthError::InvalidToken);
        }
        Ok(data.claims)
    }

    /// Absolute `exp` for a token that should live exactly `secs` seconds —
    /// a short-lived handshake token (the OAuth transaction), whose claims must
    /// name it: [`sign_handshake`](Self::sign_handshake) stamps no lifetime.
    ///
    /// Saturates rather than wrapping: a wrapped sum would mint a token already expired.
    pub fn expiry_in(&self, secs: u64) -> u64 {
        get_current_timestamp().saturating_add(secs)
    }

    /// The configured default token lifetime, in seconds — e.g. to report a
    /// token's `expires_in` in an OAuth token response.
    pub fn ttl_secs(&self) -> u64 {
        self.expires_in.as_secs()
    }
}

/// The service a suite forges tokens with, held to everything
/// [`JwtService::new`] holds but the issuer and the audience, which a token it
/// forges carries only where `options` name them.
pub fn forger(options: JwtOptions) -> Result<JwtService, AuthError> {
    JwtService::build(options, None, Holds::Nothing)
}

/// `claims` signed as `jwt` signs an access token, naming a subject or none as
/// written: what a suite forges for a verifier to refuse.
pub fn sign_unchecked<C: Serialize>(jwt: &JwtService, claims: &C) -> Result<String, SignError> {
    let signer = jwt.signer()?;
    jwt.encode_access_token(signer, payload_of(claims)?, None)
}

/// `claims` as what a JWT's payload is: a JSON object (RFC 7519 §7.2).
fn payload_of<C: Serialize>(claims: &C) -> Result<Map<String, Value>, SignError> {
    match serde_json::to_value(claims) {
        Ok(Value::Object(payload)) => Ok(payload),
        Ok(_) => Err(SignError::new("the claims serialize to no JSON object")),
        Err(e) => Err(SignError::because("the claims could not be serialized", e)),
    }
}

/// [`payload_of`], every registered claim it carries held to its JSON type and
/// one it holds as `null` left out.
fn typed_payload_of<C: Serialize>(claims: &C) -> Result<Map<String, Value>, SignError> {
    let mut payload = payload_of(claims)?;
    held_to_their_types(&mut payload)?;
    Ok(payload)
}

/// `claims` as an access token's payload, each registered claim held to its
/// JSON type, its `sub` theirs or, when they carry none, their actor, and its
/// `client_id` theirs: RFC 9068 §2.2 requires both, strings by RFC 7519 §4.1.2
/// and RFC 8693 §4.3, and a blank one names no one.
fn an_access_token_of<C: Serialize + PrincipalIdentity>(
    claims: &C,
) -> Result<Map<String, Value>, SignError> {
    let mut payload = typed_payload_of(claims)?;
    if !names(&payload, "sub") {
        let Some(actor) = claims.actor_id().filter(|actor| !actor.trim().is_empty()) else {
            return Err(SignError::new(
                "the claims name no subject: RFC 9068 §2.2 requires `sub`, which their \
                 `actor_id` supplies when they carry none",
            ));
        };
        payload.insert("sub".to_owned(), actor.into());
    }
    if !names(&payload, "client_id") {
        return Err(SignError::new(
            "the claims name no client: RFC 9068 §2.2 requires `client_id`, the client the \
             token is issued to — a user's token names the client the user signed in through",
        ));
    }
    Ok(payload)
}

/// Whether `payload` holds `claim` as a string that is not blank.
fn names(payload: &Map<String, Value>, claim: &str) -> bool {
    payload
        .get(claim)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

/// Refused, naming the settings it lacks, when `options` leave nothing to check
/// a token's `iss` against among `issuers`, or its `aud` against: RFC 9068 §4
/// has a resource server check both, and §2.2 has every access token carry
/// both. [`JwtOptions::allow_any_audience`] stands in for the audience.
fn names_what_it_checks(options: &JwtOptions, issuers: &[String]) -> Result<(), AuthError> {
    let lacking: Vec<_> = [
        issuers
            .is_empty()
            .then_some(("no issuer", AuthnConfig::ISSUER)),
        (options.audience.is_none() && !options.allow_any_audience)
            .then_some(("no audience", AuthnConfig::AUDIENCE)),
    ]
    .into_iter()
    .flatten()
    .collect();
    if lacking.is_empty() {
        return Ok(());
    }
    let named = lacking
        .iter()
        .map(|(what, _)| *what)
        .collect::<Vec<_>>()
        .join(" and ");
    let settings = lacking
        .iter()
        .map(|(_, field)| crate::config::spellings(*field))
        .collect::<Vec<_>>()
        .join(", and ");
    Err(AuthError::failed(format!(
        "this JwtService names {named}: RFC 9068 §2.2 has every access token carry the `iss` \
         and the `aud` it is minted under, and §4 has a resource server refuse a token naming \
         another or none — set {settings}"
    )))
}

/// Refused, naming the setting and never its value, when the issuer or the audience is a
/// URL carrying userinfo: every token this service mints names both, and whoever holds
/// one reads them.
fn names_no_credential(options: &JwtOptions) -> Result<(), AuthError> {
    for (named, field) in [
        (&options.issuer, AuthnConfig::ISSUER),
        (&options.audience, AuthnConfig::AUDIENCE),
    ] {
        if named.as_deref().is_some_and(value_carries_userinfo) {
            return Err(AuthError::failed(format!(
                "{}, carries userinfo, which every token this app mints would hand its holder — \
                 name the host alone",
                crate::config::spellings(field),
            )));
        }
    }
    Ok(())
}

/// The one claim a bearer token's verification reads besides what the claims
/// type does.
#[derive(Deserialize)]
struct Confirmation {
    cnf: Option<IgnoredAny>,
}

/// Whether `token`, whose signature already held, carries `cnf`. Read off the
/// payload, as the claims type may not name it; what does not read as one is
/// no token to serve.
fn confirms_a_key(token: &str) -> bool {
    token
        .split('.')
        .nth(1)
        .and_then(|payload| URL_SAFE_NO_PAD.decode(payload).ok())
        .and_then(|payload| serde_json::from_slice::<Confirmation>(&payload).ok())
        .is_none_or(|payload| payload.cnf.is_some())
}

/// The validation every token meets, for one `algorithm`, its `iss` one of
/// `issuers` when any.
fn validation(options: &JwtOptions, algorithm: Algorithm, issuers: &[String]) -> Validation {
    let mut validation = Validation::new(algorithm.jwt());
    // Pinned, not left to a library default a future version could flip.
    validation.validate_exp = true;
    validation.validate_nbf = true;
    validation.leeway = options.leeway.as_secs();
    // RFC 7519 §4.1.3 is jsonwebtoken's `validate_aud`: on whether or not an
    // audience is configured, so an unconfigured verifier still refuses a
    // token minted for a sibling service by the shared issuer.
    validation.validate_aud = !options.allow_any_audience;
    // `set_audience`/`set_issuer` only compare a claim the token carries;
    // requiring it makes an omitting token fail closed.
    if let Some(aud) = &options.audience {
        validation.set_audience(&[aud.as_str()]);
        validation.required_spec_claims.insert("aud".to_owned());
    }
    if !issuers.is_empty() {
        validation.set_issuer(issuers);
        validation.required_spec_claims.insert("iss".to_owned());
    }
    // No `iss` twin of `validate_aud`: RFC 7519 §4.1.1 states no such clause.
    validation
}

fn map_decode_error(err: jsonwebtoken::errors::Error) -> AuthError {
    let mapped = match err.kind() {
        ErrorKind::ExpiredSignature => AuthError::Expired,
        ErrorKind::InvalidSignature => AuthError::InvalidSignature,
        ErrorKind::InvalidAlgorithm => AuthError::InvalidAlgorithm,
        ErrorKind::ImmatureSignature => AuthError::NotYetValid,
        _ => AuthError::InvalidToken,
    };
    // `AuthnGuard` files the one `warn` per failure; this stays `debug`.
    if !matches!(mapped, AuthError::Expired) {
        // A claim that does not decode is said without the value serde quotes.
        let error = match err.kind() {
            ErrorKind::Json(json) => format!(
                "the token's JSON does not decode: {}",
                nest_rs_core::DecodeError::new(json)
            ),
            _ => nest_rs_core::error_message(&err),
        };
        tracing::debug!(target: crate::TARGET, error = %error, "JWT verification failed");
    }
    mapped
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    /// `options` naming the issuer and the audience a service requires.
    fn named(mut options: JwtOptions) -> JwtOptions {
        options.issuer = Some("https://auth.example".into());
        options.audience = Some("https://api.example".into());
        options
    }

    fn refusal(options: JwtOptions) -> String {
        match JwtService::new(options) {
            Err(refused @ AuthError::Failed { .. }) => nest_rs_core::error_message(&refused),
            Err(other) => panic!("refused as {other:?}"),
            Ok(_) => panic!("built"),
        }
    }

    /// RFC 8725 §3.1: what a JWK Set verifies is the verifier's, and no HMAC
    /// algorithm is among it — the set is public.
    #[test]
    fn a_jwk_set_never_accepts_an_hmac_algorithm() {
        for hmac in [Algorithm::HS256, Algorithm::HS384, Algorithm::HS512] {
            let mut options = JwtOptions::jwks("https://issuer.example/jwks");
            options.algorithms = vec![Algorithm::RS256, hmac];
            let refused = refusal(options);
            assert!(
                refused.contains("algorithm cannot be used with a JWK Set"),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_jwk_set_accepts_every_asymmetric_algorithm_by_default() {
        let options = JwtOptions::jwks("https://issuer.example/jwks");
        assert_eq!(options.algorithms.len(), 9, "{:?}", options.algorithms);
        assert!(
            options
                .algorithms
                .iter()
                .all(|algorithm| algorithm.family() != Family::Hmac)
        );
        JwtService::new(named(options)).expect("the default set fits a JWK Set");
    }

    #[test]
    fn a_list_of_algorithms_reads_as_a_sentence() {
        assert_eq!(
            one_of(algorithms_of(&[Family::Hmac])),
            "HS256, HS384 or HS512"
        );
        assert_eq!(one_of(algorithms_of(&[Family::Ed])), "EdDSA");
    }

    #[test]
    fn a_static_key_signs_with_one_algorithm() {
        let mut options = JwtOptions::new(SECRET.repeat(2));
        options.algorithms = vec![Algorithm::HS256, Algorithm::HS512];
        let refused = refusal(options);
        assert!(
            refused.contains("names 2 algorithms") && refused.contains("ALGORITHMS"),
            "{refused}"
        );

        let mut repeated = JwtOptions::new(SECRET);
        repeated.algorithms = vec![Algorithm::HS256, Algorithm::HS256];
        JwtService::new(named(repeated)).expect("a repeat is one algorithm");
    }

    #[test]
    fn no_algorithm_at_all_is_refused() {
        let mut options = JwtOptions::jwks("https://issuer.example/jwks");
        options.algorithms.clear();
        assert!(refusal(options).contains("names no algorithm"));
    }

    /// The service a JWK Set backs mints nothing — handshakes included.
    #[test]
    fn a_jwk_set_service_signs_nothing() {
        let jwt =
            JwtService::new(named(JwtOptions::jwks("https://issuer.example/jwks"))).expect("built");
        assert!(sign_unchecked(&jwt, &serde_json::json!({})).is_err());
        assert!(
            jwt.sign_handshake("oauth-tx", &serde_json::json!({}))
                .is_err()
        );
        assert!(matches!(
            jwt.verify_handshake::<serde_json::Value>("oauth-tx", "a.b.c"),
            Err(AuthError::Failed { .. })
        ));
    }

    /// Every token minted names both, so a credential in either reaches whoever holds
    /// one; a service that only verifies hands its settings to no one.
    #[test]
    fn a_service_that_signs_names_no_credential_in_its_tokens() {
        type Setter = fn(&mut JwtOptions, &str);
        let settings: [(Setter, &str); 2] = [
            (|o, url| o.issuer = Some(url.into()), "ISSUER"),
            (|o, url| o.audience = Some(url.into()), "AUDIENCE"),
        ];
        for (set, key) in settings {
            for url in [
                "https://admin:s3cr3t@auth.example",
                "https://s3cr3t@auth.example",
                "https://admin:s3/cr3t@auth.example",
            ] {
                let mut signing = named(JwtOptions::new(SECRET));
                set(&mut signing, url);
                let refused = refusal(signing);
                assert!(
                    refused.contains(&nest_rs_config::var_name("authn", key))
                        && refused.contains("userinfo"),
                    "{refused}"
                );
                assert!(!refused.contains("cr3t"), "{refused}");

                let mut verifying = named(JwtOptions::jwks("https://auth.example/jwks"));
                set(&mut verifying, url);
                assert!(JwtService::new(verifying).is_ok(), "{key}={url}");
            }
        }
    }

    /// Bound to a protected resource, a service that signs takes its audience from the
    /// binding, where `AUDIENCE` stands when it is set: held to the same rule.
    #[test]
    fn a_service_bound_to_a_resource_names_no_credential_in_its_tokens() {
        let bound = |audience: &str| {
            JwtService::bound(
                JwtOptions::new(SECRET),
                &ResourceBinding {
                    audience: audience.into(),
                    issuers: vec!["https://auth.example".into()],
                },
            )
        };
        let Err(refused) = bound("https://admin:s3cr3t@api.example") else {
            panic!("every token it signs would name the credential");
        };
        let refused = nest_rs_core::error_message(&refused);
        assert!(
            refused.contains(&nest_rs_config::var_name("authn", "AUDIENCE"))
                && refused.contains("userinfo"),
            "{refused}"
        );
        assert!(!refused.contains("s3cr3t"), "{refused}");
        assert!(bound("https://api.example").is_ok());
    }

    /// RFC 7519 §2 lets `iss` be any string: one that is no URL holds no userinfo, nor
    /// does an `@` the parser reads in a path.
    #[test]
    fn an_issuer_holding_no_userinfo_still_names_a_signing_service() {
        for issuer in [
            "acme",
            "urn:acme:auth",
            "mailto:auth@acme.example",
            "https://auth.example:8443/@acme",
        ] {
            let mut options = named(JwtOptions::new(SECRET));
            options.issuer = Some(issuer.into());
            assert!(JwtService::new(options).is_ok(), "{issuer}");
        }
    }
}
