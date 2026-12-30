//! The `User-Agent` as the access line and the request's span say it: the
//! client's own words, bounded here and escaped by whatever writes them.

use std::borrow::Cow;

use http::HeaderValue;

/// The most a line or a span says of one, in bytes: a browser's is some 120
/// and an app's embedded browser's some 300, so what is cut is no browser's.
const MAX_LEN: usize = 512;

/// Room for the longest character that starts before [`MAX_LEN`], so the cut is
/// never read as a malformed one.
const MAX_READ: usize = MAX_LEN + char::MAX_LEN_UTF8 - 1;

/// `header` as text, cut at [`MAX_LEN`] on a character boundary, bytes that are
/// no UTF-8 replaced; `None` for an empty one.
pub(crate) fn said(header: &HeaderValue) -> Option<Cow<'_, str>> {
    let sent = header.as_bytes();
    let text = String::from_utf8_lossy(sent.get(..MAX_READ).unwrap_or(sent));
    let end = text.floor_char_boundary(MAX_LEN);
    let said = match text {
        Cow::Borrowed(text) => Cow::Borrowed(text.get(..end).unwrap_or_default()),
        Cow::Owned(mut text) => {
            text.truncate(end);
            Cow::Owned(text)
        }
    };
    (!said.is_empty()).then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said_of(sent: &[u8]) -> Option<String> {
        said(&HeaderValue::from_bytes(sent).expect("a header value")).map(Cow::into_owned)
    }

    #[test]
    fn a_browsers_and_an_embedded_browsers_are_said_whole() {
        for agent in [
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/131.0.0.0 Safari/537.36",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5_1 like Mac OS X) AppleWebKit/605.1.15 \
             (KHTML, like Gecko) Mobile/21F90 [FBAN/FBIOS;FBAV/467.0.0.41.105;FBBV/607574211;\
             FBDV/iPhone14,5;FBMD/iPhone;FBSN/iOS;FBSV/17.5.1;FBSS/3;FBID/phone;FBLC/en_US;\
             FBOP/5;FBRV/609783942;IABMV/1]",
        ] {
            assert_eq!(said_of(agent.as_bytes()).as_deref(), Some(agent));
        }
    }

    #[test]
    fn a_long_one_is_cut_on_a_character() {
        assert_eq!(said_of(&[b'a'; 9000]), Some("a".repeat(MAX_LEN)));
        for (before, character) in [(511, "é"), (510, "€"), (509, "🙂")] {
            let start = "a".repeat(before);
            assert_eq!(
                said_of(format!("{start}{character}{}", "b".repeat(9000)).as_bytes()),
                Some(start),
                "{character}"
            );
        }
        let fits = format!("{}é", "a".repeat(510));
        assert_eq!(said_of(format!("{fits}b").as_bytes()), Some(fits));
    }

    #[test]
    fn bytes_that_are_no_text_are_replaced_within_the_bound() {
        assert_eq!(
            said_of(b"scan\xff\x9b31mner").as_deref(),
            Some("scan\u{fffd}\u{fffd}31mner")
        );
        let said = said_of(&[0xff; 9000]).expect("something was sent");
        assert!(said.len() <= MAX_LEN, "{}", said.len());
    }

    #[test]
    fn an_empty_one_says_nothing() {
        assert_eq!(said_of(b""), None);
    }
}
