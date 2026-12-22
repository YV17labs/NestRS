//! RFC 9110 §5.6.2's `token`, what a header's bare names and values are made
//! of: read here for every crate reading or writing one.

/// Whether `byte` is a `tchar`: a visible ASCII character that is no
/// delimiter.
#[inline]
pub const fn is_tchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'!' | b'#'
                | b'$'
                | b'%'
                | b'&'
                | b'\''
                | b'*'
                | b'+'
                | b'-'
                | b'.'
                | b'^'
                | b'_'
                | b'`'
                | b'|'
                | b'~'
        )
}

/// Whether `text` is a `token`: one `tchar` or more. A `const fn`, so a name
/// declared as a constant is refused as it compiles.
pub const fn is_http_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if !is_tchar(bytes[at]) {
            return false;
        }
        at += 1;
    }
    at > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 9110 §5.6.2 states the set twice: `tchar`'s alternatives, and "any
    /// VCHAR, except delimiters".
    #[test]
    fn a_tchar_is_every_visible_character_but_the_delimiters() {
        const DELIMITERS: &[u8] = b"\"(),/:;<=>?@[\\]{}";
        for byte in 0..=u8::MAX {
            assert_eq!(
                is_tchar(byte),
                byte.is_ascii_graphic() && !DELIMITERS.contains(&byte),
                "{byte:#04x}"
            );
        }
    }

    #[test]
    fn a_token_is_one_tchar_or_more() {
        for text in ["db", "x-1.2"] {
            assert!(is_http_token(text), "{text}");
        }
        for text in ["", "a b", "a,b", "é"] {
            assert!(!is_http_token(text), "{text:?}");
        }
    }
}
