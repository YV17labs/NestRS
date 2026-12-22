use std::fmt;

/// The error code a `WWW-Authenticate: Bearer` challenge names (RFC 6750 §3): one
/// of §3.1's three, held here, or another registered one, which an app declares
/// once as a constant, as RFC 9470's:
///
/// ```
/// use nest_rs_guards::{BearerErrorCode, Denial};
///
/// const INSUFFICIENT_USER_AUTHENTICATION: BearerErrorCode =
///     BearerErrorCode::new("insufficient_user_authentication");
///
/// let denial = Denial::invalid_credential("sign in again", INSUFFICIENT_USER_AUTHENTICATION);
/// assert_eq!(denial.bearer_error(), Some(INSUFFICIENT_USER_AUTHENTICATION));
/// assert_eq!(BearerErrorCode::INVALID_TOKEN.as_str(), "invalid_token");
/// ```
///
/// A code outside §3's grammar — empty, or holding a `"`, a `\`, a control
/// character or anything outside ASCII — could not ride the challenge's quoted
/// `error`, so it is refused, at compile time in a `const`:
///
/// ```compile_fail
/// use nest_rs_guards::BearerErrorCode;
///
/// const ACCENTED: BearerErrorCode = BearerErrorCode::new("jeton_expiré");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BearerErrorCode(&'static str);

impl BearerErrorCode {
    /// RFC 6750 §3.1's `invalid_request` — the request is malformed as a
    /// credential-bearing request (a repeated parameter, more than one method used
    /// to transmit the token).
    pub const INVALID_REQUEST: Self = Self::new("invalid_request");

    /// RFC 6750 §3.1's `invalid_token` — a credential arrived and was refused
    /// (expired, malformed, revoked, or wrong signature).
    pub const INVALID_TOKEN: Self = Self::new("invalid_token");

    /// RFC 6750 §3.1's `insufficient_scope` — the credential verified but does not
    /// carry the scope the operation requires.
    pub const INSUFFICIENT_SCOPE: Self = Self::new("insufficient_scope");

    /// The code `code`; panics when RFC 6750 §3 lets no challenge carry it
    /// (`1*( %x20-21 / %x23-5B / %x5D-7E )`), which in a `const` is a compile
    /// error.
    pub const fn new(code: &'static str) -> Self {
        assert!(
            is_error_code(code),
            "a bearer challenge's error code is, by RFC 6750 §3, one or more printable ASCII \
             characters but `\"` and `\\`",
        );
        Self(code)
    }

    /// The code, as the challenge's `error` carries it.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for BearerErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// RFC 6750 §3: an `error` holds printable ASCII, the space included, but `"`
/// and `\`.
const fn is_error_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut at = 0;
    while at < bytes.len() {
        if !matches!(bytes[at], 0x20..=0x21 | 0x23..=0x5B | 0x5D..=0x7E) {
            return false;
        }
        at += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_what_the_challenges_error_carries() {
        for (code, text) in [
            (BearerErrorCode::INVALID_REQUEST, "invalid_request"),
            (BearerErrorCode::INVALID_TOKEN, "invalid_token"),
            (BearerErrorCode::INSUFFICIENT_SCOPE, "insufficient_scope"),
        ] {
            assert_eq!(code.as_str(), text);
            assert_eq!(code.to_string(), text);
        }
    }

    #[test]
    fn a_code_is_printable_ascii_but_a_quote_and_a_backslash() {
        for code in [
            "invalid_token",
            "insufficient_user_authentication",
            "two words",
            "!#[]~",
        ] {
            assert!(is_error_code(code), "{code}");
        }
        for code in [
            "",
            "invalid\"token",
            "invalid\\token",
            "invalid\ntoken",
            "invalid\ttoken",
            "invalid\u{7f}token",
            "jeton_expiré",
        ] {
            assert!(!is_error_code(code), "{code:?}");
        }
    }

    #[test]
    #[should_panic(expected = "a bearer challenge's error code is, by RFC 6750 §3")]
    fn a_code_outside_the_grammar_is_refused() {
        let accented = String::from("jeton_expiré").leak();
        let _ = BearerErrorCode::new(accented);
    }
}
