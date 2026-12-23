//! RFC 3986 §2's characters, what a URI is written in: read here for every
//! crate holding one to them.

use std::borrow::Cow;

/// Whether `text` holds RFC 3986 §2's characters alone, each `%` opening the two
/// hex digits of a percent-encoded octet (§2.1).
pub const fn is_uri_text(text: &[u8]) -> bool {
    let mut at = 0;
    while at < text.len() {
        let held = match text[at] {
            b'%' => {
                at + 2 < text.len()
                    && text[at + 1].is_ascii_hexdigit()
                    && text[at + 2].is_ascii_hexdigit()
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => true,
            b'-' | b'.' | b'_' | b'~' | b':' | b'/' | b'?' | b'#' | b'[' | b']' | b'@' | b'!'
            | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' => true,
            _ => false,
        };
        if !held {
            return false;
        }
        at += 1;
    }
    true
}

/// `raw` with each `%XX` escape decoded once, an escape that is not one left
/// as written; `None` when the bytes are not UTF-8.
pub fn percent_decoded(raw: &str) -> Option<Cow<'_, str>> {
    if !raw.contains('%') {
        return Some(Cow::Borrowed(raw));
    }
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
        match (byte, hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                // Two hex digits make one byte: `high * 16 + low` < 256.
                decoded.push(u8::try_from(high * 16 + low).unwrap_or(byte));
                at += 3;
            }
            _ => {
                decoded.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).ok().map(Cow::Owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The set said from its other side: what RFC 3986 leaves out of the
    /// visible characters.
    #[test]
    fn a_uri_holds_every_visible_character_but_nine_and_a_percent_sign_before_two_hex_digits() {
        const NO_URI: &[u8] = b"\"<>\\^`{|}";
        for byte in 0..=u8::MAX {
            assert_eq!(
                is_uri_text(&[byte]),
                byte.is_ascii_graphic() && !NO_URI.contains(&byte) && byte != b'%',
                "{byte:#04x}"
            );
        }
        assert!(is_uri_text(b"caf%C3%A9"));
        for refused in ["%", "%2", "%2G", "%G2", "100%"] {
            assert!(!is_uri_text(refused.as_bytes()), "{refused}");
        }
    }

    #[test]
    fn a_value_is_percent_decoded_once_and_an_escape_that_is_none_kept() {
        assert_eq!(percent_decoded("a%2Fb").as_deref(), Some("a/b"));
        assert_eq!(
            percent_decoded("caf%C3%A9%252F").as_deref(),
            Some("café%2F")
        );
        assert_eq!(percent_decoded("100%").as_deref(), Some("100%"));
        assert_eq!(percent_decoded("%zz%4").as_deref(), Some("%zz%4"));
        assert!(matches!(
            percent_decoded("plain"),
            Some(Cow::Borrowed("plain"))
        ));
        assert_eq!(percent_decoded("%FF%FE"), None);
    }
}
