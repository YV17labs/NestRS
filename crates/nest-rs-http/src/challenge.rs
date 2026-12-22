//! The `WWW-Authenticate: Bearer` challenge grammar — RFC 6750 §3.

use http::{HeaderValue, header};
use nest_rs_guards::__private::is_scope_token;

use crate::response::Response;
use crate::response_header::set_response_header;

pub use crate::problem::BEARER;

/// RFC 6750 §3.1's `invalid_request` — the request is malformed as a
/// credential-bearing request (a repeated parameter, more than one method used
/// to transmit the token).
pub const INVALID_REQUEST: &str = "invalid_request";

/// RFC 6750 §3.1's `invalid_token` — a credential arrived and was refused
/// (expired, malformed, revoked, or wrong signature).
pub const INVALID_TOKEN: &str = "invalid_token";

/// RFC 6750 §3.1's `insufficient_scope` — the credential verified but does not
/// carry the scope the operation requires.
pub const INSUFFICIENT_SCOPE: &str = "insufficient_scope";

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
/// `code` is always a constant from §3.1's closed set, never caller data, so
/// nothing in it needs escaping.
fn bearer_error(code: &str) -> String {
    format!(r#"{BEARER} error="{code}""#)
}

/// Render `Bearer error="<code>", error_description="<why>"` — §3's optional
/// second parameter, for the sites that hold a client-safe reason.
///
/// `why` is quoted verbatim, so it must be a message the framework composed:
/// a `"` in it would end the parameter early.
pub fn bearer_error_described(code: &str, why: &str) -> String {
    format!(r#"{BEARER} error="{code}", error_description="{why}""#)
}

/// Write `WWW-Authenticate: Bearer error="<code>"` onto a refusal, replacing
/// whatever stood there; a code no header carries is said at `error` and
/// leaves the response as it was.
pub fn stamp_bearer_error(res: &mut Response, code: &str) {
    stamp_bearer_error_on(res.headers_mut(), code);
}

/// Write `WWW-Authenticate: Bearer error="insufficient_scope", scope="<…>"`
/// onto a refusal: RFC 6750 §3's `scope`, the scopes the request needs, every
/// one of them, space-delimited. A scope outside RFC 6749 §3.3's grammar, which
/// a quoted string could not carry, leaves the challenge without the attribute
/// and files a `warn` naming the set: the scopes are the rule's own literals.
pub(crate) fn stamp_insufficient_scope(res: &mut Response, scopes: &[String]) {
    if scopes.is_empty() {
        stamp_bearer_error(res, INSUFFICIENT_SCOPE);
        return;
    }
    if scopes.iter().all(|scope| is_scope_token(scope))
        && let Ok(value) = HeaderValue::try_from(format!(
            r#"{BEARER} error="{INSUFFICIENT_SCOPE}", scope="{}""#,
            scopes.join(" ")
        ))
    {
        res.headers_mut().insert(header::WWW_AUTHENTICATE, value);
        return;
    }
    tracing::warn!(
        target: crate::target::HTTP,
        scopes = scopes.join(" "),
        "a required scope is not a scope-token; the challenge is sent without its scope attribute",
    );
    stamp_bearer_error(res, INSUFFICIENT_SCOPE);
}

/// [`stamp_bearer_error`] on a head's headers, whichever response holds them.
pub(crate) fn stamp_bearer_error_on(headers: &mut http::HeaderMap, code: &str) {
    set_response_header(headers, header::WWW_AUTHENTICATE, &bearer_error(code));
}

#[cfg(test)]
mod tests {
    use nest_rs_testing::LogCapture;

    use super::*;

    const LEFT_OUT: &str =
        "a required scope is not a scope-token; the challenge is sent without its scope attribute";

    fn challenge(scopes: &[&str]) -> String {
        let mut res = Response::builder().finish();
        let scopes: Vec<String> = scopes.iter().map(|&scope| scope.to_owned()).collect();
        stamp_insufficient_scope(&mut res, &scopes);
        res.headers()[header::WWW_AUTHENTICATE]
            .to_str()
            .expect("ASCII")
            .to_owned()
    }

    #[test]
    fn the_scope_attribute_lists_every_scope_needed() {
        let logs = LogCapture::install();
        assert_eq!(
            challenge(&["posts:read", "audit"]),
            r#"Bearer error="insufficient_scope", scope="posts:read audit""#,
        );
        logs.expect_none(crate::target::HTTP, LEFT_OUT);
    }

    /// A quote would end the attribute early; a space would split one scope in
    /// two: such a set is not said at all, and the operator is told why.
    #[test]
    fn a_scope_outside_the_grammar_leaves_the_attribute_out() {
        for refused in [&["posts\"read"][..], &["posts read"], &[""]] {
            let logs = LogCapture::install();
            assert_eq!(
                challenge(refused),
                r#"Bearer error="insufficient_scope""#,
                "{refused:?}"
            );
            let filed = logs.expect_one(crate::target::HTTP, LEFT_OUT);
            assert_eq!(filed.level, "warn");
            assert_eq!(filed.field("scopes"), Some(refused.join(" ")));
        }
    }

    #[test]
    fn a_code_no_header_carries_leaves_no_challenge_and_is_said() {
        let logs = LogCapture::install();
        let mut res = Response::builder().finish();
        stamp_bearer_error(&mut res, "invalid\ntoken");

        assert!(res.headers().get(header::WWW_AUTHENTICATE).is_none());
        let filed = logs.expect_one(
            crate::target::HTTP,
            "a response header is not a valid header value; the answer goes without it",
        );
        assert_eq!(filed.level, "error");
        assert_eq!(filed.field("header").as_deref(), Some("www-authenticate"));
    }

    /// No scope to name is no malformed one: the bare challenge, filed nowhere.
    #[test]
    fn an_empty_set_answers_the_bare_challenge_and_files_nothing() {
        let logs = LogCapture::install();
        assert_eq!(challenge(&[]), r#"Bearer error="insufficient_scope""#);
        logs.expect_none(crate::target::HTTP, LEFT_OUT);
    }
}
