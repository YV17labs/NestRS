//! [`Challenge`] — one challenge of a `WWW-Authenticate` value (RFC 9110
//! §11.6.1), read and written as bytes: a quoted string may hold text outside
//! ASCII (§5.6.4).

use nest_rs_core::__private::is_tchar;

/// What sets two challenges apart, and two parameters of one.
const SEPARATOR: &[u8] = b", ";

/// A scheme and its parameters, each as the value it was read from holds it; a
/// `token68` is held as one.
pub(crate) struct Challenge<'a> {
    scheme: &'a [u8],
    parameters: Vec<&'a [u8]>,
}

impl<'a> Challenge<'a> {
    /// The challenges `value` lists. A comma sets two challenges apart as it
    /// does two parameters, so an element naming a parameter belongs to the
    /// challenge before it, and any other opens one.
    pub(crate) fn listed(value: &'a [u8]) -> Vec<Self> {
        let mut listed: Vec<Self> = Vec::new();
        for element in elements(value) {
            let (word, rest) = token(element);
            match listed.last_mut() {
                Some(challenge) if rest.starts_with(b"=") => challenge.parameters.push(element),
                _ => listed.push(Self {
                    scheme: word,
                    parameters: if rest.is_empty() {
                        Vec::new()
                    } else {
                        vec![rest]
                    },
                }),
            }
        }
        listed
    }

    /// `listed` as one value.
    pub(crate) fn written(listed: &[Self]) -> Vec<u8> {
        let mut value = Vec::new();
        for challenge in listed {
            if !value.is_empty() {
                value.extend_from_slice(SEPARATOR);
            }
            value.extend_from_slice(challenge.scheme);
            if !challenge.parameters.is_empty() {
                value.push(b' ');
                value.extend_from_slice(&challenge.parameters.join(SEPARATOR));
            }
        }
        value
    }

    /// Whether this is a challenge of `scheme`, a name read in any case (RFC
    /// 9110 §11.1).
    pub(crate) fn is(&self, scheme: &str) -> bool {
        self.scheme.eq_ignore_ascii_case(scheme.as_bytes())
    }

    /// What the parameter `name` holds, the quotes around it aside.
    pub(crate) fn parameter(&self, name: &[u8]) -> Option<&'a [u8]> {
        self.parameters.iter().find_map(|&parameter| {
            let (held, rest) = token(parameter);
            let value = rest.strip_prefix(b"=")?.trim_ascii_start();
            let quoted = value
                .strip_prefix(b"\"")
                .and_then(|value| value.strip_suffix(b"\""));
            held.eq_ignore_ascii_case(name)
                .then_some(quoted.unwrap_or(value))
        })
    }

    /// Adds each parameter `owed` names and this challenge does not: a
    /// challenge names one once, whatever its case (RFC 9110 §11.2).
    pub(crate) fn complete(&mut self, owed: &[Self]) {
        for &parameter in owed.iter().flat_map(|owed| &owed.parameters) {
            if self.parameter(token(parameter).0).is_none() {
                self.parameters.push(parameter);
            }
        }
    }
}

/// The elements of `value`, a list whose quoted strings may hold a comma (RFC
/// 9110 §5.6.1, §5.6.4), the empty ones left out.
fn elements(value: &[u8]) -> impl Iterator<Item = &[u8]> {
    let (mut quoted, mut escaped) = (false, false);
    value
        .split(move |&byte| {
            match byte {
                _ if escaped => escaped = false,
                b'\\' if quoted => escaped = true,
                b'"' => quoted = !quoted,
                b',' => return !quoted,
                _ => {}
            }
            false
        })
        .map(<[u8]>::trim_ascii)
        .filter(|element| !element.is_empty())
}

/// The token `text` opens with (RFC 9110 §5.6.2) and what follows it, the
/// spaces between them aside.
fn token(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text.iter().take_while(|&&byte| is_tchar(byte)).count();
    let (word, rest) = text.split_at(end);
    (word, rest.trim_ascii_start())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comma_ends_a_challenge_only_where_a_scheme_follows() {
        let owed = Challenge::listed(b"Bearer x=\"1\"");
        for (read, expected) in [
            (
                r#"Bearer realm="api", Basic realm="api""#,
                r#"Bearer realm="api", x="1", Basic realm="api""#,
            ),
            (
                r#"Basic realm="api", charset="UTF-8", bearer"#,
                r#"Basic realm="api", charset="UTF-8", bearer x="1""#,
            ),
            (
                "Negotiate dG9rZW4=, Bearer",
                r#"Negotiate dG9rZW4=, Bearer x="1""#,
            ),
            (
                r#"Bearer realm = "api" , error=invalid_token"#,
                r#"Bearer realm = "api", error=invalid_token, x="1""#,
            ),
            (
                r#"Bearer realm="a, Basic b", error="invalid_token""#,
                r#"Bearer realm="a, Basic b", error="invalid_token", x="1""#,
            ),
            (
                r#"Bearer realm="a\", Basic b""#,
                r#"Bearer realm="a\", Basic b", x="1""#,
            ),
            (r#",Bearer realm="api",, "#, r#"Bearer realm="api", x="1""#),
            (r#"Bearer-X realm="api""#, r#"Bearer-X realm="api""#),
            (
                r#"Bearer realm="a, Basic b"#,
                r#"Bearer realm="a, Basic b, x="1""#,
            ),
        ] {
            let mut listed = Challenge::listed(read.as_bytes());
            for challenge in listed.iter_mut().filter(|challenge| challenge.is("Bearer")) {
                challenge.complete(&owed);
            }
            let written = Challenge::written(&listed);
            assert_eq!(String::from_utf8_lossy(&written), expected, "{read}");
        }
    }

    #[test]
    fn a_parameter_is_known_by_its_name_in_any_case() {
        let listed = Challenge::listed(
            br#"Bearer Scope = "a b", error=invalid_token, error_description="realm=x""#,
        );
        let [challenge] = listed.as_slice() else {
            panic!("one challenge, got {}", listed.len());
        };
        assert_eq!(challenge.parameter(b"scope"), Some(b"a b".as_slice()));
        assert_eq!(
            challenge.parameter(b"error"),
            Some(b"invalid_token".as_slice())
        );
        assert_eq!(challenge.parameter(b"realm"), None);
    }
}
