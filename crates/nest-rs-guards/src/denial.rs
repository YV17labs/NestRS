//! [`Denial`] — transport-agnostic guard rejection.
//!
//! A guard returns `Err(Denial::...)`; each edge renders it in its native
//! error form.

use std::any::TypeId;
use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

use nest_rs_core::__private::AttachedLocale;
use nest_rs_core::{MissingAmbientError, UnitContext};

use crate::stage::attached_locale;
use crate::{BearerErrorCode, Scope};

/// What a [`Guard`](crate::Guard) returns on rejection: a class, the sentence
/// the client reads, and what the edge files beside it — the
/// [`reason`](Self::reason) a guard names and the [`source`](Error::source) of
/// a refusal something failed behind.
///
/// Built by its class's constructor, then the structured fields:
///
/// ```
/// use nest_rs_guards::Denial;
///
/// let denial = Denial::forbidden("this author may not publish").with_reason("banned_author");
/// assert_eq!(denial.http_status(), 403);
/// assert_eq!(denial.reason(), Some("banned_author"));
/// ```
#[derive(Clone, Debug)]
pub struct Denial {
    class: Class,
    message: Cow<'static, str>,
    reason: Option<&'static str>,
    source: Option<Arc<dyn Error + Send + Sync>>,
    /// The language a guard ahead of the refusing one attached, which ends with the stage.
    /// Boxed, since a guard returns its denial by value.
    locale: Option<Box<AttachedLocale>>,
}

/// A denial's class, and what that class carries.
#[derive(Clone, Debug)]
pub(crate) enum Class {
    /// 401 — authentication missing or invalid.
    Unauthorized,
    /// 401 — a credential was presented and rejected, with the RFC 6750 §3.1
    /// code saying why.
    InvalidCredential { code: BearerErrorCode },
    /// 403 — the caller may not perform this operation.
    Forbidden,
    /// 403 — the token is valid but too narrow (RFC 6750 §3.1).
    InsufficientScope { required: Vec<Scope> },
    /// 429 — rate limit exceeded.
    RateLimited { retry_after_secs: u32 },
    /// 503 — something the guard depends on did not answer.
    Unavailable { retry_after_secs: Option<u32> },
    /// 500 — a wiring defect surfaced at request time.
    Internal,
}

impl Denial {
    fn of(class: Class, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            class,
            message: message.into(),
            reason: None,
            source: None,
            locale: None,
        }
    }

    /// A `401 Unauthorized` denial — authentication is missing or invalid.
    pub fn unauthorized(message: impl Into<Cow<'static, str>>) -> Self {
        Self::of(Class::Unauthorized, message)
    }

    /// A `401` for a credential that was **presented and rejected**, with the
    /// RFC 6750 §3.1 code saying why — [`BearerErrorCode::INVALID_TOKEN`] for every
    /// credential this framework rejects. Use it rather than [`unauthorized`](Self::unauthorized)
    /// whenever a credential actually arrived: a request with no credential is
    /// told no reason (RFC 6750 §3), so a client can tell "refresh and retry"
    /// from "start discovery".
    pub fn invalid_credential(
        message: impl Into<Cow<'static, str>>,
        code: BearerErrorCode,
    ) -> Self {
        Self::of(Class::InvalidCredential { code }, message)
    }

    /// A `403 Forbidden` denial — authenticated but not permitted.
    pub fn forbidden(message: impl Into<Cow<'static, str>>) -> Self {
        Self::of(Class::Forbidden, message)
    }

    /// A `403 Forbidden` denial for a token too narrow to authorize the
    /// operation — `required` names the scopes the request needs, every one of
    /// them (RFC 6750 §3's `scope`), and reaches the client as the
    /// `insufficient_scope` challenge. Empty is legal — a deployment may refuse
    /// without naming its internals — and then it renders as a plain `403`.
    ///
    /// ```
    /// use nest_rs_guards::{Denial, Scope};
    ///
    /// const POSTS_WRITE: Scope = Scope::new("posts:write");
    ///
    /// let denial = Denial::insufficient_scope([POSTS_WRITE], "this token may not write posts");
    /// assert_eq!(denial.required_scopes(), [POSTS_WRITE]);
    /// ```
    ///
    /// A string is no scope, so no denial names one outside RFC 6749 §3.3's grammar:
    ///
    /// ```compile_fail,E0271
    /// use nest_rs_guards::Denial;
    ///
    /// let denial = Denial::insufficient_scope(["posts write"], "this token may not write posts");
    /// ```
    pub fn insufficient_scope(
        required: impl IntoIterator<Item = Scope>,
        message: impl Into<Cow<'static, str>>,
    ) -> Self {
        let required = required.into_iter().collect();
        Self::of(Class::InsufficientScope { required }, message)
    }

    /// A `429 Too Many Requests` denial with the `Retry-After` hint.
    pub fn rate_limited(retry_after_secs: u32, message: impl Into<Cow<'static, str>>) -> Self {
        Self::of(Class::RateLimited { retry_after_secs }, message)
    }

    /// A `503 Service Unavailable` denial — the request could not be evaluated
    /// because something the guard depends on did not answer, an identity
    /// store or provider: the caller did nothing wrong, so it is no `401`
    /// (RFC 9110 §15.6.4) — with the `Retry-After` hint when it is known. What
    /// failed goes in [`with_source`](Self::with_source).
    pub fn unavailable(
        retry_after_secs: Option<u32>,
        message: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::of(Class::Unavailable { retry_after_secs }, message)
    }

    /// A `500` denial — a wiring defect surfaced at request time (an
    /// authorization guard ran before any authentication guard attached an
    /// identity). Its message is the server's own: the client reads only its
    /// class.
    pub fn internal(message: impl Into<Cow<'static, str>>) -> Self {
        Self::of(Class::Internal, message)
    }

    /// Name why this guard refused, in lowercase snake case (`banned_author`,
    /// `not_a_user`): the `reason` field of the line the edge files for the
    /// denial. An operator's word, never the client's: no edge answers it.
    #[must_use]
    pub fn with_reason(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    /// Keep what failed behind this denial as its [`source`](Error::source),
    /// every link as the type it is ([`boxed_error`](nest_rs_core::boxed_error)),
    /// so a driver's own sayer still claims its link. The edge files its chain;
    /// the client never reads it. A source never quotes a value the caller
    /// sent: its chain reaches a log line.
    #[must_use]
    pub fn with_source(
        mut self,
        source: impl Into<Box<dyn Error + Send + Sync>> + 'static,
    ) -> Self {
        self.source = Some(Arc::from(nest_rs_core::boxed_error(source)));
        self
    }

    /// Why the guard refused, as it named it with
    /// [`with_reason`](Self::with_reason).
    pub fn reason(&self) -> Option<&'static str> {
        self.reason
    }

    /// The `Retry-After` value this denial carries, in seconds: a rate limit's
    /// always, an unavailable dependency's when it is known, nothing else's.
    pub fn retry_after_secs(&self) -> Option<u32> {
        match self.class {
            Class::RateLimited { retry_after_secs } => Some(retry_after_secs),
            Class::Unavailable { retry_after_secs } => retry_after_secs,
            _ => None,
        }
    }

    /// The RFC 6750 §3.1 error code this denial reports on the
    /// `WWW-Authenticate` challenge, or `None` when the specification says to
    /// report none.
    pub fn bearer_error(&self) -> Option<BearerErrorCode> {
        match self.class {
            Class::InvalidCredential { code } => Some(code),
            Class::InsufficientScope { .. } => Some(BearerErrorCode::INSUFFICIENT_SCOPE),
            _ => None,
        }
    }

    /// HTTP status code analog — the value transports report, and the class a
    /// caller tells denials apart by.
    pub fn http_status(&self) -> u16 {
        match self.class {
            Class::Unauthorized | Class::InvalidCredential { .. } => 401,
            Class::Forbidden | Class::InsufficientScope { .. } => 403,
            Class::RateLimited { .. } => 429,
            Class::Internal => 500,
            Class::Unavailable { .. } => 503,
        }
    }

    /// The scopes the refused operation needs, every one of them — empty for
    /// every denial that is not about scope, and for an insufficient-scope one
    /// that names none.
    pub fn required_scopes(&self) -> &[Scope] {
        match &self.class {
            Class::InsufficientScope { required } => required,
            _ => &[],
        }
    }

    /// The human-readable sentence: what a `4xx` answers, and a `5xx`'s
    /// account for the operator alone.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// This denial, answered in the language `cx`'s guards attached before it.
    pub(crate) fn spoken_by(mut self, cx: &UnitContext<'_>) -> Self {
        self.locale = attached_locale(cx).map(Box::new);
        self
    }

    pub(crate) fn locale(&self) -> Option<AttachedLocale> {
        self.locale.as_deref().copied()
    }

    /// The denial's class, for this crate's renderings.
    pub(crate) fn class(&self) -> &Class {
        &self.class
    }
}

/// What failed behind `denial`, as the `error` field of the line an edge files
/// for it: the cause's whole chain when the denial keeps one, a `5xx`'s message
/// first, and nothing otherwise — a guard's own text may name what no line
/// carries, and a `4xx`'s is the client's, in its language. The client never
/// reads it.
pub(crate) fn failure_chain(denial: &Denial) -> Option<String> {
    let cause = Error::source(denial)?;
    Some(match denial.http_status() {
        500..=599 => nest_rs_core::error_message(denial),
        _ => nest_rs_core::error_message(cause),
    })
}

/// The denial a class gate's `refused` carries, for the edge to render as it
/// renders a guard's; an opaque one, filed at `error`, for a gate that failed
/// with anything else — a gate's failure is a refusal, never a pass.
pub fn denial_of(refused: &nest_rs_core::Failure) -> Denial {
    refused.find::<Denial>().cloned().unwrap_or_else(|| {
        tracing::error!(
            target: nest_rs_core::target::LAYERS,
            error = %nest_rs_core::error_message(refused.error()),
            "a class gate refused with no denial",
        );
        Denial::internal("a class gate refused with no denial")
    })
}

/// The reason a denial built from a [`MissingAmbientError`] names.
pub(crate) const MISSING_AMBIENT: &str = "missing_ambient";

/// What a refused caller is told when no principal backs the unit.
pub use nest_rs_core::__private::sentence::UNAUTHENTICATED;

/// The reason a denial of a caller no principal backs names.
pub const ANONYMOUS_CALLER: &str = "anonymous_caller";

/// On a request in band where a strategy found no credential: a gated unit it carries
/// refuses its caller, as a route under that strategy's guard does, whatever principal
/// another one attached.
pub struct NoCredential;

impl nest_rs_core::AmbientValue for NoCredential {}

/// The refusal of a caller no principal backs.
pub fn anonymous_denial() -> Denial {
    Denial::unauthorized(UNAUTHENTICATED).with_reason(ANONYMOUS_CALLER)
}

/// The principal `guard` declares requiring, when `denial` is its `require`
/// finding it absent: the boot proved a guard attaching it runs ahead, so the
/// absence is a caller that guard admitted without one.
pub fn required_principal_absent(denial: &Denial, guard: &dyn crate::Guard) -> Option<TypeId> {
    let missing = denial
        .source
        .as_deref()?
        .downcast_ref::<MissingAmbientError>()?;
    let expected = guard.expected_principal()?;
    (!expected.or_visitor && missing.type_id == expected.type_id).then_some(expected.type_id)
}

/// The caller's refusal `denial` is, where `guard` found the principal it
/// requires absent; `denial` itself for any other.
pub(crate) fn by_cause(denial: Denial, guard: &dyn crate::Guard) -> Denial {
    match required_principal_absent(&denial, guard) {
        Some(_) => anonymous_denial(),
        None => denial,
    }
}

/// A wiring precondition a guard's `?` met
/// ([`UnitContext::require`](nest_rs_core::UnitContext::require)): a `500`,
/// filed once at `error` by the edge with the guard and the value it named.
impl From<MissingAmbientError> for Denial {
    fn from(missing: MissingAmbientError) -> Self {
        Self::internal("a value the guard requires is not ambient")
            .with_reason(MISSING_AMBIENT)
            .with_source(missing)
    }
}

/// The reason, as a log line or a failure chain reads it.
impl fmt::Display for Denial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl Error for Denial {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn Error + 'static))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct StoreDown;

    impl fmt::Display for StoreDown {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("the identity store refused the connection")
        }
    }

    impl Error for StoreDown {}

    #[test]
    fn an_unavailable_denial_keeps_what_failed_as_its_source() {
        let denial =
            Denial::unavailable(Some(30), "the identity store is down").with_source(StoreDown);
        assert_eq!(denial.http_status(), 503);
        assert_eq!(denial.retry_after_secs(), Some(30));
        assert_eq!(denial.message(), "the identity store is down");
        assert_eq!(
            nest_rs_core::error_message(&denial),
            "the identity store is down: the identity store refused the connection",
        );
        assert!(
            Denial::unavailable(None, "down").source().is_none(),
            "a denial built without a cause has none",
        );
    }

    /// A driver's error quoting a value, said without it by the driver's
    /// [`SafeLink`](nest_rs_core::SafeLink).
    #[derive(Debug)]
    struct Quoting;

    impl fmt::Display for Quoting {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("row refused: ada@example.com")
        }
    }

    impl Error for Quoting {}

    fn say(_: &Quoting) -> Option<String> {
        Some("row refused".to_owned())
    }

    nest_rs_core::inventory::submit! { nest_rs_core::SafeLink::of(&say) }

    /// A cause handed over as an `anyhow::Error` keeps its links' types, so
    /// the driver's sayer still claims its own and the value stays out of the
    /// line; anyhow's own conversion boxes a wrapper whose `source` skips them.
    #[test]
    fn an_anyhow_cause_is_said_by_its_links_own_sayers() {
        let cause = nest_rs_core::anyhow::Error::new(Quoting);
        let denial = Denial::unavailable(None, "the identity store is down").with_source(cause);
        assert_eq!(
            nest_rs_core::error_message(&denial),
            "the identity store is down: row refused",
        );
    }

    #[test]
    fn a_denial_keeping_its_cause_or_the_servers_has_a_chain_to_file() {
        let sourced =
            Denial::unavailable(None, "the identity store is down").with_source(StoreDown);
        assert_eq!(
            failure_chain(&sourced).as_deref(),
            Some("the identity store is down: the identity store refused the connection"),
        );
        assert_eq!(
            failure_chain(&Denial::internal("redis at 10.0.3.7 refused")),
            None,
            "a guard's own text never reaches a line",
        );
        let refused = Denial::forbidden("no").with_source(StoreDown);
        assert_eq!(
            failure_chain(&refused).as_deref(),
            Some("the identity store refused the connection"),
            "a 4xx's message is its client's, in its language",
        );
        assert_eq!(
            failure_chain(&Denial::forbidden("not yours")),
            None,
            "a 4xx's message is the client's sentence",
        );
    }

    #[test]
    fn a_denial_names_its_reason_for_the_line_alone() {
        let denial = Denial::forbidden("writing a post takes a token naming a user")
            .with_reason("not_a_user");
        assert_eq!(denial.reason(), Some("not_a_user"));
        assert_eq!(
            denial.message(),
            "writing a post takes a token naming a user"
        );
        assert_eq!(Denial::forbidden("no").reason(), None);
    }

    #[test]
    fn a_scope_denial_names_rfc_6750s_code() {
        let denial = Denial::insufficient_scope([Scope::new("posts:write")], "a narrower token");
        assert_eq!(
            denial.bearer_error(),
            Some(BearerErrorCode::INSUFFICIENT_SCOPE)
        );
        assert_eq!(denial.required_scopes(), [Scope::new("posts:write")]);
    }
}
