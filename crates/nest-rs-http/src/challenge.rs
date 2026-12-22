//! The `WWW-Authenticate: Bearer` challenge grammar — RFC 6750 §3.

use http::{HeaderValue, header};
use nest_rs_guards::{BearerErrorCode, Scope};

use crate::response::Response;

pub use crate::problem::BEARER;

/// Mark a `401` as no resource challenge, by inserting it into the response's
/// extensions.
///
/// A password-login rejection or a token-endpoint refusal means *these
/// credentials are wrong*, not *go discover an authorization server*; the RFC
/// 9728 interceptor (`nest-rs-oauth-resource`) reads this and leaves the
/// response alone, so it carries the challenge it was built with — the bare
/// `Bearer` the edge gives a raw-text `401` it lifts.
///
/// An app whose own `401` means the same thing marks it the same way.
#[derive(Clone, Copy, Debug)]
pub struct NoBearerChallenge;

/// Render `Bearer error="<code>"` — the minimal conformant challenge.
///
/// A code's grammar holds nothing a quoted string escapes.
fn bearer_error(code: BearerErrorCode) -> String {
    format!(r#"{BEARER} error="{code}""#)
}

/// Render `Bearer error="<code>", error_description="<why>"` — §3's optional
/// second parameter, for the sites that hold a client-safe reason.
///
/// `why` is quoted verbatim, so it must be a message the framework composed:
/// a `"` in it would end the parameter early.
pub fn bearer_error_described(code: BearerErrorCode, why: &str) -> String {
    format!(r#"{BEARER} error="{code}", error_description="{why}""#)
}

/// Write `WWW-Authenticate: Bearer error="<code>"` onto a refusal, replacing
/// whatever stood there.
pub fn stamp_bearer_error(res: &mut Response, code: BearerErrorCode) {
    stamp_bearer_error_on(res.headers_mut(), code);
}

/// Write `WWW-Authenticate: Bearer error="insufficient_scope", scope="<…>"`
/// onto a refusal: RFC 6750 §3's `scope`, the scopes the request needs, every
/// one of them, space-delimited, left out when there is none to name.
pub(crate) fn stamp_insufficient_scope(res: &mut Response, scopes: &[Scope]) {
    let refused = bearer_error(BearerErrorCode::INSUFFICIENT_SCOPE);
    let challenge = if scopes.is_empty() {
        refused
    } else {
        format!(r#"{refused}, scope="{}""#, scopes.join(" "))
    };
    write(res.headers_mut(), challenge);
}

/// [`stamp_bearer_error`] on a head's headers, whichever response holds them.
pub(crate) fn stamp_bearer_error_on(headers: &mut http::HeaderMap, code: BearerErrorCode) {
    write(headers, bearer_error(code));
}

/// `challenge` in place of whatever stood under the name.
fn write(headers: &mut http::HeaderMap, challenge: String) {
    // A code and a scope, each held to its grammar by its type, always encode.
    let challenge =
        HeaderValue::try_from(challenge).unwrap_or_else(|_| HeaderValue::from_static(BEARER));
    headers.insert(header::WWW_AUTHENTICATE, challenge);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn challenge(scopes: &[Scope]) -> String {
        let mut res = Response::builder().finish();
        stamp_insufficient_scope(&mut res, scopes);
        res.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .expect("ASCII")
            .to_owned()
    }

    #[test]
    fn the_scope_attribute_lists_every_scope_needed() {
        assert_eq!(
            challenge(&["posts:read", "audit"].map(Scope::new)),
            r#"Bearer error="insufficient_scope", scope="posts:read audit""#,
        );
    }

    #[test]
    fn an_empty_set_answers_the_bare_challenge() {
        assert_eq!(challenge(&[]), r#"Bearer error="insufficient_scope""#);
    }
}
