//! RFC 3986 §2's characters, what a URI is written in: read here for every
//! crate holding one to them.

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
}
