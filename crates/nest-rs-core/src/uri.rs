//! RFC 3986 §2's characters, what a URI is written in: read here for every
//! crate holding one to them.

/// Whether `byte` may appear in a URI reference (RFC 3986 §2): unreserved,
/// reserved, or the `%` of a percent-encoded octet.
pub const fn is_uri_byte(byte: u8) -> bool {
    matches!(
        byte,
        b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'.'
            | b'_'
            | b'~'
            | b':'
            | b'/'
            | b'?'
            | b'#'
            | b'['
            | b']'
            | b'@'
            | b'!'
            | b'$'
            | b'&'
            | b'\''
            | b'('
            | b')'
            | b'*'
            | b'+'
            | b','
            | b';'
            | b'='
            | b'%'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The set said from its other side: what RFC 3986 leaves out of the
    /// visible characters.
    #[test]
    fn a_uri_byte_is_every_visible_character_but_nine() {
        const NO_URI: &[u8] = b"\"<>\\^`{|}";
        for byte in 0..=u8::MAX {
            assert_eq!(
                is_uri_byte(byte),
                byte.is_ascii_graphic() && !NO_URI.contains(&byte),
                "{byte:#04x}"
            );
        }
    }
}
