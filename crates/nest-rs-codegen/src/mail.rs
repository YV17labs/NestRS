//! The rules a mail's declaration follows, read at compile time; copies of those
//! `nest-rs-mail` checks every mail by, pinned against them by a test there.

/// The longest a mail's name may be, in characters.
const MAX: usize = 128;

/// The headers the rest of a mail writes, or a server that takes it.
const OWN_HEADERS: [&str; 13] = [
    "bcc",
    "cc",
    "date",
    "dkim-signature",
    "from",
    "message-id",
    "mime-version",
    "received",
    "reply-to",
    "return-path",
    "sender",
    "subject",
    "to",
];

/// The headers `unsubscribe` and `in_reply_to` write.
const KEYED_HEADERS: [&str; 4] = [
    "in-reply-to",
    "list-unsubscribe",
    "list-unsubscribe-post",
    "references",
];

/// Whether `name`, the struct's own, is one a mail is stored under: 1 to `MAX`
/// letters, digits and `_`.
pub fn is_valid_mail_name(name: &str) -> bool {
    (1..=MAX).contains(&name.chars().count())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The refusal of a `#[mail]` struct outside the rule: the runtime's sentence
/// with the site in front.
pub fn invalid_mail_name() -> String {
    format!(
        "{}: the mail's type is not named by 1 to {MAX} letters, digits and `_`",
        crate::args::site("mail", None),
    )
}

/// Whether `words`, those a subject or another header writes itself, may stand in one:
/// no control character is among them.
pub fn is_valid_mail_line(words: &str) -> bool {
    !words.contains(char::is_control)
}

/// The refusal of the words `key` writes outside the rule: the runtime's sentence with
/// the site in front.
pub fn invalid_mail_line(key: &str) -> String {
    format!(
        "{}: the mail's {} holds a control character",
        crate::args::site("mail", Some(key)),
        if key == "headers" { "header" } else { key },
    )
}

/// Why a mail adds no header `name`, where it cannot: the runtime's sentence with the
/// site in front.
pub fn mail_header_refusal(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let is_a_name = (1..=76).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let why = if !is_a_name {
        "is not named by 1 to 76 letters, digits and `-`"
    } else if OWN_HEADERS.contains(&lower.as_str()) || lower.starts_with("content-") {
        "is written by the mail itself or by its server"
    } else if KEYED_HEADERS.contains(&lower.as_str()) {
        "is written by `unsubscribe` or `in_reply_to` alone"
    } else {
        return None;
    };
    Some(format!(
        "{}: a header {why}",
        crate::args::site("mail", Some("headers"))
    ))
}

/// Whether `words`, those a text writes itself, may stand in one: no NUL is among
/// them.
pub fn is_valid_mail_text(words: &str) -> bool {
    !words.contains('\0')
}

/// The refusal of a text's words outside the rule: the runtime's sentence with the
/// site in front.
pub fn invalid_mail_text() -> String {
    format!(
        "{}: the mail's text holds a NUL",
        crate::args::site("mail", Some("text")),
    )
}

/// The type of the image `content` is, or why no mail shows it: every large client shows
/// three (caniemail.com), each told by the bytes it opens with.
pub fn mail_image(content: &[u8]) -> Result<&'static str, &'static str> {
    match content {
        [0x89, b'P', b'N', b'G', ..] => Ok("image/png"),
        [0xff, 0xd8, 0xff, ..] => Ok("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Ok("image/gif"),
        [] => Err("leads to an empty file: every client shows a PNG, a JPEG or a GIF alone"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Err("leads to a WebP: every client shows a PNG, a JPEG or a GIF alone"),
        [b'<', ..] => {
            Err("leads to an SVG, or another text: every client shows a PNG, a JPEG or a GIF alone")
        }
        _ => Err("leads to no such image: every client shows a PNG, a JPEG or a GIF alone"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_takes_letters_digits_and_an_underscore_up_to_the_length() {
        for taken in ["WelcomeMail", "Réinitialisation_2", "_"] {
            assert!(is_valid_mail_name(taken), "{taken:?}");
        }
        assert!(is_valid_mail_name(&"é".repeat(MAX)));
        for refused in ["", "Welcome Mail", "Order\u{b7}Mail"] {
            assert!(!is_valid_mail_name(refused), "{refused:?}");
        }
        assert!(!is_valid_mail_name(&"a".repeat(MAX + 1)));
    }

    #[test]
    fn a_line_takes_no_control_character_and_a_text_no_nul() {
        assert!(is_valid_mail_line("Réinitialisation: 2 / 3"));
        for refused in ["a\tb", "a\nb", "a\0b", "a\u{85}b"] {
            assert!(!is_valid_mail_line(refused), "{refused:?}");
        }
        assert!(is_valid_mail_text("a\r\nb\tc"));
        assert!(!is_valid_mail_text("a\0b"));
    }
}
